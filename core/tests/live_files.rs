//! 켜진 Paper 서버의 파일을 앱이 읽을 수 있는지, 읽는 동안 서버가 저장할 수 있는지 확인한다.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use easyserver_core::{controller::Controller, paths::Paths, process::State, properties, store::CreateRequest};

fn files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() { files(&entry.path(), found) } else { found.push(entry.path()) }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn server_can_save_while_its_files_are_read() {
    let temp = tempfile::tempdir().unwrap();
    let app = Controller::new(Paths::new(temp.path()), "0.0.0", "http://127.0.0.1:1", None);
    let wanted = std::env::var("PAPER").unwrap_or_else(|_| "26.4.1".into());
    let version = app.versions().await.unwrap().into_iter().find(|v| v.id == wanted).unwrap();
    let request = CreateRequest {
        name: "probe".into(),
        version,
        memory_mb: 1024,
        max_players: 5,
        owner_nickname: "jeb_".into(),
        eula_accepted: true,
    };
    let id = app.create(request).await.unwrap();
    let folder = app.folder(&id).unwrap();
    let mut settings = app.settings(&id).unwrap();
    settings.port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    app.apply_settings(&id, settings).unwrap();
    let file = folder.join("server.properties");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, properties::set(&text, &[("level-type", "minecraft:flat".into())])).unwrap();

    let lines = || app.console(&id, 0).unwrap().lines;
    let wait = async |text: &str, count: usize| {
        for _ in 0..600 {
            if lines().iter().filter(|l| l.contains(text)).count() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("{text} 없음\n{}", lines().join("\n"));
    };
    app.start(&id).await.unwrap();
    wait("]: Done (", 1).await;
    for command in ["minecraft:list", "minecraft:save-off", "minecraft:save-off", "forceload add 0 0"] {
        app.send_command(&id, command).unwrap();
    }
    app.send_command(&id, "minecraft:save-all flush").unwrap();
    wait("Saved the game", 1).await;

    let mut all = vec![];
    files(&folder, &mut all);
    let mut blocked = vec![];
    for file in &all {
        if let Err(e) = fs::read(file) {
            println!("읽기 거부: {} {:?} {e}", file.display(), e.raw_os_error());
            blocked.push(file.file_name().unwrap().to_owned());
        }
    }
    println!("파일 {}개 중 읽지 못한 것 {blocked:?}", all.len());

    // 꺼진 저장 중에 멀리 있는 땅을 만들고 내려도 지형 파일이 바뀌는가
    let stamp = |f: &PathBuf| fs::metadata(f).map(|m| (m.len(), m.modified().unwrap())).ok();
    let region = |all: &[PathBuf]| -> Vec<_> {
        all.iter().filter(|f| f.extension().is_some_and(|e| e == "mca")).map(|f| (f.clone(), stamp(f))).collect()
    };
    let before = region(&all);
    app.send_command(&id, "forceload add 3000 3000 3100 3100").unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    app.send_command(&id, "forceload remove all").unwrap();
    tokio::time::sleep(Duration::from_secs(25)).await;
    let mut now = vec![];
    files(&folder, &mut now);
    let changed: Vec<_> = region(&now).into_iter().filter(|r| !before.contains(r)).map(|r| r.0).collect();
    println!("저장을 끈 동안 바뀐 지형 파일: {changed:?}");

    // 모든 파일을 연 채로 저장시킨다
    let held: Vec<_> = now.iter().filter_map(|f| fs::File::open(f).ok()).collect();
    let level = all.iter().find(|f| f.ends_with("world/level.dat")).unwrap().clone();
    let (old_level, before) = (stamp(&level), region(&now));
    for command in ["forceload add 0 0", "setblock 0 100 0 minecraft:diamond_block", "save-on", "save-all flush"] {
        app.send_command(&id, command).unwrap();
    }
    wait("Saved the game", 2).await;
    app.send_command(&id, "save-all flush").unwrap();
    wait("Saved the game", 3).await;
    let changed = before.iter().filter(|(f, s)| stamp(f) != *s).count();
    println!("연 채로 저장: 바뀐 지형 파일 {changed}개, level.dat 바뀜 {}", stamp(&level) != old_level);
    drop(held);
    app.stop(&id).await.unwrap();
    let text = lines().join("\n");
    println!("{text}");
    assert!(app.snapshot().servers[0].state == State::Stopped);
    assert!(blocked.iter().all(|n| n == "session.lock"), "{blocked:?}");
    assert!(changed > 0 && stamp(&level) != old_level);
    assert!(!text.contains("Exception") && !text.contains("Failed to"), "저장 오류");
}
