using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using EasyServer.Core;

namespace EasyServer.App;

public sealed partial class MainViewModel : ObservableObject
{
    public MainViewModel(Services services)
    {
        Services = services;
        foreach (var info in services.Store.List()) Servers.Add(new ServerViewModel(services, info));
        if (Servers.Count > 0) Selected = Servers[0];
        else ShowCreate();
    }

    public Services Services { get; }
    public ObservableCollection<ServerViewModel> Servers { get; } = [];

    [ObservableProperty] public partial ServerViewModel? Selected { get; set; }
    /// <summary>오른쪽에 보이는 화면: 서버 상세 또는 만들기.</summary>
    [ObservableProperty] public partial object? Page { get; set; }

    partial void OnSelectedChanged(ServerViewModel? value)
    {
        if (value is not null) Page = value;
    }

    [RelayCommand]
    private void ShowCreate()
    {
        if (Page is CreateViewModel) return;
        Selected = null;
        Page = _create ??= new CreateViewModel(Services, info =>
        {
            _create = null;
            var server = new ServerViewModel(Services, info);
            Servers.Add(server);
            Selected = server;
        });
    }

    private CreateViewModel? _create;

    public bool IsAnyServerOn => Servers.Any(s => s.State != ServerState.Stopped);

    /// <summary>앱을 닫기 전에 모든 서버를 저장하고 끈다.</summary>
    public async Task<bool> ShutdownAsync()
    {
        var stopped = await Task.WhenAll(Servers.Select(s => s.StopForExitAsync()));
        if (stopped.Contains(false)) return false;
        await Services.Agent.StopAsync();
        return true;
    }
}
