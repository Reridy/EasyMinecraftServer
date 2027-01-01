using System.Text;

namespace EasyServer.Core;

/// <summary>server.properties에서 지정한 항목만 고치고 나머지 줄과 주석은 그대로 둔다.</summary>
public static class ServerProperties
{
    public static string Set(string content, IReadOnlyDictionary<string, string> changes)
    {
        var newline = content.Contains("\r\n") ? "\r\n" : "\n";
        var lines = content.Length == 0 ? [] : content.Split('\n').Select(l => l.TrimEnd('\r')).ToList();
        if (lines.Count > 0 && lines[^1].Length == 0) lines.RemoveAt(lines.Count - 1);
        foreach (var (key, value) in changes)
        {
            var line = $"{key}={Escape(value)}";
            var index = lines.FindLastIndex(l => KeyOf(l) == key); // 중복되면 마지막 값이 적용된다
            if (index >= 0) lines[index] = line;
            else lines.Add(line);
        }
        return string.Join(newline, lines) + newline;
    }

    public static string? Get(string content, string key) =>
        content.Split('\n').Select(l => l.TrimEnd('\r')).LastOrDefault(l => KeyOf(l) == key) is { } line
            ? line[(line.IndexOf('=') + 1)..].Trim()
            : null;

    /// <summary>파일에 적힌 값에서 \uXXXX 같은 이스케이프를 푼다.</summary>
    public static string Unescape(string value)
    {
        var sb = new StringBuilder();
        for (var i = 0; i < value.Length; i++)
        {
            if (value[i] != '\\' || i + 1 == value.Length) { sb.Append(value[i]); continue; }
            var c = value[++i];
            if (c == 'u' && i + 4 < value.Length
                && ushort.TryParse(value.AsSpan(i + 1, 4), System.Globalization.NumberStyles.AllowHexSpecifier, null, out var code))
            {
                sb.Append((char)code);
                i += 4;
            }
            else sb.Append(c switch { 'n' => '\n', 't' => '\t', 'r' => '\r', _ => c });
        }
        return sb.ToString();
    }

    private static string? KeyOf(string line)
    {
        var equals = line.IndexOf('=');
        return equals <= 0 || line.TrimStart().StartsWith('#') ? null : line[..equals].Trim();
    }

    // 버전에 따라 파일 인코딩이 달라 비 ASCII 문자는 \uXXXX로 쓴다.
    private static string Escape(string value)
    {
        var sb = new StringBuilder();
        foreach (var c in value)
            sb.Append(c switch
            {
                '\\' => @"\\",
                '\n' => @"\n",
                '\r' => "",
                < ' ' or > '~' => $@"\u{(int)c:X4}",
                _ => c.ToString(),
            });
        return sb.ToString();
    }
}
