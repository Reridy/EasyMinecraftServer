using Avalonia;
using Avalonia.Headless;
using EasyServer.App;

namespace EasyServer.Tests;

/// <summary>실제 창을 화면 없이 그려 본다. EASYSERVER_SCREENSHOTS를 주면 그림을 저장한다.</summary>
public sealed class ScreenTests
{
    public static class HeadlessApp
    {
        public static AppBuilder BuildAvaloniaApp() => AppBuilder.Configure<App.App>().UseSkia()
            .UseHeadless(new AvaloniaHeadlessPlatformOptions { UseHeadlessDrawing = false });
    }

    [Fact]
    public async Task Create_and_server_screens_render()
    {
        using var temp = new TempFolder();
        using var session = HeadlessUnitTestSession.StartNew(typeof(HeadlessApp));
        await session.Dispatch(async () =>
        {
            var services = new Services(temp.Paths);
            var vm = new MainViewModel(services);
            var window = new MainWindow { DataContext = vm };
            window.Show();
            var create = Assert.IsType<CreateViewModel>(vm.Page);
            Assert.False(create.EulaAccepted);
            await create.CreateCommand.ExecuteAsync(null); // 빈 입력은 안내로 이어져야 한다
            Assert.NotNull(create.Error);
            for (var i = 0; i < 100 && create.Versions.Count == 0; i++) await Task.Delay(100);
            create.Error = null;
            create.Nickname = "Steve";
            await Task.Delay(1500);
            Capture(window, "create");

            var folder = Directory.CreateDirectory(Path.Combine(temp.Paths.Servers, "server")).FullName;
            var info = new ServerInfo
            {
                Name = "촬영용 서버", Version = "26.4.1", Build = 94, JavaRelease = 25, MemoryMb = 4096,
                PendingWhitelist = ["Steve"], Folder = folder,
            };
            services.Store.Save(info);
            var server = new ServerViewModel(services, info);
            vm.Servers.Add(server);
            vm.Selected = server;
            await Task.Delay(300);
            Capture(window, "stopped");

            server.State = ServerState.Running;
            server.PublicAddress = "example.joinmc.link";
            for (var i = 0; i < 60; i++) server.Console.Add($"[12:00:{i:00} INFO]: 콘솔 예시 줄 {i}");
            server.Error = new("25565번 포트를 다른 프로그램이 이미 쓰고 있습니다.", "이미 켜진 마인크래프트 서버를 끄세요.");
            await Task.Delay(300);
            Capture(window, "running");
            return true;
        }, CancellationToken.None);
    }

    private static void Capture(Avalonia.Controls.Window window, string name)
    {
        var frame = window.CaptureRenderedFrame();
        Assert.NotNull(frame);
        if (Environment.GetEnvironmentVariable("EASYSERVER_SCREENSHOTS") is not { Length: > 0 } folder) return;
        Directory.CreateDirectory(folder);
        frame.Save(Path.Combine(folder, name + ".png"), Avalonia.Media.Imaging.PngBitmapEncoderOptions.Default);
    }
}
