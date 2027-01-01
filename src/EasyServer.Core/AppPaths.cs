namespace EasyServer.Core;

public sealed class AppPaths(string root)
{
    public string Root { get; } = root;
    public string Servers => Path.Combine(Root, "servers");
    public string Java => Path.Combine(Root, "java");
    public string Playit => Path.Combine(Root, "playit");

    public static AppPaths Default => new(Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "EasyMinecraftServer"));
}
