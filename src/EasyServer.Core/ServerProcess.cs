using System.Diagnostics;
using System.Net.NetworkInformation;
using System.Text;
using System.Text.RegularExpressions;

namespace EasyServer.Core;

public enum ServerState { Stopped, Starting, Running, Stopping }

/// <summary>서버 프로세스 하나를 켜고 끄며 콘솔을 중계한다. 이벤트는 백그라운드 스레드에서 온다.</summary>
public sealed partial class ServerProcess(ServerInfo info, string javaPath)
{
    private readonly Lock _gate = new();
    private Process? _process;
    private TaskCompletionSource _exited = new();
    private FriendlyException? _fatal;

    public ServerState State { get; private set; }
    public int Port { get; private set; } = 25565;

    public event Action<string>? Output;
    public event Action<ServerState>? StateChanged;
    public event Action<FriendlyException>? Problem;

    /// <summary>다음에 켤 때 쓸 정보를 바꾼다.</summary>
    public void Update(ServerInfo updated)
    {
        lock (_gate) info = updated;
    }

    public void Start()
    {
        lock (_gate)
        {
            if (State != ServerState.Stopped) return;
            Port = ReadPort(info.Folder);
            CheckPort(Port);
            CheckMemory(info.MemoryMb);

            var start = new ProcessStartInfo(javaPath)
            {
                WorkingDirectory = info.Folder,
                RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
                StandardInputEncoding = new UTF8Encoding(false),
                StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8,
                CreateNoWindow = true, UseShellExecute = false,
            };
            foreach (var arg in new[]
                     {
                         $"-Xmx{info.MemoryMb}M", "-Xms512M", "-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8",
                         "-Dstderr.encoding=UTF-8", "-Dstdin.encoding=UTF-8", "-jar", ServerStore.JarName, "--nogui",
                     })
                start.ArgumentList.Add(arg);

            _fatal = null;
            _exited = new(TaskCreationOptions.RunContinuationsAsynchronously);
            var process = new Process { StartInfo = start };
            process.OutputDataReceived += (_, e) => OnLine(e.Data);
            process.ErrorDataReceived += (_, e) => OnLine(e.Data);
            process.Start();
            ChildProcessGuard.Attach(process);
            _process = process;
            State = ServerState.Starting;
            process.BeginOutputReadLine();
            process.BeginErrorReadLine();
            _ = WatchAsync(process);
        }
        StateChanged?.Invoke(ServerState.Starting);
    }

    public void Send(string command)
    {
        // 줄바꿈이 섞이면 여러 명령으로 실행되므로 한 줄로 만든다.
        var line = command.ReplaceLineEndings(" ").Trim().TrimStart('/');
        lock (_gate)
        {
            if (line.Length == 0 || State is not (ServerState.Running or ServerState.Stopping)) return;
            WriteLine(line);
        }
    }

    /// <summary>월드를 저장하고 끈다. 제한 시간 안에 꺼지지 않으면 false를 돌려주고 강제로 끄지는 않는다.</summary>
    public async Task<bool> StopAsync(TimeSpan timeout)
    {
        Task exited;
        lock (_gate)
        {
            if (State == ServerState.Stopped) return true;
            exited = _exited.Task;
            if (State != ServerState.Stopping)
            {
                State = ServerState.Stopping;
                WriteLine("stop");
            }
        }
        StateChanged?.Invoke(ServerState.Stopping);
        return await Task.WhenAny(exited, Task.Delay(timeout)) == exited;
    }

    public void Kill()
    {
        lock (_gate) _process?.Kill(entireProcessTree: true);
    }

    public static int ReadPort(string folder)
    {
        var file = Path.Combine(folder, "server.properties");
        return File.Exists(file) && int.TryParse(LiveFile.Read(file, text => ServerProperties.Get(text, "server-port")), out var port)
            ? port : 25565;
    }

    private void WriteLine(string line)
    {
        try
        {
            _process!.StandardInput.WriteLine(line);
            _process.StandardInput.Flush();
        }
        catch (Exception e) when (e is IOException or InvalidOperationException) { /* 이미 꺼지는 중이다. */ }
    }

    private void OnLine(string? raw)
    {
        if (raw is null) return;
        var line = AnsiCodes().Replace(raw, "");
        Output?.Invoke(line);
        if (LogDiagnosis.Explain(line) is { } problem)
        {
            if (!line.Contains(LogDiagnosis.UnknownPlayer)) _fatal = problem;
            Problem?.Invoke(problem);
        }
        if (!ReadyLine().IsMatch(line)) return;
        lock (_gate)
        {
            if (State != ServerState.Starting) return;
            State = ServerState.Running;
        }
        StateChanged?.Invoke(ServerState.Running);
    }

    private async Task WatchAsync(Process process)
    {
        await process.WaitForExitAsync();
        bool expected;
        TaskCompletionSource exited;
        lock (_gate)
        {
            // 콘솔에 직접 stop을 입력해 정상 종료한 경우는 종료 코드가 0이다.
            expected = State == ServerState.Stopping || process.ExitCode == 0;
            State = ServerState.Stopped;
            _process = null;
            exited = _exited;
        }
        if (!expected && _fatal is null)
            Problem?.Invoke(new("서버가 예기치 않게 꺼졌습니다.", "콘솔의 마지막 부분에서 오류를 확인하고 다시 시작해 보세요."));
        process.Dispose();
        StateChanged?.Invoke(ServerState.Stopped);
        exited.SetResult();
    }

    private static void CheckPort(int port)
    {
        if (IPGlobalProperties.GetIPGlobalProperties().GetActiveTcpListeners().Any(e => e.Port == port))
            throw new FriendlyException($"{port}번 포트를 다른 프로그램이 이미 쓰고 있습니다.",
                "이미 켜진 마인크래프트 서버를 끄거나, 서버 목록에서 우클릭한 뒤 설정에서 포트를 바꾸세요.");
    }

    private static void CheckMemory(int memoryMb)
    {
        if (SystemMemory.Read() is { } memory && memory.Available < memoryMb)
            throw new FriendlyException(
                $"지금 쓸 수 있는 메모리({memory.Available / 1024.0:0.0}GB)가 서버에 정한 메모리({memoryMb / 1024.0:0.0}GB)보다 적습니다.",
                "다른 프로그램을 끄고 다시 시작하거나, 서버 목록에서 우클릭한 뒤 설정에서 메모리를 줄이세요.");
    }

    [GeneratedRegex(@"\]: Done \([\d.,]+s\)!")] private static partial Regex ReadyLine();
    [GeneratedRegex(@"\x1B\[[0-9;?]*[A-Za-z]")] private static partial Regex AnsiCodes();
}
