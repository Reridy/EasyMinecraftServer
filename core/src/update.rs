//! 앱의 새 버전을 GitHub 릴리스에서 찾아 받는다.

use std::path::{Path, PathBuf};

use reqwest::{Client, RequestBuilder, Response, StatusCode, header};
use serde::{Deserialize, Serialize};

use crate::{
    Friendly, Result,
    download::{Progress, save},
    paper::parse_version,
};

pub const INSTALLER: &str = "EasyMinecraftServer-setup.exe";

#[derive(Clone)]
pub struct Updater {
    http: Client,
    /// 저장소의 API 주소.
    repo: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Update {
    pub version: String,
    pub notes: String,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    sha256: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
    digest: Option<String>,
}

impl Updater {
    pub fn new(http: Client, repo: impl Into<String>) -> Self {
        Self { http, repo: repo.into() }
    }

    /// 지금보다 새 버전이 있으면 돌려준다. 비공개 저장소라 키가 필요하다.
    pub async fn check(&self, key: &str, current: &str) -> Result<Option<Update>> {
        let response = self.get(&format!("{}/releases/latest", self.repo), key).send().await?;
        if response.status() == StatusCode::NOT_FOUND {
            // GitHub은 릴리스가 없을 때도, 키에 권한이 없을 때도 404라서 저장소가 보이는지로 구분한다.
            accept(self.get(&self.repo, key).send().await?)?;
            return Ok(None);
        }
        let release: Release = accept(response)?.json().await?;
        let version = release.tag_name.trim_start_matches('v').to_owned();
        if parse_version(&version) <= parse_version(current) {
            return Ok(None);
        }
        let file = release.assets.into_iter().find(|a| a.name == INSTALLER);
        let (url, digest) = file.and_then(|a| Some((a.url, a.digest?))).ok_or_else(broken)?;
        let sha256 = digest.strip_prefix("sha256:").ok_or_else(broken)?.to_owned();
        Ok(Some(Update { version, notes: release.body.unwrap_or_default(), url, sha256 }))
    }

    /// 설치 파일을 받아 GitHub이 알려 준 SHA-256과 맞는지 확인하고 위치를 돌려준다.
    pub async fn download(&self, update: &Update, key: &str, folder: &Path, progress: Progress<'_>) -> Result<PathBuf> {
        let file = folder.join(INSTALLER);
        let request = self.get(&update.url, key).header(header::ACCEPT, "application/octet-stream");
        // 파일 저장소로 넘어갈 때 키는 함께 보내지 않는다(reqwest가 다른 주소로 가면 지운다).
        save(accept(request.send().await?)?, &update.sha256, &file, progress).await?;
        Ok(file)
    }

    fn get(&self, url: &str, key: &str) -> RequestBuilder {
        self.http.get(url).bearer_auth(key).header("X-GitHub-Api-Version", "2022-11-28")
    }
}

fn accept(response: Response) -> Result<Response> {
    match response.status() {
        StatusCode::UNAUTHORIZED => Err(Friendly::new(
            "GitHub 키가 맞지 않거나 기한이 지났습니다.",
            "새 키를 만들어 '업데이트 키 넣기'에서 다시 넣으세요.",
        )),
        StatusCode::NOT_FOUND => Err(Friendly::new(
            "이 키로는 앱 저장소를 볼 수 없습니다.",
            "키를 만들 때 easyminecraftserver 저장소를 고르고 Contents를 Read-only로 정했는지 확인하세요.",
        )),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => Err(Friendly::new(
            "GitHub이 요청을 잠시 막았습니다.",
            "몇 분 뒤 다시 시도하세요. 계속되면 키의 권한을 확인하세요.",
        )),
        _ => Ok(response.error_for_status()?),
    }
}

fn broken() -> Friendly {
    Friendly::new("새 버전의 설치 파일이 아직 준비되지 않았습니다.", "몇 분 뒤 다시 확인하세요.")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use sha2::{Digest, Sha256};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;
    use crate::download::{hex, http_client};

    #[derive(Clone)]
    pub struct Call {
        pub path: String,
        pub head: String,
        pub body: String,
    }

    pub struct Server {
        pub url: String,
        calls: Arc<Mutex<Vec<Call>>>,
    }

    impl Server {
        pub fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }
    }

    /// 시험용 HTTP 서버. 빈 응답은 404, `>`로 시작하면 그 주소로 보낸다.
    pub async fn serve(respond: impl Fn(&str, &str) -> Vec<u8> + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(vec![]));
        let (log, respond) = (calls.clone(), Arc::new(respond));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (log, respond) = (log.clone(), respond.clone());
                tokio::spawn(async move {
                    let (mut raw, mut buffer) = (vec![], [0; 4096]);
                    let (head, body) = loop {
                        let n = socket.read(&mut buffer).await.unwrap_or(0);
                        raw.extend_from_slice(&buffer[..n]);
                        let text = String::from_utf8_lossy(&raw).into_owned();
                        if let Some((head, body)) = text.split_once("\r\n\r\n") {
                            let length = head
                                .to_lowercase()
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length: ")?.parse().ok());
                            if body.len() >= length.unwrap_or(0) {
                                break (head.to_owned(), body.to_owned());
                            }
                        }
                        if n == 0 {
                            return;
                        }
                    };
                    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
                    let reply = respond(&path, &head);
                    log.lock().unwrap().push(Call { path, head, body });
                    let status = match reply.first() {
                        None => "404 Not Found".into(),
                        Some(b'>') => format!("302 Found\r\nLocation: {}", String::from_utf8_lossy(&reply[1..])),
                        _ => "200 OK".into(),
                    };
                    let head =
                        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len());
                    let _ = socket.write_all(&[head.as_bytes(), &reply].concat()).await;
                });
            }
        });
        Server { url, calls }
    }

    fn release(tag: &str, url: &str, content: &[u8]) -> Vec<u8> {
        let digest = format!("sha256:{}", hex(&Sha256::digest(content)));
        let asset = json!({ "name": INSTALLER, "url": url, "digest": digest });
        json!({ "tag_name": tag, "body": "바뀐 점", "assets": [asset] }).to_string().into_bytes()
    }

    #[tokio::test]
    async fn newer_release_is_downloaded_without_leaking_the_key() {
        let storage = serve(|_, _| b"installer".to_vec()).await;
        let to = format!(">{}/file", storage.url);
        let api = serve(move |path, _| match path {
            "/repo/releases/latest" => release("v0.10.0", "ASSET", b"installer"),
            _ => to.clone().into_bytes(),
        })
        .await;
        let updater = Updater::new(http_client(), format!("{}/repo", api.url));
        let mut update = updater.check("KEY", "0.9.1").await.unwrap().unwrap();
        assert_eq!((update.version.as_str(), update.notes.as_str()), ("0.10.0", "바뀐 점"));
        assert!(updater.check("KEY", "0.10.0").await.unwrap().is_none());

        update.url = format!("{}/asset", api.url);
        let temp = tempfile::tempdir().unwrap();
        let file = updater.download(&update, "KEY", temp.path(), &|_| {}).await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"installer");
        assert!(api.calls().iter().all(|c| c.head.contains("KEY")));
        assert!(!storage.calls()[0].head.contains("KEY"));

        std::fs::remove_file(&file).unwrap();
        update.sha256 = "0".repeat(64);
        assert!(updater.download(&update, "KEY", temp.path(), &|_| {}).await.is_err());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0, "잘못된 파일이 남음");
    }

    #[tokio::test]
    async fn missing_release_and_wrong_key_are_told_apart() {
        let visible = serve(|path, _| if path == "/repo" { b"{}".to_vec() } else { vec![] }).await;
        assert!(
            Updater::new(http_client(), format!("{}/repo", visible.url)).check("KEY", "0.2.0").await.unwrap().is_none()
        );
        let hidden = serve(|_, _| vec![]).await;
        let error =
            Updater::new(http_client(), format!("{}/repo", hidden.url)).check("KEY", "0.2.0").await.unwrap_err();
        assert!(error.cause.contains("키"));
    }
}
