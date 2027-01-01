using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using EasyServer.Core;

namespace EasyServer.App;

public sealed partial class CreateViewModel : ObservableObject
{
    private readonly Services _services;
    private readonly Action<ServerInfo> _created;
    private readonly long? _totalMemoryMb = SystemMemory.Read()?.Total;

    public CreateViewModel(Services services, Action<ServerInfo> created)
    {
        (_services, _created) = (services, created);
        MemoryGb = SystemMemory.RecommendedMb(_totalMemoryMb ?? 0) / 1024;
        LoadVersionsCommand.Execute(null);
    }

    [ObservableProperty] public partial string Name { get; set; } = "내 서버";
    [ObservableProperty] public partial string Nickname { get; set; } = "";
    [ObservableProperty] public partial IReadOnlyList<PaperVersion> Versions { get; set; } = [];
    [ObservableProperty] public partial PaperVersion? Version { get; set; }
    [ObservableProperty] public partial string? VersionNote { get; set; }
    [ObservableProperty] public partial decimal? MemoryGb { get; set; }
    [ObservableProperty] public partial decimal? MaxPlayers { get; set; } = 10;
    [ObservableProperty] public partial bool EulaAccepted { get; set; }
    [ObservableProperty] public partial FriendlyException? Error { get; set; }
    [ObservableProperty] public partial string? Step { get; set; }
    [ObservableProperty] public partial double Percent { get; set; }
    [ObservableProperty] public partial bool IsIndeterminate { get; set; }
    [ObservableProperty] public partial bool IsIdle { get; set; } = true;

    public string MemoryHint => _totalMemoryMb is { } total
        ? $"이 PC의 메모리는 {total / 1024.0:0}GB입니다. 게임을 같은 PC에서 켠다면 절반 이하를 권장합니다."
        : "게임을 같은 PC에서 켠다면 PC 메모리의 절반 이하를 권장합니다.";

    partial void OnVersionChanged(PaperVersion? value) => _ = UpdateNoteAsync(value);

    private async Task UpdateNoteAsync(PaperVersion? version)
    {
        VersionNote = null;
        if (version is null) return;
        try
        {
            var build = await _services.Paper.GetBestBuildAsync(version.Id);
            if (Version == version && !build.IsStable)
                VersionNote = $"{version.Id}은(는) 아직 안정 빌드가 없어 시험용({build.Channel}) 서버 파일을 씁니다.";
        }
        catch { /* 안내 문구일 뿐이므로 만들기 단계에서 다시 확인한다. */ }
    }

    [RelayCommand]
    private async Task LoadVersionsAsync()
    {
        try
        {
            Error = null;
            Versions = await _services.Paper.GetVersionsAsync();
            Version = Versions.FirstOrDefault();
        }
        catch (Exception e) { Error = FriendlyException.From(e); }
    }

    [RelayCommand]
    private void OpenEula() => _services.OpenUrl("https://www.minecraft.net/ko-kr/eula");

    [RelayCommand]
    private async Task CreateAsync()
    {
        Error = null;
        if (Version is null)
        {
            Error = new("마인크래프트 버전을 고르지 않았습니다.", "목록이 비어 있으면 인터넷을 확인하고 '목록 다시 받기'를 누르세요.");
            return;
        }
        IsIdle = false;
        try
        {
            var request = new CreateServerRequest(Name, Version, (int)(MemoryGb ?? 0) * 1024, (int)(MaxPlayers ?? 0),
                Nickname, EulaAccepted);
            var progress = new Progress<CreateProgress>(p =>
            {
                Step = p.Step;
                IsIndeterminate = p.Fraction is null;
                Percent = (p.Fraction ?? 0) * 100;
            });
            _created(await Task.Run(() => _services.Store.CreateAsync(request, progress)));
        }
        catch (Exception e) { Error = FriendlyException.From(e); }
        finally { IsIdle = true; }
    }
}
