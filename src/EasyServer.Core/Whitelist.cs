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
            return LiveFile.Read<IReadOnlyList<string>>(Path.Combine(serverFolder, "whitelist.json"), text =>
            {
                using var doc = JsonDocument.Parse(text);
                return [.. doc.RootElement.EnumerateArray().Select(e => e.GetProperty("name").GetString()!)];
            });
        }
        catch (Exception e) when (e is IOException or JsonException or KeyNotFoundException or InvalidOperationException)
        {
            return []; // 서버를 켜기 전이라 아직 없거나 손으로 고치다 형식이 깨졌다.
        }
    }

    [GeneratedRegex(@"\A[A-Za-z0-9_]{3,16}\z")] private static partial Regex Nickname();
}
