namespace EasyServer.Core;

/// <summary>서버 콘솔의 알려진 오류를 한국어 원인과 해결 방법으로 바꾼다.</summary>
public static class LogDiagnosis
{
    /// <summary>서버 상태와 무관한, 명령 하나의 실패.</summary>
    public const string UnknownPlayer = "That player does not exist";

    private static readonly (string Text, string Cause, string Fix)[] Known =
    [
        ("FAILED TO BIND TO PORT", "다른 프로그램이나 서버가 같은 포트를 쓰고 있습니다.",
            "이미 켜진 마인크래프트 서버를 끄거나, 서버 폴더의 server.properties에서 server-port를 바꾸세요."),
        ("Could not reserve enough space", "PC에 서버가 쓸 메모리가 부족합니다.",
            "다른 프로그램을 끄거나, 서버 폴더의 easyserver.json에서 MemoryMb를 줄이고 앱을 다시 켜세요."),
        ("There is insufficient memory for the Java Runtime", "PC에 서버가 쓸 메모리가 부족합니다.",
            "다른 프로그램을 끄거나, 서버 폴더의 easyserver.json에서 MemoryMb를 줄이고 앱을 다시 켜세요."),
        ("java.lang.OutOfMemoryError", "서버에 정해 준 메모리를 모두 썼습니다.",
            "플러그인과 인원을 줄이거나, 서버 폴더의 easyserver.json에서 MemoryMb를 늘리고 앱을 다시 켜세요."),
        ("session.lock: already locked", "이 월드를 다른 서버 프로세스가 이미 쓰고 있습니다.",
            "작업 관리자에서 남아 있는 Java 프로세스를 끄거나 PC를 다시 시작하세요."),
        ("UnsupportedClassVersionError", "서버 버전에 맞지 않는 Java로 실행했습니다.",
            "서버를 새로 만들거나 이 문구를 개발자에게 알려 주세요."),
        (UnknownPlayer, "그 닉네임의 마인크래프트 계정을 찾지 못했습니다.",
            "자바 에디션 닉네임의 철자를 확인하세요. 철자가 맞다면 모장 계정 서비스 장애일 수 있으니 잠시 뒤 다시 추가하세요."),
    ];

    public static FriendlyException? Explain(string line)
    {
        // 채팅(<이름> 내용)에 적힌 문구를 서버 오류로 오해하지 않는다.
        if (line.Contains("]: <") || line.Contains("[Not Secure]")) return null;
        foreach (var (text, cause, fix) in Known)
            if (line.Contains(text, StringComparison.Ordinal)) return new(cause, fix);
        return null;
    }
}
