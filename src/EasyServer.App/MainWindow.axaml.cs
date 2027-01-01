using System.Diagnostics;
using Avalonia.Controls;
using Avalonia.Input.Platform;

namespace EasyServer.App;

public sealed partial class MainWindow : Window
{
    private bool _closing, _canClose;

    public MainWindow()
    {
        InitializeComponent();
        DataContextChanged += (_, _) =>
        {
            if (DataContext is not MainViewModel vm) return;
            vm.Services.OpenUrl = url => _ = Launcher.LaunchUriAsync(new Uri(url));
            vm.Services.OpenFolder = path => Process.Start(new ProcessStartInfo(path) { UseShellExecute = true });
            vm.Services.Copy = text => Clipboard?.SetTextAsync(text) ?? Task.CompletedTask;
        };
    }

    protected override void OnClosing(WindowClosingEventArgs e)
    {
        base.OnClosing(e);
        if (_canClose || DataContext is not MainViewModel vm) return;
        // 서버를 저장하고 끈 다음에 창을 닫는다.
        e.Cancel = true;
        if (!_closing) _ = CloseAfterSavingAsync(vm);
    }

    private async Task CloseAfterSavingAsync(MainViewModel vm)
    {
        _closing = true;
        if (vm.IsAnyServerOn) Title = "EasyMinecraftServer: 서버를 저장하고 끄는 중";
        if (await vm.ShutdownAsync())
        {
            _canClose = true;
            Close();
            return;
        }
        _closing = false;
        Title = "EasyMinecraftServer";
    }
}
