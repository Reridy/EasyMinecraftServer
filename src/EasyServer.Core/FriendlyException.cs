namespace EasyServer.Core;

/// <summary>사용자에게 그대로 보여 줄 수 있는 오류. 원인과 해결 방법을 함께 담는다.</summary>
public sealed class FriendlyException(string cause, string fix, Exception? inner = null)
    : Exception($"{cause}\n{fix}", inner)
{
    public string Cause { get; } = cause;
    public string Fix { get; } = fix;

    public static FriendlyException From(Exception e) => e switch
    {
        FriendlyException f => f,
        HttpRequestException or TaskCanceledException or TimeoutException => new(
            "인터넷에서 필요한 파일이나 정보를 받지 못했습니다.",
            "인터넷 연결을 확인하고 잠시 뒤 다시 시도하세요. 계속되면 백신이나 방화벽이 막는지 확인하세요.", e),
        UnauthorizedAccessException => new(
            "파일이나 폴더에 쓸 권한이 없습니다.",
            "백신이 막고 있는지, 다른 프로그램이 파일을 열고 있는지 확인하세요.", e),
        IOException io when (io.HResult & 0xFFFF) is 112 or 39 || io.Message.Contains("No space left") => new(
            "디스크 공간이 부족합니다.", "최소 3GB의 빈 공간을 만든 뒤 다시 시도하세요.", e),
        _ => new($"예상하지 못한 오류가 났습니다: {e.Message}", "다시 시도해도 같다면 이 문구를 개발자에게 알려 주세요.", e),
    };
}
