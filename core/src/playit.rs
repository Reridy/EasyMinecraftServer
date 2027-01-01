//! playit.gg로 외부 주소를 만든다. playit 공식 에이전트(v2.1.1)가 쓰는 API 중 필요한 것만 구현한다.

use std::{
    fs,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{Notify, watch},
    time::{sleep, timeout},
};

use crate::{Friendly, Result, download::download, guard, java::random_hex, paths::Paths};

const RELEASE: &str = "https://github.com/playit-cloud/playit-agent/releases/download/v2.1.1/";

/// 공식 배포 파일 이름, SHA-256, 저장할 이름. Linux 파일은 개발과 시험에만 쓴다.
const AGENT: (&str, &str, &str) = if cfg!(windows) {
    (
        "playitd-windows-x86_64.exe",
        "386ac5b8a10d21fa249f7a5698b14a1770266ef820eed7d84f687f1ea7324ed3",
        "playitd-2.1.1.exe",
    )
} else {
    ("playit-linux-amd64", "b7ec3d5894257881b47b0955f67c5e23961338c934e5fdbbabfe44ad9330eb09", "playitd-2.1.1")
};

/// playitd를 자식 프로세스로 실행하고 표준 입출력(--ipc stdio)으로 상태를 읽는다.
pub struct Agent {
    paths: Paths,
    /// playitd가 알려 준 상태. running이면 터널이 열려 있다.
    state: watch::Sender<String>,
    running: Mutex<Option<Arc<Notify>>>,
}

impl Agent {
    pub fn new(paths: Paths) -> Arc<Self> {
        Arc::new(Self { paths, state: watch::Sender::new("stopped".into()), running: Mutex::default() })
    }

    pub fn subscribe(&self) -> watch::Receiver<String> {
        self.state.subscribe()
    }

    fn state(&self) -> String {
        self.state.borrow().clone()
    }

    fn secret_path(&self) -> PathBuf {
        self.paths.playit().join("playit.toml")
    }

    async fn ensure_installed(&self, http: &Client) -> Result<PathBuf> {
        let (file, sha256, name) = AGENT;
        let exe = self.paths.playit().join(name);
        if !exe.is_file() {
            download(http, &format!("{RELEASE}{file}"), sha256, &exe, &|_| {}).await?;
            #[cfg(unix)]
            fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
        Ok(exe)
    }

    pub fn read_secret(&self) -> Option<String> {
        let text = fs::read_to_string(self.secret_path()).ok()?;
        let line = text.lines().find(|l| l.starts_with("secret_key"))?;
        line.split('"').nth(1).map(str::to_owned)
    }

    fn save_secret(&self, secret: &str) -> Result<()> {
        if secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Friendly::new(
                "playit 연결 키의 형식이 예상과 다릅니다.",
                "앱 업데이트가 필요할 수 있습니다. 개발자에게 알려 주세요.",
            ));
        }
        fs::create_dir_all(self.paths.playit())?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        std::io::Write::write_all(
            &mut options.open(self.secret_path())?,
            format!("secret_key = \"{secret}\"\n").as_bytes(),
        )?;
        Ok(())
    }

    fn start(self: &Arc<Self>, exe: &PathBuf) -> Result<()> {
        let mut running = self.running.lock().unwrap();
        if running.is_some() {
            return Ok(());
        }
        let mut command = Command::new(exe);
        command
            .current_dir(self.paths.playit())
            .args(["--ipc", "stdio", "--secret-path"])
            .arg(self.secret_path())
            .arg("--log-path")
            .arg(self.paths.playit().join("playitd.log"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        guard::hide_window(&mut command);
        let mut child = command.spawn()?;
        guard::attach(&child);
        let stop = Arc::new(Notify::new());
        *running = Some(stop.clone());
        self.state.send_replace("starting".into());
        drop(running);

        let this = self.clone();
        tokio::spawn(async move {
            let mut input = child.stdin.take().expect("표준 입력");
            let output = child.stdout.take().expect("표준 출력");
            let hello = b"{\"ipc_version\":3,\"request_id\":1,\"request\":{\"type\":\"subscribe\"}}\n";
            let _ = input.write_all(hello).await;
            let read = async {
                let mut lines = BufReader::new(output).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(state) = parse_state(&line) {
                        this.state.send_if_modified(|s| std::mem::replace(s, state.clone()) != state);
                    }
                }
            };
            tokio::select! {
                _ = read => {}
                _ = stop.notified() => {}
            }
            drop(input); // 표준 입력을 닫으면 playitd가 스스로 끝난다.
            if timeout(Duration::from_secs(5), child.wait()).await.is_err() {
                let _ = child.kill().await;
            }
            *this.running.lock().unwrap() = None;
            this.state.send_replace("stopped".into());
        });
        Ok(())
    }

    pub async fn stop(&self) {
        let mut state = self.state.subscribe();
        if let Some(stop) = &*self.running.lock().unwrap() {
            stop.notify_one();
        }
        let _ = timeout(Duration::from_secs(8), state.wait_for(|s| s == "stopped")).await;
    }
}

/// 구독 응답과 lifecycle 이벤트에서 상태 이름을 꺼낸다. 다른 메시지는 None.
fn parse_state(line: &str) -> Option<String> {
    let message: Value = serde_json::from_str(line).ok()?;
    let data = &message["data"];
    let state = match message["message_kind"].as_str()? {
        "response" if data["response"]["type"] == "subscribe" => {
            &data["response"]["data"]["snapshot"]["lifecycle"]["state"]
        }
        "event" if data["event"]["type"] == "lifecycle" => &data["event"]["data"]["state"],
        _ => return None,
    };
    state.as_str().map(str::to_owned)
}

#[derive(Debug, PartialEq)]
struct Tunnel {
    address: String,
    disabled: Option<String>,
}

struct RunData {
    agent_id: String,
    tunnel: Option<Tunnel>,
    pending: bool,
}

enum ApiError {
    /// 저장된 연결 키가 더는 유효하지 않다. 다시 연결해야 한다.
    KeyRejected,
    Other(Friendly),
}

impl From<Friendly> for ApiError {
    fn from(e: Friendly) -> Self {
        Self::Other(e)
    }
}

impl From<reqwest::Error> for ApiError {
    fn from(e: reqwest::Error) -> Self {
        Self::Other(e.into())
    }
}

impl From<ApiError> for Friendly {
    fn from(e: ApiError) -> Self {
        match e {
            ApiError::KeyRejected => {
                Friendly::new("playit 연결이 해제됐습니다.", "친구 초대를 다시 눌러 새로 연결하세요.")
            }
            ApiError::Other(e) => e,
        }
    }
}

pub struct Playit {
    http: Client,
    base: String,
    pub agent: Arc<Agent>,
    poll: Duration,
}

impl Playit {
    pub fn new(http: Client, paths: Paths) -> Self {
        Self { http, base: "https://api.playit.gg".into(), agent: Agent::new(paths), poll: Duration::from_secs(3) }
    }

    /// 계정 연결부터 외부 주소 발급까지 하고 친구에게 보낼 주소를 돌려준다.
    /// 취소하려면 이 작업을 버리면 된다.
    pub async fn invite(
        &self,
        port: u16,
        open_url: &(dyn Fn(&str) + Send + Sync),
        step: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<String> {
        step("playit 프로그램을 준비하는 중");
        let exe = self.agent.ensure_installed(&self.http).await?;

        let mut secret = match self.agent.read_secret() {
            Some(secret) => secret,
            None => self.connect(open_url, step).await?,
        };
        let mut run = match self.run_data(&secret, port).await {
            Err(ApiError::KeyRejected) => {
                fs::remove_file(self.agent.secret_path())?;
                // 옛 키로 돌고 있을 수 있어 새 키로 다시 켠다.
                self.agent.stop().await;
                secret = self.connect(open_url, step).await?;
                self.run_data(&secret, port).await?
            }
            other => other?,
        };

        step("외부 주소를 만드는 중");
        self.agent.start(&exe)?;
        if run.tunnel.is_none() && !run.pending {
            self.create_tunnel(&secret, &run.agent_id, port).await?;
        }
        let wait = async {
            loop {
                run = self.run_data(&secret, port).await?;
                let state = self.agent.state();
                if state == "disabled_over_limit" {
                    return Err(Friendly::new(
                        "playit 계정의 사용 한도를 넘었습니다.",
                        "playit.gg에서 쓰지 않는 연결을 지운 뒤 다시 시도하세요.",
                    ));
                }
                match run.tunnel.take() {
                    Some(Tunnel { disabled: Some(reason), .. }) => {
                        return Err(Friendly::new(
                            format!("playit 터널이 꺼져 있습니다: {reason}"),
                            "playit.gg에 로그인해 터널 상태를 확인하세요.",
                        ));
                    }
                    Some(tunnel) if state == "running" => return Ok(tunnel.address),
                    _ => sleep(self.poll).await,
                }
            }
        };
        timeout(Duration::from_secs(90), wait).await.unwrap_or_else(|_| {
            Err(Friendly::new(
                "playit 연결이 90초 안에 끝나지 않았습니다.",
                "잠시 뒤 친구 초대를 다시 누르세요. 백신이 playitd를 막는지도 확인하세요.",
            ))
        })
    }

    async fn connect(
        &self,
        open_url: &(dyn Fn(&str) + Send + Sync),
        step: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<String> {
        let code = random_hex(5);
        // 코드를 먼저 등록해야 브라우저에서 연결 화면이 열린다.
        let mut status = self.claim_setup(&code).await?;
        open_url(&format!("https://playit.gg/claim/{code}"));
        step("브라우저에서 playit 연결을 승인해 주세요");
        while status != "UserAccepted" {
            if status == "UserRejected" {
                return Err(explain("UserRejected").into());
            }
            sleep(self.poll).await;
            status = self.claim_setup(&code).await?;
        }
        #[derive(Deserialize)]
        struct Claimed {
            secret_key: String,
        }
        let claimed = self.call("/claim/exchange", json!({ "code": code }), None).await?;
        let Claimed { secret_key } = serde_json::from_value(claimed)?;
        self.agent.save_secret(&secret_key)?;
        Ok(secret_key)
    }

    async fn claim_setup(&self, code: &str) -> Result<String> {
        let version = concat!("easy-server-app ", env!("CARGO_PKG_VERSION"));
        let body = json!({ "code": code, "agent_type": "assignable", "version": version });
        let status = self.call("/claim/setup", body, None).await?;
        status.as_str().map(str::to_owned).ok_or_else(unreadable)
    }

    async fn run_data(&self, secret: &str, port: u16) -> Result<RunData, ApiError> {
        let data = self.call("/v1/agents/rundata", json!({}), Some(secret)).await?;
        Ok(parse_run_data(&data, port).ok_or_else(unreadable)?)
    }

    async fn create_tunnel(&self, secret: &str, agent_id: &str, port: u16) -> Result<()> {
        let fields =
            json!([{ "name": "local_ip", "value": "127.0.0.1" }, { "name": "local_port", "value": port.to_string() }]);
        let body = json!({
            "ports": { "type": "tunnel-type", "details": "minecraft-java" },
            "origin": { "type": "agent", "data": { "agent_id": agent_id, "config": { "fields": fields } } },
            "enabled": true,
            "alloc": null,
            "name": tunnel_name(port),
            "firewall_id": null,
        });
        self.call("/v1/tunnels/create", body, Some(secret)).await?;
        Ok(())
    }

    async fn call(&self, path: &str, body: Value, secret: Option<&str>) -> Result<Value, ApiError> {
        let mut request = self.http.post(format!("{}{path}", self.base)).json(&body).timeout(Duration::from_secs(100));
        if let Some(secret) = secret {
            request = request.header("Authorization", format!("Agent-Key {secret}"));
        }
        let response = request.send().await?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            return Err(Friendly::new("playit에 너무 자주 요청했습니다.", "1분쯤 기다린 뒤 다시 시도하세요.").into());
        }
        let text = response.text().await?;
        let mut reply: Value = serde_json::from_str(&text).map_err(|_| unreadable())?;
        match reply["status"].as_str() {
            Some("success") => Ok(reply["data"].take()),
            Some(_) => Err(explain(&reply["data"].to_string())),
            None => Err(unreadable().into()),
        }
    }
}

fn unreadable() -> Friendly {
    Friendly::new(
        "playit의 응답을 이해하지 못했습니다.",
        "잠시 뒤 다시 시도하세요. 계속되면 playit 장애일 수 있습니다.",
    )
}

fn tunnel_name(port: u16) -> String {
    format!("easy-server-{port}")
}

fn parse_run_data(data: &Value, port: u16) -> Option<RunData> {
    let port_text = port.to_string();
    let mut tunnels = data["tunnels"]
        .as_array()?
        .iter()
        .filter(|t| t["tunnel_type"] == "minecraft-java")
        .filter(|t| {
            let fields = t["agent_config"]["fields"].as_array();
            let field = fields.and_then(|f| f.iter().find(|f| f["name"] == "local_port"));
            field.and_then(|f| f["value"].as_str()).unwrap_or("25565") == port_text
        })
        .filter_map(|t| {
            let disabled = t["disabled_reason"].as_str().map(str::to_owned);
            Some(Tunnel { address: t["display_address"].as_str()?.to_owned(), disabled })
        })
        .collect::<Vec<_>>();
    tunnels.sort_by_key(|t| t.disabled.is_some());
    Some(RunData {
        agent_id: data["agent_id"].as_str()?.to_owned(),
        tunnel: tunnels.into_iter().next(),
        pending: data["pending"].as_array()?.iter().any(|p| p["name"] == tunnel_name(port)),
    })
}

fn explain(error: &str) -> ApiError {
    let known = [
        (
            "RequiresVerifiedAccount",
            "playit 계정의 이메일 인증이 필요합니다.",
            "playit.gg에 로그인해 이메일을 인증한 뒤 다시 시도하세요.",
        ),
        (
            "RequiresPlayitPremium",
            "playit 무료 범위를 넘었습니다.",
            "playit.gg에서 쓰지 않는 터널을 지운 뒤 다시 시도하세요.",
        ),
        ("CodeExpired", "playit 연결 시간이 지났습니다.", "친구 초대를 다시 눌러 새로 연결하세요."),
        ("UserRejected", "playit 연결이 거절됐습니다.", "친구 초대를 다시 누르고 브라우저에서 승인하세요."),
    ];
    if error.contains("InvalidAgentKey") || error.contains("InvalidApiKey") {
        return ApiError::KeyRejected;
    }
    ApiError::Other(match known.iter().find(|(code, ..)| error.contains(code)) {
        Some((_, cause, fix)) => Friendly::new(*cause, *fix),
        None => Friendly::new(format!("playit에서 오류를 돌려줬습니다: {error}"), "잠시 뒤 다시 시도하세요."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{download::http_client, update::tests::serve};

    fn tunnel(address: &str, port: Option<&str>, kind: &str) -> Value {
        let fields: Vec<_> = port.iter().map(|p| json!({ "name": "local_port", "value": p })).collect();
        json!({ "id": "t", "display_address": address, "tunnel_type": kind, "disabled_reason": null, "agent_config": { "fields": fields } })
    }

    fn run_data(tunnels: Vec<Value>) -> Value {
        json!({ "agent_id": "agent-1", "tunnels": tunnels, "pending": [] })
    }

    #[test]
    fn only_a_java_tunnel_for_this_port_is_reused() {
        let data = run_data(vec![
            tunnel("bedrock", Some("25565"), "minecraft-bedrock"),
            tunnel("other", Some("25570"), "minecraft-java"),
            tunnel("mine", None, "minecraft-java"),
        ]);
        let address = |port| parse_run_data(&data, port).unwrap().tunnel.map(|t| t.address);
        assert_eq!(address(25565).as_deref(), Some("mine"));
        assert_eq!(address(25570).as_deref(), Some("other"));
        assert_eq!(address(25580), None);
    }

    #[test]
    fn agent_state_is_read_from_messages() {
        let state = |text| parse_state(text);
        assert_eq!(state(r#"{"message_kind":"response","data":{"ipc_version":3,"request_id":1,"response":{"type":"subscribe","data":{"snapshot":{"lifecycle":{"state":"waiting_for_secret"}}}}}}"#).as_deref(), Some("waiting_for_secret"));
        assert_eq!(state(r#"{"message_kind":"event","data":{"ipc_version":3,"event":{"type":"lifecycle","data":{"state":"running","data":{}}}}}"#).as_deref(), Some("running"));
        assert_eq!(state(r#"{"message_kind":"event","data":{"event":{"type":"log","data":{"level":"info"}}}}"#), None);
        assert_eq!(state("not json"), None);
    }

    /// 진짜 playitd는 가짜 키로 running이 되지 않으므로, 터널을 만든 뒤 조회하는 데까지만 확인한다.
    #[tokio::test(flavor = "multi_thread")]
    async fn claim_waits_for_approval_then_creates_a_tunnel() {
        let temp = tempfile::tempdir().unwrap();
        let setups = Mutex::new(0);
        let server = serve(move |path, _| {
            let data = match path {
                "/claim/setup" => {
                    let mut count = setups.lock().unwrap();
                    *count += 1;
                    json!(["WaitingForUserVisit", "WaitingForUser", "UserAccepted"][(*count - 1).min(2)])
                }
                "/claim/exchange" => json!({ "secret_key": "abcd" }),
                "/v1/tunnels/create" => json!({ "id": "t" }),
                _ => run_data(vec![]),
            };
            json!({ "status": "success", "data": data }).to_string().into_bytes()
        })
        .await;
        let mut playit = Playit::new(http_client(), Paths::new(temp.path()));
        playit.base = server.url.clone();
        playit.poll = Duration::from_millis(10);

        let opened = Mutex::new(String::new());
        let open = |url: &str| *opened.lock().unwrap() = url.to_owned();
        let created = async {
            while !server.calls().iter().any(|c| c.path == "/v1/tunnels/create") {
                sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::select! {
            result = playit.invite(25565, &open, &|_| {}) => panic!("{result:?}"),
            _ = created => {}
            _ = sleep(Duration::from_secs(60)) => panic!("터널을 만들지 않음"),
        }
        playit.agent.stop().await;
        assert_eq!(playit.agent.state(), "stopped");

        let code = opened.lock().unwrap().strip_prefix("https://playit.gg/claim/").unwrap().to_owned();
        assert!(code.len() == 10 && code.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(playit.agent.read_secret().as_deref(), Some("abcd"));
        let calls = server.calls();
        let create = calls.iter().find(|c| c.path == "/v1/tunnels/create").unwrap();
        assert!(create.head.to_lowercase().contains("authorization: agent-key abcd"));
        let body: Value = serde_json::from_str(&create.body).unwrap();
        assert_eq!(body["ports"]["details"], "minecraft-java");
        assert_eq!(body["origin"]["data"]["agent_id"], "agent-1");
    }

    #[test]
    fn rejected_key_is_recognised() {
        assert!(matches!(explain(r#"{"type":"auth","message":"InvalidAgentKey"}"#), ApiError::KeyRejected));
    }
}
