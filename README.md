# EasyMinecraftServer

개인 PC로 마인크래프트 자바 에디션 서버를 쉽게 열고, 원하는 만큼 자세히 고치는 Windows 프로그램입니다.
첫 조각(Paper 서버 생성, 실행, playit을 통한 친구 초대)을 시험하는 단계입니다.

## 시험판 받기
GitHub의 Actions 탭에서 최근 성공한 `build` 실행을 열고 `EasyMinecraftServer-windows`를 받습니다.
압축을 풀고 `EasyMinecraftServer.exe`를 실행합니다. 서명하지 않은 파일이라 Windows 보안 경고가 뜰 수 있습니다.
서버와 Java는 `%LOCALAPPDATA%\EasyMinecraftServer`에 저장됩니다.

## 개발
.NET 10 SDK가 필요합니다. 통합 시험은 Java와 Paper를 실제로 내려받습니다.

```bash
dotnet test
```

## 문서

- [로드맵](ROADMAP.md)
- [첫 번째 스펙](SPEC/0001-create-run-share.md)

NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
