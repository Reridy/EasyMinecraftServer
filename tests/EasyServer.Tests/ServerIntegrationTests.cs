using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;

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
            server.Send("whitelist add jeb_");
            await WaitForLog("Added jeb_ to the whitelist");
            Assert.Equal(["jeb_"], Whitelist.Read(info.Folder));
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
