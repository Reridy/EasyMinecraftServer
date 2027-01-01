using System.Collections.Concurrent;
using System.Collections.ObjectModel;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using EasyServer.Core;

namespace EasyServer.App;

public sealed partial class ServerViewModel : ObservableObject
{
    private const int MaxConsoleLines = 1000;
    private static readonly TimeSpan StopTimeout = TimeSpan.FromSeconds(60);

    private readonly Services _services;
    private readonly ServerInfo _info;
    private readonly ServerProcess _process;
    private readonly ConcurrentQueue<string> _incoming = new();
    private int _flushQueued;
    private CancellationTokenSource? _invite;

    public ServerViewModel(Services services, ServerInfo info)
    {
        (_services, _info) = (services, info);
        _process = new ServerProcess(info, services.Java.ExecutablePath(info.JavaRelease));
        _process.Output += OnOutput;
        _process.Problem += p => Dispatcher.UIThread.Post(() => Error = p);
        _process.StateChanged += s => Dispatcher.UIThread.Post(() => OnState(s));
        _services.Agent.StateChanged += s => Dispatcher.UIThread.Post(() =>
        {
            if (s != "stopped" || PublicAddress is null) return;
            PublicAddress = null;
            Error = new("playit 연결이 끊겼습니다.", "친구 초대를 다시 누르세요. 주소는 그대로일 수 있습니다.");
        });
        RefreshWhitelist();
    }

    public string Name => _info.Name;
    public string Summary => $"Paper {_info.Version} · 메모리 {_info.MemoryMb / 1024.0:0.#}GB";
    public ObservableCollection<string> Console { get; } = [];
    public ObservableCollection<string> Players { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(StateText), nameof(IsRunning), nameof(CanStart), nameof(CanStop), nameof(CanInvite), nameof(LocalAddress))]
    public partial ServerState State { get; set; }

    [ObservableProperty] public partial FriendlyException? Error { get; set; }
    [ObservableProperty] public partial string Command { get; set; } = "";
    [ObservableProperty] public partial string NewPlayer { get; set; } = "";
    [ObservableProperty] public partial bool CanForceStop { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CanInvite))] public partial string? PublicAddress { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CanInvite))] public partial string? InviteStep { get; set; }

    public string StateText => State switch
    {
        ServerState.Starting => "켜는 중", ServerState.Running => "실행 중", ServerState.Stopping => "저장하고 끄는 중", _ => "꺼짐",
    };
    public bool IsRunning => State == ServerState.Running;
    public bool CanStart => State == ServerState.Stopped;
    public bool CanStop => State is ServerState.Starting or ServerState.Running;
    public bool CanInvite => IsRunning && PublicAddress is null && InviteStep is null;
    public string LocalAddress => _process.Port == 25565 ? "localhost" : $"localhost:{_process.Port}";

    [RelayCommand]
    private async Task StartAsync()
    {
        Error = null;
        Console.Clear();
        try { await Task.Run(_process.Start); }
        catch (Exception e) { Error = FriendlyException.From(e); }
    }

    [RelayCommand]
    private async Task StopAsync() => await StopForExitAsync();

    public async Task<bool> StopForExitAsync()
    {
        _invite?.Cancel();
        if (await _process.StopAsync(StopTimeout)) return true;
        CanForceStop = true;
        Error = new("서버가 60초 안에 꺼지지 않았습니다.", "월드를 저장하는 중일 수 있으니 조금 더 기다리세요. 강제 종료하면 최근 변경을 잃을 수 있습니다.");
        return false;
    }

    [RelayCommand] private void ForceStop() => _process.Kill();
    [RelayCommand] private void OpenFolder() => _services.OpenFolder(_info.Folder);
    [RelayCommand] private Task CopyLocalAsync() => _services.Copy(LocalAddress);
    [RelayCommand] private Task CopyPublicAsync() => _services.Copy(PublicAddress ?? "");

    [RelayCommand]
    private void SendCommand()
    {
        _process.Send(Command);
        Command = "";
    }

    [RelayCommand]
    private void AddPlayer()
    {
        var name = NewPlayer.Trim();
        if (!Whitelist.IsValidNickname(name))
        {
            Error = new("마인크래프트 닉네임이 올바르지 않습니다.", "영문, 숫자, 밑줄로 된 3~16자 닉네임을 입력하세요.");
            return;
        }
        Error = null;
        NewPlayer = "";
        if (IsRunning) _process.Send($"whitelist add {name}");
        else if (!_info.PendingWhitelist.Contains(name))
        {
            _info.PendingWhitelist.Add(name);
            _services.Store.Save(_info);
            RefreshWhitelist();
        }
    }

    [RelayCommand]
    private void RemovePlayer(string entry)
    {
        var name = entry.Split(' ')[0];
        if (_info.PendingWhitelist.Remove(name))
        {
            _services.Store.Save(_info);
            RefreshWhitelist();
        }
        else if (IsRunning) _process.Send($"whitelist remove {name}");
        else Error = new("서버가 꺼져 있어 목록에서 뺄 수 없습니다.", "서버를 켠 뒤 다시 눌러 주세요.");
    }

    [RelayCommand]
    private async Task InviteAsync()
    {
        Error = null;
        using var invite = _invite = new CancellationTokenSource();
        InviteStep = "준비하는 중";
        try
        {
            var step = new Progress<string>(s => { if (InviteStep is not null) InviteStep = s; });
            var open = (string url) => Dispatcher.UIThread.Post(() => _services.OpenUrl(url));
            PublicAddress = await Task.Run(() => _services.Inviter.InviteAsync(_process.Port, open, step, invite.Token));
        }
        catch (OperationCanceledException) when (invite.IsCancellationRequested) { }
        catch (Exception e) { Error = FriendlyException.From(e); }
        finally
        {
            InviteStep = null;
            _invite = null;
        }
    }

    [RelayCommand] private void CancelInvite() => _invite?.Cancel();

    private void OnState(ServerState state)
    {
        State = state;
        if (state == ServerState.Running)
            foreach (var name in _info.PendingWhitelist) _process.Send($"whitelist add {name}");
        if (state != ServerState.Stopped) return;
        CanForceStop = false;
        PublicAddress = null;
        _invite?.Cancel();
    }

    internal void OnOutput(string line)
    {
        _incoming.Enqueue(line);
        // 줄마다 화면을 갱신하면 로그가 쏟아질 때 멈추므로 모아서 한 번에 넣는다.
        // 타이머는 만든 스레드에 묶이므로, 이 백그라운드 스레드가 아니라 화면 스레드에서 만들어야 울린다.
        if (Interlocked.Exchange(ref _flushQueued, 1) == 0)
            Dispatcher.UIThread.Post(() => DispatcherTimer.RunOnce(Flush, TimeSpan.FromMilliseconds(100)));
    }

    private void Flush()
    {
        Interlocked.Exchange(ref _flushQueued, 0);
        var whitelistChanged = false;
        while (_incoming.TryDequeue(out var line))
        {
            Console.Add(line);
            whitelistChanged |= line.Contains("whitelist", StringComparison.OrdinalIgnoreCase);
        }
        while (Console.Count > MaxConsoleLines) Console.RemoveAt(0);
        if (whitelistChanged) RefreshWhitelist();
    }

    private void RefreshWhitelist()
    {
        var saved = Whitelist.Read(_info.Folder);
        if (_info.PendingWhitelist.RemoveAll(p => saved.Contains(p, StringComparer.OrdinalIgnoreCase)) > 0)
            _services.Store.Save(_info);
        Players.Clear();
        foreach (var name in saved) Players.Add(name);
        foreach (var name in _info.PendingWhitelist) Players.Add($"{name} (서버가 켜지면 추가)");
    }
}
