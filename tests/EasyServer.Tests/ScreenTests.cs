using System.Collections.ObjectModel;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.VisualTree;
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

    /// <summary>서버 출력은 백그라운드 스레드에서 온다. 그 경로 그대로 콘솔 목록까지 와야 한다.</summary>
    [Fact]
    public async Task Output_from_a_background_thread_reaches_the_console()
    {
        using var temp = new TempFolder();
        using var session = HeadlessUnitTestSession.StartNew(typeof(HeadlessApp));
        await session.Dispatch(async () =>
        {
            var folder = Directory.CreateDirectory(Path.Combine(temp.Paths.Servers, "server")).FullName;
            var server = new ServerViewModel(new Services(temp.Paths), new ServerInfo
            {
                Name = "로그 시험", Version = "26.4.1", Build = 94, JavaRelease = 25, MemoryMb = 1024, Folder = folder,
            });
            foreach (var line in new[] { "첫 줄", "둘째 줄" })
            {
                var thread = new Thread(() => server.OnOutput(line));
                thread.Start();
                thread.Join();
                for (var i = 0; i < 50 && !server.Console.Contains(line); i++) await Task.Delay(100);
                Assert.Contains(line, server.Console);
            }
            return true;
        }, CancellationToken.None);
    }

    /// <summary>칸이 줄거나 긴 줄이 쏟아져도 마지막 줄을 따라가고, 위로 올려 읽는 동안에는 따라가지 않는다.</summary>
    [Fact]
    public async Task Console_follows_new_lines_until_the_user_scrolls_up()
    {
        using var session = HeadlessUnitTestSession.StartNew(typeof(HeadlessApp));
        await session.Dispatch(async () =>
        {
            var lines = new ObservableCollection<string>();
            var console = new ConsoleView { ItemsSource = lines };
            var window = new Window { Width = 600, Height = 500, Content = console };
            window.Show();

            async Task AddAsync(string name)
            {
                for (var burst = 0; burst < 4; burst++)
                {
                    for (var i = 0; i < 30; i++) lines.Add(i % 7 == 0 ? new string('가', 400) : $"줄 {i}");
                    while (lines.Count > 1000) lines.RemoveAt(0);
                    await Task.Delay(50);
                }
                lines.Add(name);
                await Task.Delay(200);
            }
            bool IsVisible(string text) => console.GetVisualDescendants().OfType<TextBlock>().Any(t => t.Text == text
                && t.TranslatePoint(default, console) is { Y: >= 0 } p && p.Y + t.Bounds.Height <= console.Bounds.Height);

            await AddAsync("첫 끝");
            Assert.True(IsVisible("첫 끝"));
            window.Height = 300; // 오류 안내가 떠서 콘솔 칸이 줄어든 상황
            await Task.Delay(100);
            await AddAsync("줄어든 뒤 끝");
            Assert.True(IsVisible("줄어든 뒤 끝"));

            var scroll = Assert.IsType<ScrollViewer>(console.Scroll);
            scroll.Offset = new Vector(0, 200);
            await Task.Delay(100);
            var reading = scroll.Offset;
            await AddAsync("둘째 끝");
            Assert.False(IsVisible("둘째 끝"));
            Assert.InRange(scroll.Offset.Y, reading.Y - 50, reading.Y + 50);

            scroll.ScrollToEnd();
            await Task.Delay(100);
            await AddAsync("셋째 끝");
            Assert.True(IsVisible("셋째 끝"));
            for (var i = 0; i < 8; i++) await AddAsync($"오래된 줄을 버린 뒤 끝 {i}");
            Assert.True(IsVisible("오래된 줄을 버린 뒤 끝 7"));
            return true;
        }, CancellationToken.None);
    }

    internal static void Capture(Avalonia.Controls.Window window, string name)
    {
        var frame = window.CaptureRenderedFrame();
        Assert.NotNull(frame);
        if (Environment.GetEnvironmentVariable("EASYSERVER_SCREENSHOTS") is not { Length: > 0 } folder) return;
        Directory.CreateDirectory(folder);
        frame.Save(Path.Combine(folder, name + ".png"), Avalonia.Media.Imaging.PngBitmapEncoderOptions.Default);
    }
}
