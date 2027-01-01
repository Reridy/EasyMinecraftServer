using Avalonia.Controls;
using Avalonia.Interactivity;
using Avalonia.VisualTree;

namespace EasyServer.App;

public sealed partial class DialogWindow : Window
{
    public DialogWindow()
    {
        InitializeComponent();
        Opened += (_, _) =>
        {
            if (this.GetVisualDescendants().OfType<TextBox>().FirstOrDefault() is { } box)
            {
                box.Focus();
                box.SelectAll();
            }
            else CancelButton.Focus();
        };
    }

    private void OnAccept(object? sender, RoutedEventArgs e)
    {
        if (DataContext is DialogViewModel dialog && dialog.TryAccept()) Close(true);
    }

    private void OnCancel(object? sender, RoutedEventArgs e) => Close(false);
}
