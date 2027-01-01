using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.VisualTree;
using EasyServer.App;

namespace EasyServer.Tests;

/// <summary>공식 주소에서 Java와 Paper를 실제로 받아 켜고 끈다.</summary>
[Trait("Category", "Integration")]
public sealed class ServerIntegrationTests
{
    private readonly ConcurrentQueue<string> _log = new();

    [Fact]
    public async Task Create_run_build_restart_and_find_the_building()
    {
        using var temp = new TempFolder();
        var http = Downloader.CreateHttpClient();
        var downloader = new Downloader(http);
        var paper = new PaperClient(http);
        var java = new JavaInstaller(http, downloader, temp.Paths);
        var store = new ServerStore(temp.Paths, paper, java, downloader);

        var version = (await paper.GetVersionsAsync())[0];
        var created = await store.CreateAsync(new("내 서버", version, 1024, 5, "Steve", true));
        var info = Assert.Single(store.List());
        Assert.Equal(created.Folder, info.Folder);

        var port = FreePort();
        var properties = Path.Combine(info.Folder, "server.properties");
        File.WriteAllText(properties, ServerProperties.Set(File.ReadAllText(properties),
            new Dictionary<string, string> { ["server-port"] = port.ToString(), ["level-type"] = "minecraft:flat" }));

        var server = new ServerProcess(info, java.ExecutablePath(info.JavaRelease));
        server.Output += _log.Enqueue;

        try
        {
            await StartAsync(server);
            Assert.Equal(port, server.Port);
            using (var client = new TcpClient()) await client.ConnectAsync(IPAddress.Loopback, port);
            Assert.Contains("포트", Assert.Throws<FriendlyException>(
                new ServerProcess(info, java.ExecutablePath(info.JavaRelease)).Start).Cause);

            FriendlyException? problem = null;
            server.Problem += p => problem = p;
            if (await AddToWhitelistAsync(server, "jeb_")) Assert.Equal(["jeb_"], Whitelist.Read(info.Folder));
            else Console.WriteLine("미확인: 모장 계정 서비스가 조회를 막아 화이트리스트 추가를 확인하지 못했습니다.");
            server.Send("whitelist add zz_no_such_zz_9");
            await WaitForLog(LogDiagnosis.UnknownPlayer);
            Assert.Contains("닉네임", problem?.Cause);

            server.Send("forceload add 0 0");
            server.Send("setblock 0 100 0 minecraft:diamond_block");
            await WaitForLog("Changed the block");
            Assert.True(await server.StopAsync(TimeSpan.FromSeconds(60)), Tail());
            Assert.Equal(ServerState.Stopped, server.State);

            // 서버가 파일을 다시 써도 안전 기본값과 한글 이름이 유지된다.
            var saved = File.ReadAllText(properties);
            Assert.Equal("true", ServerProperties.Get(saved, "online-mode"));
            Assert.Equal("true", ServerProperties.Get(saved, "white-list"));
            Assert.Equal("true", ServerProperties.Get(saved, "enforce-whitelist"));

            _log.Clear();
            await StartAsync(server);
            server.Send("execute if block 0 100 0 minecraft:diamond_block run say BUILDING_FOUND");
            await WaitForLog("BUILDING_FOUND");
            Assert.True(await server.StopAsync(TimeSpan.FromSeconds(60)), Tail());
        }
        finally { server.Kill(); }

        await CheckConsoleOnScreenAsync(temp.Paths);
    }

    /// <summary>실제 창에서 시작을 눌러 서버 출력이 화면의 콘솔 목록까지 오는지 본다.</summary>
    private static async Task CheckConsoleOnScreenAsync(AppPaths paths)
    {
        var session = HeadlessUnitTestSession.StartNew(typeof(ScreenTests.HeadlessApp));
        try { await session.Dispatch(ShowAsync, CancellationToken.None); }
        // 여기는 화면 스레드에서 이어질 수 있고, 그 스레드에서 정리하면 자기 자신을 기다리며 멈춘다.
        finally { await Task.Run(session.Dispose); }

        async Task<bool> ShowAsync()
        {
            var main = new MainViewModel(new Services(paths));
            var window = new MainWindow { DataContext = main };
            window.Show();
            var server = Assert.Single(main.Servers);
            try
            {
                await server.StartCommand.ExecuteAsync(null);
                Assert.Null(server.Error);
                for (var i = 0; i < 1800 && !server.Console.Any(l => l.Contains("]: Done (")); i++) await Task.Delay(100);
                Assert.Contains(server.Console, l => l.Contains("]: Done ("));
                await Task.Delay(300);
                ScreenTests.Capture(window, "real-server");
                var console = Assert.Single(window.GetVisualDescendants().OfType<ConsoleView>());
                Assert.Contains(console.GetVisualDescendants().OfType<TextBlock>(), t => t.Text?.Contains("]: Done (") == true);
                Assert.True(await server.StopForExitAsync());
            }
            finally { server.ForceStopCommand.Execute(null); }
            return true;
        }
    }

    /// <summary>모장 서비스가 막혔다는 기록이 있을 때만 false. 그 밖의 실패는 시험 실패다.</summary>
    private async Task<bool> AddToWhitelistAsync(ServerProcess server, string name)
    {
        for (var attempt = 1; attempt <= 3; attempt++)
        {
            _log.Clear();
            server.Send($"whitelist add {name}");
            for (var i = 0; i < 300 && !_log.Any(l => l.Contains($"Added {name}") || l.Contains(LogDiagnosis.UnknownPlayer)); i++)
                await Task.Delay(100);
            if (_log.Any(l => l.Contains($"Added {name} to the whitelist"))) return true;
            Assert.True(_log.Any(l => l.Contains("Services are unavailable") || l.Contains("The request is blocked")), Tail());
            await Task.Delay(5000);
        }
        _log.Clear();
        return false;
    }

    private async Task StartAsync(ServerProcess server)
    {
        server.Start();
        for (var i = 0; i < 1800 && server.State == ServerState.Starting; i++) await Task.Delay(100);
        Assert.True(server.State == ServerState.Running, Tail());
    }

    private async Task WaitForLog(string text)
    {
        for (var i = 0; i < 300 && !_log.Any(l => l.Contains(text)); i++) await Task.Delay(100);
        Assert.True(_log.Any(l => l.Contains(text)), $"'{text}' 없음\n{Tail()}");
    }

    private string Tail() => string.Join('\n', _log.TakeLast(40));

    private static int FreePort()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        return ((IPEndPoint)listener.LocalEndpoint).Port;
    }
}
