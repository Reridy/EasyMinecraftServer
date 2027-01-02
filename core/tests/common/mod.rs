#![allow(dead_code)] // 시험마다 쓰는 것이 다르다.

use std::{fs, sync::Arc, time::Duration};

use easyserver_core::{
    controller::{Controller, ServerView},
    paper::PaperVersion,
    paths::Paths,
    process::State,
    properties,
    store::CreateRequest,
};

pub struct App(pub Arc<Controller>);

/// 시험이 실패해도 서버를 끈다. Windows에서는 켜진 서버의 출력을 기다리느라 시험이 끝나지 않는다.
impl Drop for App {
    fn drop(&mut self) {
        for server in self.0.snapshot().servers {
            let _ = self.0.force_stop(&server.id);
        }
    }
}

impl App {
    pub fn open(root: &std::path::Path) -> Self {
        Self(Controller::new(Paths::new(root), "0.0.0", "http://127.0.0.1:1", None))
    }

    pub fn view(&self, id: &str) -> ServerView {
        self.0.snapshot().servers.into_iter().find(|s| s.id == id).expect("서버")
    }

    /// 바뀌었다는 알림만 따라가며 기다린다. 알림이 끊기면 화면도 멈추므로 여기서 실패한다.
    pub async fn wait(&self, id: &str, what: &str, seconds: u64, done: impl Fn(&ServerView, &[String]) -> bool) {
        let found = tokio::time::timeout(Duration::from_secs(seconds), async {
            while !done(&self.view(id), &self.console(id)) {
                self.0.changed().await;
            }
        });
        if found.await.is_err() {
            panic!("{what} 없음: {:?}\n{}", self.view(id), self.console(id).join("\n"));
        }
    }

    pub async fn wait_line(&self, id: &str, text: &str) {
        self.wait(id, text, 30, |_, lines| lines.iter().any(|l| l.contains(text))).await;
    }

    pub async fn start(&self, id: &str) {
        self.0.start(id).await.unwrap();
        self.wait(id, "실행 중", 180, |s, _| s.state == State::Running || s.error.is_some()).await;
        assert_eq!(self.view(id).error, None, "{}", self.console(id).join("\n"));
        self.wait_line(id, "]: Done (").await;
    }

    pub async fn stop(&self, id: &str) {
        self.0.stop(id).await.unwrap();
        self.wait(id, "꺼짐", 5, |s, _| s.state == State::Stopped).await;
    }

    pub fn console(&self, id: &str) -> Vec<String> {
        self.0.console(id, 0).unwrap().lines
    }

    /// 평지에 빈 포트를 쓰는 서버.
    pub async fn create(&self, version: PaperVersion) -> (String, u16) {
        let request = CreateRequest {
            name: "내 서버".into(),
            version,
            memory_mb: 1024,
            max_players: 5,
            owner_nickname: "jeb_".into(),
            eula_accepted: true,
        };
        let id = self.0.create(request).await.unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut settings = self.0.settings(&id).unwrap();
        settings.port = port;
        self.0.apply_settings(&id, settings).unwrap();
        let file = self.0.folder(&id).unwrap().join("server.properties");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, properties::set(&text, &[("level-type", "minecraft:flat".into())])).unwrap();
        (id, port)
    }
}
