using CommunityToolkit.Mvvm.ComponentModel;
using EasyServer.Core;

namespace EasyServer.App;

/// <summary>작은 확인·입력 창 하나의 내용.</summary>
public sealed partial class DialogViewModel : ObservableObject
{
    public required string Title { get; init; }
    public required string AcceptText { get; init; }
    public string? Message { get; init; }
    /// <summary>위험한 일이면 Enter를 눌러도 취소된다.</summary>
    public bool IsDangerous { get; init; }
    public bool IsSafe => !IsDangerous;
    /// <summary>TextField 또는 NumberField.</summary>
    public IReadOnlyList<object> Fields { get; init; } = [];
    /// <summary>확인을 누르면 실행한다. 예외가 나면 창을 닫지 않고 이유를 보여 준다.</summary>
    public Action Accept { get; init; } = () => { };

    [ObservableProperty] public partial FriendlyException? Error { get; set; }

    public bool TryAccept()
    {
        Error = null;
        try { Accept(); return true; }
        catch (Exception e) { Error = FriendlyException.From(e); return false; }
    }
}

public sealed partial class TextField : ObservableObject
{
    public required string Label { get; init; }
    public string? Hint { get; init; }
    public int MaxLength { get; init; }
    [ObservableProperty] public partial string Value { get; set; } = "";
}

public sealed partial class NumberField : ObservableObject
{
    public required string Label { get; init; }
    public string? Hint { get; init; }
    public decimal Minimum { get; init; }
    public decimal Maximum { get; init; }
    [ObservableProperty] public partial decimal? Value { get; set; }
}
