using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Interactivity;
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
            var server = vm.Add(info);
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

    [Fact]
    public async Task Server_menu_targets_the_clicked_server()
    {
        using var temp = new TempFolder();
        using var session = HeadlessUnitTestSession.StartNew(typeof(HeadlessApp));
        await session.Dispatch(async () =>
        {
            var services = new Services(temp.Paths);
            StoreTests.AddServer(temp, services.Store, "a", "건축 서버");
            StoreTests.AddServer(temp, services.Store, "b", "촬영용 서버");
            var vm = new MainViewModel(services);
            var window = new MainWindow { DataContext = vm };
            window.Show();
            await Task.Delay(300);

            var list = window.GetVisualDescendants().OfType<ListBox>().First(l => l.ItemsSource == vm.Servers);
            var (first, second) = (vm.Servers[0], vm.Servers[1]);
            Assert.Equal(first, vm.Selected);

            // 오른쪽 끝의 빈 곳을 눌러도 그 줄의 메뉴가 열려야 한다.
            var row = list.ContainerFromItem(second)!;
            var point = row.TranslatePoint(new(row.Bounds.Width - 4, 4), window)!.Value;
            window.MouseDown(point, MouseButton.Right);
            window.MouseUp(point, MouseButton.Right);
            await Task.Delay(300);
            var flyout = Assert.IsType<MenuFlyout>(row.ContextFlyout);
            Assert.True(flyout.IsOpen);
            var items = flyout.Items.OfType<MenuItem>().ToDictionary(i => (string)i.Header!);
            Assert.Equal(second.DeleteCommand, items["삭제"].Command);
            Assert.True(items["시작"].IsEffectivelyEnabled);
            Assert.False(items["종료"].IsVisible);
            Assert.False(items["내 PC 주소 복사"].IsEffectivelyEnabled);
            Assert.True(items["삭제"].IsEffectivelyEnabled);
            Capture(window, "menu");
            flyout.Hide();

            second.State = ServerState.Running;
            Assert.False(second.DeleteCommand.CanExecute(null));
            Assert.False(second.DuplicateCommand.CanExecute(null));
            Assert.False(second.EditSettingsCommand.CanExecute(null));
            Assert.True(second.RenameCommand.CanExecute(null));
            Assert.True(second.CopyLocalCommand.CanExecute(null));
            second.State = ServerState.Stopped;

            // 삭제 창에서 Enter는 취소다.
            var recycled = new List<string>();
            services.Recycle = folder => { recycled.Add(folder); return Task.CompletedTask; };
            vm.Selected = second;
            list.ContainerFromItem(second)!.Focus();
            window.KeyPressQwerty(PhysicalKey.Delete, RawInputModifiers.None);
            var dialog = await OpenDialogAsync(window);
            Capture(dialog, "delete");
            dialog.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
            await second.DeleteCommand.ExecutionTask!;
            Assert.Empty(recycled);

            // 빈 이름은 창을 닫지 않고, 고치면 바뀐다.
            window.KeyPressQwerty(PhysicalKey.F2, RawInputModifiers.None);
            dialog = await OpenDialogAsync(window);
            var name = (TextField)((DialogViewModel)dialog.DataContext!).Fields[0];
            name.Value = " ";
            Click(dialog, "AcceptButton");
            Assert.True(dialog.IsVisible);
            await Task.Delay(100);
            Capture(dialog, "rename");
            name.Value = "새 이름";
            Click(dialog, "AcceptButton");
            await second.RenameCommand.ExecutionTask!;
            Assert.Equal("새 이름", second.Name);
            Assert.Contains(services.Store.List(), s => s.Name == "새 이름");

            _ = second.EditSettingsCommand.ExecuteAsync(null);
            dialog = await OpenDialogAsync(window);
            Capture(dialog, "settings");
            Click(dialog, "CancelButton");

            await second.DuplicateCommand.ExecuteAsync(null);
            Assert.Null(second.Error);
            Assert.Equal("새 이름 (복사본)", vm.Servers[2].Name);

            _ = second.DeleteCommand.ExecuteAsync(null);
            Click(await OpenDialogAsync(window), "AcceptButton");
            await second.DeleteCommand.ExecutionTask!;
            Assert.EndsWith("b", Assert.Single(recycled));
            Assert.DoesNotContain(second, vm.Servers);
            Assert.Equal(vm.Selected, vm.Page);

            // 휴지통으로 못 보내면 목록에 남고 이유가 보인다.
            services.Recycle = _ => throw new FriendlyException("실패", "해결");
            _ = first.DeleteCommand.ExecuteAsync(null);
            Click(await OpenDialogAsync(window), "AcceptButton");
            await first.DeleteCommand.ExecutionTask!;
            Assert.Contains(first, vm.Servers);
            Assert.Equal("실패", first.Error!.Cause);
            return true;
        }, CancellationToken.None);
    }

    private static async Task<Window> OpenDialogAsync(Window owner)
    {
        for (var i = 0; i < 50 && owner.OwnedWindows.Count == 0; i++) await Task.Delay(50);
        await Task.Delay(100);
        return Assert.Single(owner.OwnedWindows);
    }

    private static void Click(Window dialog, string button) =>
        dialog.GetVisualDescendants().OfType<Button>().Single(b => b.Name == button).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));

    private static void Capture(Avalonia.Controls.Window window, string name)
    {
        var frame = window.CaptureRenderedFrame();
        Assert.NotNull(frame);
        if (Environment.GetEnvironmentVariable("EASYSERVER_SCREENSHOTS") is not { Length: > 0 } folder) return;
        Directory.CreateDirectory(folder);
        frame.Save(Path.Combine(folder, name + ".png"), Avalonia.Media.Imaging.PngBitmapEncoderOptions.Default);
    }
}
