//! 공식 주소에서 Java와 Paper를 실제로 받아, 화면이 부르는 것과 같은 동작으로 켜고 끈다.

mod common;

use std::{fs, net::TcpStream};

use common::App;
use easyserver_core::{process::State, properties};

#[tokio::test(flavor = "multi_thread")]
async fn create_build_restart_and_find_the_building() {
    let temp = tempfile::tempdir().unwrap();
    let app = App::open(temp.path());
    let version = app.0.versions().await.unwrap().remove(0);
    let (id, port) = app.create(version).await;
    assert!(app.view(&id).players[0].pending);
    let file = app.0.folder(&id).unwrap().join("server.properties");
    app.0.duplicate(&id).await.unwrap();
    let copy = app.0.snapshot().servers[1].id.clone();

    app.start(&id).await;
    assert_eq!(app.view(&id).local_address, format!("localhost:{port}"));
    TcpStream::connect(("127.0.0.1", port)).unwrap();

    // 켜져 있는 동안에는 폴더를 건드리는 일을 막고, 같은 포트의 다른 서버는 켜지 않는다.
    assert!(app.0.delete(&id, 0, false).await.is_err());
    assert!(app.0.duplicate(&id).await.is_err());
    assert!(app.0.prepare_update().await.is_err());
    app.0.start(&copy).await.unwrap();
    let view = app.view(&copy);
    assert!(view.state == State::Stopped && view.error.unwrap().cause.contains("포트"));

    // 켜지면 대기하던 사람을 넣는다. 모장 계정 조회가 막힌 곳에서는 안내가 나오는지만 본다.
    app.wait(&id, "화이트리스트 결과", 60, |s, _| !s.players[0].pending || s.error.is_some()).await;
    if app.view(&id).players[0].pending {
        assert!(app.view(&id).error.unwrap().cause.contains("닉네임"));
        println!("미확인: 모장 계정 서비스가 조회를 막아 화이트리스트 추가를 확인하지 못했습니다.");
    }

    app.0.send_command(&id, "forceload add 0 0").unwrap();
    app.0.send_command(&id, "/setblock 0 100 0 minecraft:diamond_block\n").unwrap();
    app.wait_line(&id, "Changed the block").await;
    app.stop(&id).await;
    TcpStream::connect(("127.0.0.1", port)).unwrap_err();

    // 서버가 파일을 다시 써도 안전 기본값과 한글 이름이 유지된다.
    let text = fs::read_to_string(&file).unwrap();
    for key in ["online-mode", "white-list", "enforce-whitelist"] {
        assert_eq!(properties::get(&text, key), Some("true"), "{key}");
    }
    assert_eq!(properties::unescape(properties::get(&text, "motd").unwrap()), "내 서버");

    // 앱을 껐다 켠 것처럼 새로 열어도 같은 서버와 월드가 나온다.
    let app = App::open(temp.path());
    app.start(&id).await;
    app.0.send_command(&id, "execute if block 0 100 0 minecraft:diamond_block run say BUILDING_FOUND").unwrap();
    app.wait_line(&id, "BUILDING_FOUND").await;
    assert!(app.0.shutdown().await);
    assert_eq!(app.view(&id).state, State::Stopped);
    assert!(app.0.start(&id).await.is_err(), "닫는 중에는 켜지지 않아야 함");
}
