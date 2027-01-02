# ServerNook

이전 이름은 EasyMinecraftServer입니다.

개인 PC로 마인크래프트 자바 에디션 서버를 쉽게 열고, 원하는 만큼 자세히 고치는 Windows 프로그램입니다. **Mojang, Microsoft와 관련 없는 비공식 프로그램입니다.**
Paper 서버 생성, 실행, 공유기 포트를 자동으로 여는(UPnP) 친구 초대, 월드 백업과 되돌리기를 시험하는 단계입니다.

## 받기
[Releases](https://github.com/Reridy/EasyMinecraftServer/releases)에서 `ServerNook-setup.exe`(0.2.0은 `EasyMinecraftServer-setup.exe`)를 받아 실행합니다. 다음부터는 앱 왼쪽 아래의 [업데이트 확인]으로 새 버전을 받습니다.
서버, 백업, Java는 `%LOCALAPPDATA%\EasyMinecraftServer`에 저장되며, 앱을 지워도 남습니다.

## 설치하기 전에 알아 둘 점
- **시험 단계입니다.** 앱의 백업은 같은 드라이브에 저장되니, 중요한 월드의 백업은 다른 곳에도 복사해 두세요. 다른 인터넷을 쓰는 친구가 들어오는 것은 아직 확인하지 못했습니다.
- **코드 서명이 없습니다.** Windows가 "알 수 없는 게시자" 경고를 띄울 수 있습니다. 이 저장소의 Releases가 아닌 곳에서 받은 파일은 실행하지 마세요.
- **[친구 초대]는 내 PC를 인터넷에 엽니다.** 공유기의 포트를 열고, 주소를 받은 사람은 집 IP를 알게 됩니다. 모르는 사람에게 공개하는 서버에는 쓰지 마세요. 포트는 서버를 끄면 닫습니다. 앱이 갑자기 꺼지면 보통 1시간 안에 닫히지만, 일부 공유기에서는 앱을 다시 켤 때까지 열려 있습니다.
- **방화벽 규칙은 남습니다.** 처음 초대할 때 앱이 받은 Java로 들어오는 TCP 연결을 허용하며, 서버를 끄거나 앱을 지워도 규칙은 그대로입니다. 지우려면 "고급 보안이 포함된 Windows Defender 방화벽"의 인바운드 규칙에서 `ServerNook`(0.2.0에서는 `EasyMinecraftServer`)를 삭제하세요.
- **앱이 연결하는 곳:** 새 버전 확인(GitHub, 켤 때와 6시간마다), Java(Adoptium)와 Paper(PaperMC) 내려받기. 이때 앱 이름, 버전, 이 저장소의 주소를 함께 보냅니다. 앱 제작자에게 따로 보내는 정보는 없습니다. Paper 서버는 마인크래프트 파일을 Mojang에서 받고, 기본 설정으로 익명 통계를 [bStats](https://bstats.org)에 보냅니다. 통계는 서버 폴더의 `plugins/bStats/config.yml`에서 끌 수 있습니다.
- 서버를 만들려면 [마인크래프트 EULA](https://www.minecraft.net/ko-kr/eula)에 직접 동의해야 합니다. 이 저장소와 설치 파일에는 마인크래프트나 Paper의 파일이 들어 있지 않습니다.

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

## 라이선스와 문의
이 저장소의 코드는 [MIT 라이선스](LICENSE)입니다. 설치 파일에 들어간 오픈소스의 라이선스는 앱 왼쪽 아래의 [비공식 앱 · 정보]에서 볼 수 있습니다.
만든 사람은 Reridy이며, 문의는 [Issues](https://github.com/Reridy/EasyMinecraftServer/issues)로 받습니다.

Mojang과 Microsoft가 만들거나 승인한 프로그램이 아니며, 두 회사와 관련이 없습니다.
NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
