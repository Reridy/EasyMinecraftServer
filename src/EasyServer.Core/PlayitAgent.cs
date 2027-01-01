using System.Diagnostics;
using System.Text;
using System.Text.Json;

namespace EasyServer.Core;

/// <summary>playitd를 자식 프로세스로 실행하고 표준 입출력(--ipc stdio)으로 상태를 읽는다.</summary>
public sealed class PlayitAgent(AppPaths paths, Downloader downloader)
{
    private const string Release = "https://github.com/playit-cloud/playit-agent/releases/download/v2.1.1/";
    private Process? _process;
    private volatile string _state = "stopped";

    public string SecretPath => Path.Combine(paths.Playit, "playit.toml");
    /// <summary>playitd가 알려 준 상태. running이면 터널이 열려 있다.</summary>
    public string State => _state;
    public event Action<string>? StateChanged;

    public static string ExecutableName => OperatingSystem.IsWindows() ? "playitd-2.1.1.exe" : "playitd-2.1.1";

    public async Task<string> EnsureInstalledAsync(IProgress<double>? progress = null, CancellationToken ct = default)
    {
        var exe = Path.Combine(paths.Playit, ExecutableName);
        if (File.Exists(exe)) return exe;
        // Linux 파일은 개발과 시험에만 쓴다.
        var (file, sha) = OperatingSystem.IsWindows()
            ? ("playitd-windows-x86_64.exe", "386ac5b8a10d21fa249f7a5698b14a1770266ef820eed7d84f687f1ea7324ed3")
            : ("playit-linux-amd64", LinuxSha256);
        await downloader.DownloadAsync(Release + file, sha, exe, progress, ct);
        if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(exe, UserOnly | UnixFileMode.UserExecute);
        return exe;
    }

    public string? ReadSecret() => File.Exists(SecretPath)
        ? File.ReadLines(SecretPath).Where(l => l.StartsWith("secret_key")).Select(l => l.Split('"')).FirstOrDefault(p => p.Length > 1)?[1]
        : null;

    public void SaveSecret(string secret)
    {
        if (secret.Length == 0 || !secret.All(char.IsAsciiHexDigit))
            throw new FriendlyException("playit 연결 키의 형식이 예상과 다릅니다.", "앱 업데이트가 필요할 수 있습니다. 개발자에게 알려 주세요.");
        Directory.CreateDirectory(paths.Playit);
        var options = new FileStreamOptions { Mode = FileMode.Create, Access = FileAccess.Write };
        if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UserOnly;
        using var writer = new StreamWriter(SecretPath, new UTF8Encoding(false), options);
        writer.Write($"secret_key = \"{secret}\"\n");
    }

    public void ForgetSecret() => File.Delete(SecretPath);

    public void Start(string exe)
    {
        if (_process is not null) return;
        var start = new ProcessStartInfo(exe)
        {
            WorkingDirectory = paths.Playit,
            RedirectStandardInput = true, RedirectStandardOutput = true,
            StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8,
            CreateNoWindow = true, UseShellExecute = false,
        };
        foreach (var arg in new[] { "--ipc", "stdio", "--secret-path", SecretPath, "--log-path", Path.Combine(paths.Playit, "playitd.log") })
            start.ArgumentList.Add(arg);
        var process = Process.Start(start)!;
        ChildProcessGuard.Attach(process);
        _process = process;
        SetState("starting");
        process.StandardInput.WriteLine("""{"ipc_version":3,"request_id":1,"request":{"type":"subscribe"}}""");
        process.StandardInput.Flush();
        _ = ReadAsync(process);
    }

    public async Task StopAsync()
    {
        if (_process is not { } process) return;
        try
        {
            process.StandardInput.Close(); // 표준 입력을 닫으면 playitd가 스스로 끝난다.
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            await process.WaitForExitAsync(timeout.Token);
        }
        catch (OperationCanceledException) { process.Kill(); }
        catch (Exception e) when (e is InvalidOperationException or IOException) { /* 이미 끝났다. */ }
    }

    private async Task ReadAsync(Process process)
    {
        while (await process.StandardOutput.ReadLineAsync() is { } line)
            if (ParseState(line) is { } state) SetState(state);
        await process.WaitForExitAsync();
        _process = null;
        process.Dispose();
        SetState("stopped");
    }

    /// <summary>구독 응답과 lifecycle 이벤트에서 상태 이름을 꺼낸다. 다른 메시지는 null.</summary>
    public static string? ParseState(string line)
    {
        try
        {
            using var doc = JsonDocument.Parse(line);
            var data = doc.RootElement.GetProperty("data");
            switch (doc.RootElement.GetProperty("message_kind").GetString())
            {
                case "response" when data.GetProperty("response") is var r && r.GetProperty("type").GetString() == "subscribe":
                    return r.GetProperty("data").GetProperty("snapshot").GetProperty("lifecycle").GetProperty("state").GetString();
                case "event" when data.GetProperty("event") is var e && e.GetProperty("type").GetString() == "lifecycle":
                    return e.GetProperty("data").GetProperty("state").GetString();
            }
        }
        catch (Exception e) when (e is JsonException or KeyNotFoundException or InvalidOperationException) { }
        return null;
    }

    private void SetState(string state)
    {
        if (_state == state) return;
        _state = state;
        StateChanged?.Invoke(state);
    }

    private const UnixFileMode UserOnly = UnixFileMode.UserRead | UnixFileMode.UserWrite;
    private const string LinuxSha256 = "b7ec3d5894257881b47b0955f67c5e23961338c934e5fdbbabfe44ad9330eb09";
}
