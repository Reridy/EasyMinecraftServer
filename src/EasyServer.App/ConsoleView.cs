using System.Collections.Specialized;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Templates;
using Avalonia.Media;
using Avalonia.Threading;

namespace EasyServer.App;

/// <summary>새 줄이 오면 맨 아래로 따라가는 콘솔 목록.</summary>
public sealed class ConsoleView : ListBox
{
    private INotifyCollectionChanged? _source;
    private bool _scrollQueued, _following = true;

    public ConsoleView()
    {
        CornerRadius = new CornerRadius(8);
        Background = new SolidColorBrush(Color.Parse("#14171C"));
        ItemTemplate = new FuncDataTemplate<string>((line, _) => new TextBlock
        {
            Text = line, TextWrapping = TextWrapping.Wrap, FontSize = 12,
            FontFamily = new FontFamily("Cascadia Mono, Consolas, DejaVu Sans Mono, monospace"), Foreground = Brushes.Gainsboro,
        });
        ItemContainerTheme = null;
        ContainerPrepared += (_, e) =>
        {
            if (e.Container is ListBoxItem item) (item.Padding, item.MinHeight) = (new Thickness(8, 1), 0);
        };
        AddHandler(ScrollViewer.ScrollChangedEvent, OnScrolled);
    }

    protected override Type StyleKeyOverride => typeof(ListBox);

    protected override void OnPropertyChanged(AvaloniaPropertyChangedEventArgs change)
    {
        base.OnPropertyChanged(change);
        if (change.Property != ItemsSourceProperty) return;
        if (_source is not null) _source.CollectionChanged -= OnItems;
        _source = change.NewValue as INotifyCollectionChanged;
        if (_source is not null) _source.CollectionChanged += OnItems;
    }

    private void OnScrolled(object? sender, ScrollChangedEventArgs e)
    {
        if (Scroll is not { } s) return;
        // 줄이 늘거나 오류 안내로 칸이 줄어 바닥에서 멀어진 것은, 사용자가 위로 올린 것이 아니다.
        if (s.Offset.Y + s.Viewport.Height >= s.Extent.Height - 1) _following = true;
        else if (e.OffsetDelta.Y < 0 && !_scrollQueued) _following = false;
    }

    private void OnItems(object? sender, NotifyCollectionChangedEventArgs e)
    {
        if (e.Action == NotifyCollectionChangedAction.Reset) _following = true;
        if (_scrollQueued || !_following) return;
        _scrollQueued = true;
        Dispatcher.UIThread.Post(() =>
        {
            _scrollQueued = false;
            if (_following && ItemCount > 0) ScrollIntoView(ItemCount - 1);
        }, DispatcherPriority.Background);
    }
}
