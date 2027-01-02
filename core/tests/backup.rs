//! 실제 Paper 서버를 켠 채로 백업하고 되돌린다.

mod common;

use std::{fs, path::Path, time::Duration};

use common::App;
use easyserver_core::{
    backup::{Backup, Reason},
    process::State,
    properties,
};

impl App {
    fn backups(&self, id: &str, reason: Reason) -> Vec<Backup> {
        self.0.backups(id).unwrap().items.into_iter().filter(|b| b.manifest.reason == reason).collect()
    }

    fn send(&self, id: &str, command: &str) {
        self.0.send_command(id, command).unwrap();
    }

    fn count(&self, id: &str, text: &str) -> usize {
        self.console(id).iter().filter(|l| l.contains(text)).count()
    }

    async fn saved(&self, id: &str) {
        self.wait(id, "백업 끝", 60, |s, _| s.backup_step.is_none()).await;
    }

    /// 켜고 자동 백업까지 기다린다.
    async fn started(&self, id: &str, autos: usize) {
        self.wait(id, "자동 백업", 180, |s, _| {
            s.state == State::Running && s.backup_step.is_none() && self.backups(id, Reason::Auto).len() == autos
        })
        .await;
    }

    async fn restore(&self, id: &str, backup: &Backup, autos: usize) {
        self.0.restore(id, &backup.file, false, true).await.unwrap();
        self.started(id, autos).await;
    }

    async fn expect_block(&self, id: &str, block: &str) {
        self.send(id, &format!("execute if block 0 100 0 minecraft:{block} run say FOUND_{block}"));
        self.wait_line(id, &format!("FOUND_{block}")).await;
    }
}

fn open_all(folder: &Path, held: &mut Vec<fs::File>, blocked: &mut Vec<String>) {
    for entry in fs::read_dir(folder).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() {
            open_all(&entry.path(), held, blocked);
        } else if fs::read(entry.path()).is_err() {
            blocked.push(entry.file_name().into_string().unwrap());
        } else if let Ok(file) = fs::File::open(entry.path()) {
            held.push(file);
        }
    }
}

async fn back_up_and_restore(version: &str) {
    let temp = tempfile::tempdir().unwrap();
    let app = App::open(temp.path());
    let version = app.0.versions().await.unwrap().into_iter().find(|v| v.id == version).unwrap();
    let (id, _) = app.create(version).await;
    let id = id.as_str();
    let folder = app.0.folder(id).unwrap();
    assert!(app.0.back_up(id, "").await.unwrap_err().cause.contains("아직 월드가 없어"));

    app.0.start(id).await.unwrap();
    app.started(id, 1).await;
    assert_eq!(app.0.online(id).await.unwrap(), Some(0));

    // 앱이 모든 파일을 연 채로도 서버는 월드를 저장한다.
    app.send(id, "forceload add 0 0");
    app.send(id, "setblock 0 100 0 minecraft:gold_block");
    app.wait_line(id, "Changed the block").await;
    let (mut held, mut blocked) = (vec![], vec![]);
    open_all(&folder, &mut held, &mut blocked);
    let level = folder.join("world/level.dat");
    let before = fs::metadata(&level).unwrap().modified().unwrap();
    println!("열린 파일 {}개, 읽지 못한 파일 {blocked:?}", held.len());
    let saves = app.count(id, "Saved the game");
    app.send(id, "save-all flush");
    app.wait(id, "저장", 60, |_, _| app.count(id, "Saved the game") > saves).await;
    app.send(id, "save-all flush");
    app.wait(id, "저장", 60, |_, _| app.count(id, "Saved the game") > saves + 1).await;
    assert_ne!(fs::metadata(&level).unwrap().modified().unwrap(), before);
    drop(held);
    assert!(blocked.iter().all(|n| n == "session.lock"));

    app.0.back_up(id, " 보스전 직전 ").await.unwrap();
    app.saved(id).await;
    let gold = app.backups(id, Reason::Manual).remove(0);
    assert_eq!((gold.manifest.name.as_str(), &gold.manifest.skipped), ("보스전 직전", &vec![]));
    app.wait(id, "저장 다시 켜기", 10, |_, _| app.count(id, "Automatic saving is now enabled") == 2).await;
    assert_eq!(app.view(id).state, State::Running);

    // 사용자가 꺼 둔 자동 저장은 켜지 않는다.
    app.send(id, "save-off");
    app.wait(id, "저장 끄기", 10, |_, _| app.count(id, "Automatic saving is now disabled") == 3).await;
    app.0.back_up(id, "").await.unwrap();
    app.send(id, "say AFTER_BACKUP");
    app.wait_line(id, "AFTER_BACKUP").await;
    assert_eq!(app.count(id, "Automatic saving is now enabled"), 2);
    app.send(id, "save-on");

    // 월드만 되돌리면 설정은 그대로다.
    app.send(id, "setblock 0 100 0 minecraft:air");
    app.send(id, "whitelist off");
    app.wait_line(id, "Whitelist is now turned off").await;
    app.restore(id, &gold, 2).await;
    app.expect_block(id, "gold_block").await;
    let text = fs::read_to_string(folder.join("server.properties")).unwrap();
    assert_eq!(properties::get(&text, "white-list"), Some("false"));

    // 잘못 되돌렸으면 되돌리기 직전으로 다시 간다.
    let broken = app.backups(id, Reason::BeforeRestore).remove(0);
    app.restore(id, &broken, 3).await;
    app.expect_block(id, "air").await;

    // 백업하는 중에 끄면 백업을 그만두고 바로 끈다.
    let count = app.0.backups(id).unwrap().items.len();
    let backing_up = {
        let (app, id) = (app.0.clone(), id.to_owned());
        tokio::spawn(async move { app.back_up(&id, "취소").await })
    };
    app.wait(id, "백업 시작", 10, |s, _| s.backup_step.is_some()).await;
    app.stop(id).await;
    let _ = tokio::time::timeout(Duration::from_secs(10), backing_up).await.expect("백업이 멈추지 않음");
    let dir = app.0.backup_folder(id).unwrap();
    println!("끄기 전 {count}개, 끈 뒤 {}개", app.0.backups(id).unwrap().items.len());
    assert!(fs::read_dir(&dir).unwrap().flatten().all(|f| f.path().extension().unwrap() == "zip"));

    // 꺼진 서버는 설정까지 되돌리고, 꺼진 채로 둔다.
    app.0.restore(id, &gold.file, true, false).await.unwrap();
    assert_eq!(app.view(id).state, State::Stopped);
    let text = fs::read_to_string(folder.join("server.properties")).unwrap();
    assert_eq!(properties::get(&text, "white-list"), Some("true"));
    app.0.start(id).await.unwrap();
    app.wait_line(id, "]: Done (").await;
    app.expect_block(id, "gold_block").await;
    let log = app.console(id).join("\n");
    assert!(!log.contains("Exception") && app.view(id).error.is_none(), "{:?}\n{log}", app.view(id).error);
    assert!(app.0.shutdown().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_world_folder() {
    back_up_and_restore("26.4.1").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_for_each_dimension() {
    back_up_and_restore("1.21.11").await;
}
