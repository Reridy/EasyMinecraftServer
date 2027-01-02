use std::{path::Path, time::Duration};

use reqwest::{Client, Response};
use sha2::{Digest, Sha256};
use tokio::{fs, io::AsyncWriteExt, time::timeout};

use crate::{Friendly, Result};

pub type Progress<'a> = &'a (dyn Fn(f64) + Send + Sync);

/// PaperMC은 프로그램 이름과 연락할 주소를 요구한다.
pub const USER_AGENT: &str =
    concat!("EasyMCServer/", env!("CARGO_PKG_VERSION"), " (https://github.com/Reridy/EasyMinecraftServer)");

/// 연결이 살아 있는데 데이터가 오지 않는 상태로 영원히 기다리지 않는다.
const STALL: Duration = Duration::from_secs(60);

pub fn http_client() -> Client {
    Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(STALL)
        .build()
        .expect("HTTP 준비")
}

/// 임시 파일로 받아 SHA-256을 검증한 뒤에만 최종 위치로 옮긴다.
pub async fn download(http: &Client, url: &str, sha256: &str, to: &Path, progress: Progress<'_>) -> Result<()> {
    save(http.get(url).send().await?, sha256, to, progress).await
}

pub async fn save(response: Response, sha256: &str, to: &Path, progress: Progress<'_>) -> Result<()> {
    let mut response = response.error_for_status()?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).await?;
    }
    let mut name = to.as_os_str().to_owned();
    name.push(".part");
    let part = TempPath(name.into());

    let total = response.content_length().unwrap_or(0);
    let mut file = fs::File::create(&part.0).await?;
    let mut hash = Sha256::new();
    let mut done = 0u64;
    while let Some(chunk) = timeout(STALL, response.chunk()).await.map_err(|_| timed_out())?? {
        hash.update(&chunk);
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        if total > 0 {
            progress(done as f64 / total as f64);
        }
    }
    file.flush().await?;
    drop(file);
    if !hex(&hash.finalize()).eq_ignore_ascii_case(sha256) {
        return Err(Friendly::new(
            "받은 파일이 원본과 다릅니다.",
            "다운로드 중 손상됐을 수 있습니다. 다시 시도하세요. 반복되면 네트워크나 백신을 확인하세요.",
        ));
    }
    let (from, to) = (part.0.clone(), to.to_owned());
    tokio::task::spawn_blocking(move || crate::live_file::retry(|| std::fs::rename(&from, &to))).await??;
    Ok(())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn timed_out() -> Friendly {
    Friendly::new("다운로드가 중간에 멈췄습니다.", "인터넷 연결을 확인하고 다시 시도하세요.")
}

/// 실패하거나 취소돼도 임시 파일이나 폴더를 남기지 않는다.
pub(crate) struct TempPath(pub std::path::PathBuf);

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() { std::fs::remove_dir_all(&self.0) } else { std::fs::remove_file(&self.0) };
    }
}
