using System.Text.Json;
using System.Text.RegularExpressions;

namespace EasyServer.Core;

public static partial class Whitelist
{
    /// <summary>콘솔 명령에 그대로 들어가므로 이 검사를 통과한 이름만 쓴다.</summary>
    public static bool IsValidNickname(string name) => Nickname().IsMatch(name);

    public static IReadOnlyList<string> Read(string serverFolder)
    {
        try
        {
            using var doc = JsonDocument.Parse(File.ReadAllText(Path.Combine(serverFolder, "whitelist.json")));
            return [.. doc.RootElement.EnumerateArray().Select(e => e.GetProperty("name").GetString()!)];
        }
        catch (Exception e) when (e is IOException or JsonException or KeyNotFoundException or InvalidOperationException)
        {
            return []; // 아직 없거나 서버가 쓰는 중이다.
        }
    }

    [GeneratedRegex(@"\A[A-Za-z0-9_]{3,16}\z")] private static partial Regex Nickname();
}
