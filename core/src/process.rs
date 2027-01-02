//! 서버 프로세스 하나를 켜고 끄며 콘솔을 중계한다.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::Serialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::Command,
    sync::{Notify, mpsc, watch},
};

use crate::{Friendly, Result, diagnosis, guard, memory, store};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Stopped,
    Starting,
    Running,
    Stopping,
}

/// 일어난 순서대로 하나의 통로로 전달한다.
#[derive(Debug)]
pub enum Event {
    Line(String),
    Problem(Friendly),
    State(State),
}

pub struct ServerProcess {
    state: watch::Sender<State>,
    events: mpsc::UnboundedSender<Event>,
    running: Mutex<Option<Running>>,
    /// 명령의 결과를 기다리는 곳.
    listeners: Mutex<Vec<mpsc::UnboundedSender<String>>>,
}

struct Running {
    stdin: mpsc::UnboundedSender<String>,
    kill: Arc<Notify>,
}

impl ServerProcess {
    pub fn new(events: mpsc::UnboundedSender<Event>) -> Arc<Self> {
        Arc::new(Self {
            state: watch::Sender::new(State::Stopped),
            events,
            running: Mutex::default(),
            listeners: Mutex::default(),
        })
    }

    pub fn state(&self) -> State {
        *self.state.borrow()
    }

    /// 켜져 있으면 아무것도 하지 않는다.
    pub fn start(self: &Arc<Self>, java: &Path, folder: &Path, memory_mb: u32) -> Result<()> {
        let mut running = self.running.lock().unwrap();
        if self.state() != State::Stopped {
            return Ok(());
        }
        let mut command = Command::new(java);
        command
            .current_dir(folder)
            .arg(format!("-Xmx{memory_mb}M"))
            .args(["-Xms512M", "-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8"])
            .args(["-Dstdin.encoding=UTF-8", "-jar", store::JAR_NAME, "--nogui"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        guard::hide_window(&mut command);
        let mut child = command.spawn()?;
        guard::attach(&child);

        let (stdin, mut commands) = mpsc::unbounded_channel::<String>();
        let mut input = child.stdin.take().expect("표준 입력");
        tokio::spawn(async move {
            while let Some(line) = commands.recv().await {
                // 쓰지 못하면 이미 꺼지는 중이다.
                if input.write_all(format!("{line}\n").as_bytes()).await.is_err() || input.flush().await.is_err() {
                    break;
                }
            }
        });
        let fatal = Arc::new(Mutex::new(false));
        let out = tokio::spawn(self.clone().relay(child.stdout.take().expect("표준 출력"), fatal.clone()));
        let err = tokio::spawn(self.clone().relay(child.stderr.take().expect("표준 오류"), fatal.clone()));

        let kill = Arc::new(Notify::new());
        *running = Some(Running { stdin, kill: kill.clone() });
        self.set(State::Starting);
        drop(running);

        let this = self.clone();
        tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status,
                _ = kill.notified() => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            };
            // 마지막 줄에 꺼진 이유가 적혀 있을 수 있어 남은 출력을 마저 읽는다.
            let _ = tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(out, err) }).await;
            // 콘솔에 직접 stop을 입력해 정상 종료한 경우는 종료 코드가 0이다.
            let expected = this.state() == State::Stopping || status.is_ok_and(|s| s.success());
            if !expected && !*fatal.lock().unwrap() {
                let _ = this.events.send(Event::Problem(Friendly::new(
                    "서버가 예기치 않게 꺼졌습니다.",
                    "콘솔의 마지막 부분에서 오류를 확인하고 다시 시작해 보세요.",
                )));
            }
            *this.running.lock().unwrap() = None;
            this.set(State::Stopped);
        });
        Ok(())
    }

    pub fn send(&self, command: &str) {
        // 줄바꿈이 섞이면 여러 명령으로 실행되므로 한 줄로 만든다.
        let line = command.replace(['\r', '\n'], " ");
        let line = line.trim().trim_start_matches('/');
        if !line.is_empty() && matches!(self.state(), State::Running | State::Stopping) {
            self.write(line);
        }
    }

    /// 지금부터 나오는 줄. 머리말은 빼고 내용만 준다.
    pub fn listen(&self) -> mpsc::UnboundedReceiver<String> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.listeners.lock().unwrap().push(sender);
        receiver
    }

    /// 월드를 저장하고 끈다. 제한 시간 안에 꺼지지 않으면 false를 돌려주고 강제로 끄지는 않는다.
    pub async fn stop(&self, timeout: Duration) -> bool {
        let asked = self.state.send_if_modified(|s| {
            let ask = matches!(s, State::Starting | State::Running);
            if ask {
                *s = State::Stopping;
            }
            ask
        });
        if asked {
            let _ = self.events.send(Event::State(State::Stopping));
            self.write("stop");
        }
        let mut state = self.state.subscribe();
        tokio::time::timeout(timeout, state.wait_for(|s| *s == State::Stopped)).await.is_ok()
    }

    pub fn kill(&self) {
        if let Some(running) = &*self.running.lock().unwrap() {
            running.kill.notify_one();
        }
    }

    fn write(&self, line: &str) {
        if let Some(running) = &*self.running.lock().unwrap() {
            let _ = running.stdin.send(line.to_owned());
        }
    }

    fn set(&self, state: State) {
        self.state.send_replace(state);
        let _ = self.events.send(Event::State(state));
    }

    async fn relay(self: Arc<Self>, output: impl AsyncRead + Unpin, fatal: Arc<Mutex<bool>>) {
        let mut reader = BufReader::new(output);
        let mut raw = Vec::new();
        while reader.read_until(b'\n', &mut raw).await.is_ok_and(|n| n > 0) {
            let line = strip_ansi(String::from_utf8_lossy(&raw).trim_end_matches(['\r', '\n']));
            raw.clear();
            let (problem, ready) = (diagnosis::explain(&line), is_ready(&line));
            let unknown_player = line.contains(diagnosis::UNKNOWN_PLAYER);
            self.listeners.lock().unwrap().retain(|l| l.send(content(&line).to_owned()).is_ok());
            let _ = self.events.send(Event::Line(line));
            if let Some(problem) = problem {
                if !unknown_player {
                    *fatal.lock().unwrap() = true;
                }
                let _ = self.events.send(Event::Problem(problem));
            }
            let started = ready
                && self.state.send_if_modified(|s| {
                    let starting = *s == State::Starting;
                    if starting {
                        *s = State::Running;
                    }
                    starting
                });
            if started {
                let _ = self.events.send(Event::State(State::Running));
            }
        }
    }
}

/// 켜기 전에 흔한 실패를 미리 알린다. 잠깐 기다릴 수 있으므로 화면 스레드에서 부르지 않는다.
pub fn preflight(port: u16, memory_mb: u32) -> Result<()> {
    // 포트를 직접 열어 보면 Windows 방화벽 창이 뜰 수 있어 접속되는지로 확인한다.
    let hosts = [(Ipv4Addr::LOCALHOST, port).into(), (Ipv6Addr::LOCALHOST, port).into()];
    if hosts.iter().any(|host: &SocketAddr| TcpStream::connect_timeout(host, Duration::from_millis(300)).is_ok()) {
        return Err(Friendly::new(
            format!("{port}번 포트를 다른 프로그램이 이미 쓰고 있습니다."),
            "이미 켜진 마인크래프트 서버를 끄거나, 서버 목록에서 우클릭한 뒤 설정에서 포트를 바꾸세요.",
        ));
    }
    let gb = |mb: u64| mb as f64 / 1024.0;
    match memory::read() {
        Some(memory) if memory.available < memory_mb.into() => Err(Friendly::new(
            format!(
                "지금 쓸 수 있는 메모리({:.1}GB)가 서버에 정한 메모리({:.1}GB)보다 적습니다.",
                gb(memory.available),
                gb(memory_mb.into())
            ),
            "다른 프로그램을 끄고 다시 시작하거나, 서버 목록에서 우클릭한 뒤 설정에서 메모리를 줄이세요.",
        )),
        _ => Ok(()),
    }
}

/// "[10:00:00 INFO]: " 뒤의 내용. 26.4부터는 명령의 결과에 "System chat: "이 붙는다.
/// 채팅은 "<이름> "으로 시작하므로, 내용 전체를 비교하면 명령의 결과와 헷갈리지 않는다.
fn content(line: &str) -> &str {
    let content = line.split_once("]: ").map_or(line, |(_, rest)| rest);
    content.strip_prefix("System chat: ").unwrap_or(content)
}

/// "]: Done (12.3s)!"이 나오면 접속할 수 있다.
fn is_ready(line: &str) -> bool {
    let time = line.split_once("]: Done (").and_then(|(_, rest)| rest.split_once("s)!"));
    time.is_some_and(|(t, _)| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b','))
}

fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            while chars.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_line_is_not_fooled_by_chat() {
        assert!(is_ready("[10:00:00 INFO]: Done (3.241s)! For help, type \"help\""));
        assert!(!is_ready("[10:00:00 INFO]: <Steve> Done (3.2s)!"));
        assert!(!is_ready("[10:00:00 INFO]: Done (soon)!"));
    }

    #[test]
    fn command_results_differ_from_chat() {
        for line in ["[10:00:00 INFO]: Saved the game", "[10:00:00 INFO]: System chat: Saved the game"] {
            assert_eq!(content(line), "Saved the game");
        }
        for line in
            ["[10:00:00 INFO]: <Steve> Saved the game", "[10:00:00 INFO]: <Steve> ]: System chat: Saved the game"]
        {
            assert_ne!(content(line), "Saved the game");
        }
    }

    #[test]
    fn colors_are_removed() {
        assert_eq!(strip_ansi("\u{1b}[38;5;10m초록\u{1b}[0m 끝"), "초록 끝");
    }

    #[test]
    fn busy_port_is_reported() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(preflight(port, 1).unwrap_err().cause.contains("포트"));
        drop(listener);
        assert!(preflight(port, 1).is_ok());
    }
}
