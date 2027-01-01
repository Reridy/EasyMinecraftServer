using EasyServer.Core;

namespace EasyServer.App;

/// <summary>앱 전체가 함께 쓰는 객체 묶음.</summary>
public sealed class Services
{
    public Services(AppPaths paths)
    {
        var http = Downloader.CreateHttpClient();
        var downloader = new Downloader(http);
        Paper = new PaperClient(http);
        Java = new JavaInstaller(http, downloader, paths);
        Store = new ServerStore(paths, Paper, Java, downloader);
        Agent = new PlayitAgent(paths, downloader);
        Inviter = new PlayitInviter(new PlayitApi(http), Agent);
    }

    public PaperClient Paper { get; }
    public JavaInstaller Java { get; }
    public ServerStore Store { get; }
    public PlayitAgent Agent { get; }
    public PlayitInviter Inviter { get; }

    /// <summary>창이 채워 넣는 화면 기능.</summary>
    public Action<string> OpenUrl { get; set; } = _ => { };
    public Action<string> OpenFolder { get; set; } = _ => { };
    /// <summary>창을 띄우고 확인을 눌렀으면 true.</summary>
    public Func<DialogViewModel, Task<bool>> ShowDialog { get; set; } = _ => Task.FromResult(false);
    public Func<string, Task> Recycle { get; set; } = folder => RecycleBin.SendAsync(folder);
    public Func<string, Task> Copy { get; set; } = _ => Task.CompletedTask;
}
