# EasyMinecraftServer

개인 PC로 마인크래프트 자바 에디션 서버를 쉽게 열고, 원하는 만큼 자세히 고치는 Windows 프로그램입니다.
Paper 서버 생성, 실행, 공유기 포트를 자동으로 여는(UPnP) 친구 초대, 월드 백업과 되돌리기를 시험하는 단계입니다.

## 받기
저장소의 Releases에서 `EasyMinecraftServer-setup.exe`를 받아 실행합니다. 아직 릴리스가 없으면 Actions 탭에서 최근 성공한 `build` 실행의 `EasyMinecraftServer-setup.exe`를 받습니다.
서명하지 않은 파일이라 Windows 보안 경고가 뜰 수 있습니다. 그다음부터는 앱 왼쪽 아래의 [업데이트 확인]으로 새 버전을 받습니다.
서버, 백업, Java는 `%LOCALAPPDATA%\EasyMinecraftServer`에 저장되며, 앱을 지워도 남습니다.

## 개발
Rust와 Node.js 22가 필요합니다. 시험은 Java와 Paper를 실제로 내려받습니다.

```bash
npm ci
npm run tauri dev
cargo test -p easyserver-core
```

`EASYSERVER_HOME`으로 서버를 저장할 위치를 바꿀 수 있습니다. 새 버전은 `Cargo.toml`의 `version`을 올려 main에 합치면 릴리스됩니다.

## 문서

- [로드맵](ROADMAP.md)
- 스펙: [서버 만들기와 친구 초대](SPEC/0001-create-run-share.md), [우클릭 메뉴](SPEC/0001-1-server-menu.md), [Rust 전환과 업데이트](SPEC/0001-2-rust-and-update.md), [공유기 포트 자동 열기](SPEC/0001-3-upnp.md), [백업과 되돌리기](SPEC/0002-1-backup.md)

NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
