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
    private ServerInfo _info;
    private readonly ServerProcess _process;
    private readonly ConcurrentQueue<string> _incoming = new();
    private int _flushQueued;
    private CancellationTokenSource? _invite;
    private readonly CancellationTokenSource _closing = new();
    private Task _work = Task.CompletedTask;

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

    public event Action<ServerInfo>? Duplicated;
    public event Action? Deleted;

    public string Name => _info.Name;
    public string Summary => $"Paper {_info.Version} · 메모리 {_info.MemoryMb / 1024.0:0.#}GB";
    public ObservableCollection<string> Console { get; } = [];
    public ObservableCollection<string> Players { get; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(StateText), nameof(IsRunning), nameof(IsStopped), nameof(CanStart), nameof(CanStop), nameof(CanInvite), nameof(LocalAddress))]
    [NotifyCanExecuteChangedFor(nameof(StartCommand), nameof(StopCommand), nameof(CopyLocalCommand), nameof(EditSettingsCommand), nameof(DuplicateCommand), nameof(DeleteCommand))]
    public partial ServerState State { get; set; }

    /// <summary>복제나 삭제처럼 서버 폴더를 쓰는 중이면 그 설명. 이 동안에는 서버를 켤 수 없다.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(StateText), nameof(CanStart))]
    [NotifyCanExecuteChangedFor(nameof(StartCommand), nameof(RenameCommand), nameof(EditSettingsCommand), nameof(DuplicateCommand), nameof(DeleteCommand))]
    public partial string? Work { get; set; }

    [ObservableProperty] public partial FriendlyException? Error { get; set; }
    [ObservableProperty] public partial string Command { get; set; } = "";
    [ObservableProperty] public partial string NewPlayer { get; set; } = "";
    [ObservableProperty] public partial bool CanForceStop { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CanInvite)), NotifyCanExecuteChangedFor(nameof(CopyPublicCommand))]
    public partial string? PublicAddress { get; set; }
    [ObservableProperty, NotifyPropertyChangedFor(nameof(CanInvite))] public partial string? InviteStep { get; set; }

    public string StateText => Work ?? State switch
    {
        ServerState.Starting => "켜는 중", ServerState.Running => "실행 중", ServerState.Stopping => "저장하고 끄는 중", _ => "꺼짐",
    };
    public bool IsRunning => State == ServerState.Running;
    public bool IsStopped => State == ServerState.Stopped;
    public bool CanStart => IsStopped && Work is null;
    private bool CanRename => Work is null;
    private bool HasPublicAddress => PublicAddress is not null;
    public bool CanStop => State is ServerState.Starting or ServerState.Running;
    public bool CanInvite => IsRunning && PublicAddress is null && InviteStep is null;
    public string LocalAddress => _process.Port == 25565 ? "localhost" : $"localhost:{_process.Port}";

    [RelayCommand(CanExecute = nameof(CanStart))]
    private async Task StartAsync()
    {
        Error = null;
        Console.Clear();
        State = ServerState.Starting; // 켜지기 전 틈에 삭제나 복제를 누르지 못하게 먼저 바꾼다.
        try { await Task.Run(_process.Start); }
        catch (Exception e)
        {
            State = ServerState.Stopped;
            Error = FriendlyException.From(e);
        }
    }

    [RelayCommand(CanExecute = nameof(CanStop))]
    private async Task StopAsync() => await StopForExitAsync();

    public async Task<bool> StopForExitAsync()
    {
        _invite?.Cancel();
        if (await _process.StopAsync(StopTimeout)) return true;
        CanForceStop = true;
        Error = new("서버가 60초 안에 꺼지지 않았습니다.", "월드를 저장하는 중일 수 있으니 조금 더 기다리세요. 강제 종료하면 최근 변경을 잃을 수 있습니다.");
        return false;
    }

    /// <summary>앱을 닫기 전에 복제는 취소하고 삭제는 끝나기를 기다린다.</summary>
    public async Task FinishWorkAsync()
    {
        _closing.Cancel();
        await _work;
    }

    [RelayCommand] private void ForceStop() => _process.Kill();
    [RelayCommand] private void OpenFolder() => _services.OpenFolder(_info.Folder);
    [RelayCommand(CanExecute = nameof(IsRunning))] private Task CopyLocalAsync() => _services.Copy(LocalAddress);
    [RelayCommand(CanExecute = nameof(HasPublicAddress))] private Task CopyPublicAsync() => _services.Copy(PublicAddress ?? "");

    [RelayCommand(CanExecute = nameof(CanRename))]
    private Task RenameAsync()
    {
        var name = new TextField { Label = "서버 이름", Value = Name, MaxLength = ServerStore.MaxNameLength };
        return _services.ShowDialog(new()
        {
            Title = "이름 변경", AcceptText = "바꾸기", Fields = [name],
            Accept = () => Update(_services.Store.Rename(_info, name.Value)),
        });
    }

    [RelayCommand(CanExecute = nameof(CanStart))]
    private async Task EditSettingsAsync()
    {
        Error = null;
        try
        {
            var now = ServerStore.ReadSettings(_info);
            var memory = new NumberField
            {
                Label = "서버 메모리 (GB)", Value = now.MemoryMb / 1024m, Minimum = 1, Maximum = Math.Max(64, now.MemoryMb / 1024m),
                Hint = "게임을 같은 PC에서 켠다면 PC 메모리의 절반 이하를 권장합니다.",
            };
            var players = new NumberField { Label = "최대 인원", Value = now.MaxPlayers, Minimum = 1, Maximum = Math.Max(200, now.MaxPlayers) };
            var port = new NumberField
            {
                Label = "포트", Value = now.Port, Minimum = 1, Maximum = 65535,
                Hint = "서버 여러 개를 동시에 켤 때만 서로 다르게 바꾸세요. 바꾸면 친구 초대를 다시 해야 하고 주소가 달라질 수 있습니다.",
            };
            await _services.ShowDialog(new()
            {
                Title = $"{Name} 설정", AcceptText = "저장", Fields = [memory, players, port],
                Accept = () => Update(_services.Store.ApplySettings(_info,
                    new((int)((memory.Value ?? 0) * 1024), (int)(players.Value ?? 0), (int)(port.Value ?? 0)))),
            });
        }
        catch (Exception e) { Error = FriendlyException.From(e); }
    }

    [RelayCommand(CanExecute = nameof(CanStart))]
    private Task DuplicateAsync() => WorkAsync("복제하는 중", async () =>
    {
        var progress = new Progress<double>(f => { if (Work is not null) Work = $"복제하는 중 {f:P0}"; });
        Duplicated?.Invoke(await Task.Run(() => _services.Store.Duplicate(_info, progress, _closing.Token)));
    });

    [RelayCommand(CanExecute = nameof(CanStart))]
    private async Task DeleteAsync()
    {
        var confirmed = await _services.ShowDialog(new()
        {
            Title = "서버 삭제", AcceptText = "휴지통으로 보내기", IsDangerous = true,
            Message = $"'{Name}' 서버를 삭제할까요?\n월드도 함께 삭제됩니다. 휴지통을 비우기 전까지는 복원할 수 있습니다.",
        });
        if (!confirmed) return;
        await WorkAsync("삭제하는 중", async () =>
        {
            await _services.Recycle(_info.Folder);
            Deleted?.Invoke();
        });
    }

    private Task WorkAsync(string text, Func<Task> work)
    {
        return _work = Run();

        async Task Run()
        {
            Error = null;
            Work = text;
            try { await work(); }
            catch (OperationCanceledException) when (_closing.IsCancellationRequested) { }
            catch (Exception e) { Error = FriendlyException.From(e); }
            finally { Work = null; }
        }
    }

    private void Update(ServerInfo info)
    {
        _info = info;
        _process.Update(info);
        OnPropertyChanged(nameof(Name));
        OnPropertyChanged(nameof(Summary));
    }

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

    private void OnOutput(string line)
    {
        _incoming.Enqueue(line);
        // 줄마다 화면을 갱신하면 로그가 쏟아질 때 멈추므로 모아서 한 번에 넣는다.
        if (Interlocked.Exchange(ref _flushQueued, 1) == 0)
            DispatcherTimer.RunOnce(Flush, TimeSpan.FromMilliseconds(100));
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
