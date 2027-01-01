using System.Diagnostics;
using EasyServer.App;
using Microsoft.Win32;

namespace EasyServer.Tests;

public sealed class StoreTests
{
    private static ServerStore NewStore(TempFolder temp) => new Services(temp.Paths).Store;

    public static ServerInfo AddServer(TempFolder temp, ServerStore store, string folder, string name)
    {
        var path = Directory.CreateDirectory(Path.Combine(temp.Paths.Servers, folder)).FullName;
        File.WriteAllText(Path.Combine(path, "server.properties"),
            ServerProperties.Set("", new Dictionary<string, string> { ["motd"] = name, ["max-players"] = "10", ["custom"] = "mine" }));
        Directory.CreateDirectory(Path.Combine(path, "world", "region"));
        File.WriteAllText(Path.Combine(path, "world", "region", "r.0.0.mca"), "original");
        var info = new ServerInfo
        {
            Name = name, Version = "26.4.1", Build = 94, JavaRelease = 25, MemoryMb = 1536, PendingWhitelist = ["Steve"], Folder = path,
        };
        store.Save(info);
        return info;
    }

    private static string? Property(ServerInfo info, string key) =>
        ServerProperties.Get(File.ReadAllText(Path.Combine(info.Folder, "server.properties")), key) is { } v ? ServerProperties.Unescape(v) : null;

    [Fact]
    public void Rename_keeps_a_custom_motd()
    {
        using var temp = new TempFolder();
        var store = NewStore(temp);
        var info = store.Rename(AddServer(temp, store, "a", "내 서버: 1"), " 새 이름 ");
        Assert.Equal("새 이름", Assert.Single(store.List()).Name);
        Assert.Equal("새 이름", Property(info, "motd"));

        File.WriteAllText(Path.Combine(info.Folder, "server.properties"), "motd=직접 쓴 소개\n");
        info = store.Rename(info, "또 다른 이름");
        Assert.Equal("직접 쓴 소개", Property(info, "motd"));
        Assert.Throws<FriendlyException>(() => store.Rename(info, "  "));
    }

    [Theory]
    [InlineData(@"\uB0B4 \uC11C\uBC84\: 1", "내 서버: 1")] // Java가 다시 저장한 모양
    [InlineData(@"a\\b\", @"a\b\")]
    public void Property_escapes_are_read_back(string raw, string expected) => Assert.Equal(expected, ServerProperties.Unescape(raw));

    [Fact]
    public void Settings_change_only_their_own_keys()
    {
        using var temp = new TempFolder();
        var store = NewStore(temp);
        var info = AddServer(temp, store, "a", "A");
        Assert.Equal(new(1536, 10, 25565), ServerStore.ReadSettings(info));
        info = store.ApplySettings(info, new(3072, 30, 25570));
        Assert.Equal(new(3072, 30, 25570), ServerStore.ReadSettings(Assert.Single(store.List())));
        Assert.Equal("mine", Property(info, "custom"));
        Assert.Throws<FriendlyException>(() => store.ApplySettings(info, new(3072, 30, 70000)));
    }

    [Fact]
    public void Duplicate_is_independent_of_the_original()
    {
        using var temp = new TempFolder();
        var store = NewStore(temp);
        var info = AddServer(temp, store, "a", "A");
        var copy = store.Duplicate(info);
        Assert.Equal("A (복사본)", copy.Name);
        Assert.Equal("A (복사본)", Property(copy, "motd"));
        Assert.Equal("A (복사본 2)", store.Duplicate(info).Name);
        File.WriteAllText(Path.Combine(copy.Folder, "world", "region", "r.0.0.mca"), "changed");
        Assert.Equal("original", File.ReadAllText(Path.Combine(info.Folder, "world", "region", "r.0.0.mca")));
        Assert.Equal("A", Property(info, "motd"));
    }

    [Fact]
    public void Cancelled_duplicate_leaves_nothing_behind()
    {
        using var temp = new TempFolder();
        var store = NewStore(temp);
        var info = AddServer(temp, store, "a", "A");
        Assert.Throws<OperationCanceledException>(() => store.Duplicate(info, ct: new CancellationToken(true)));
        Assert.Equal(info.Folder, Assert.Single(Directory.GetDirectories(temp.Paths.Servers)));
    }

    [Fact]
    public async Task Recycled_folder_is_in_the_windows_recycle_bin()
    {
        if (!OperatingSystem.IsWindows()) return;
        using var temp = new TempFolder();
        var info = AddServer(temp, NewStore(temp), "recycle-" + Guid.NewGuid().ToString("N"), "A");
        await RecycleBin.SendAsync(info.Folder).WaitAsync(TimeSpan.FromSeconds(30));
        Assert.False(Directory.Exists(info.Folder));
        // $I 파일에는 원래 경로가, 짝이 되는 $R 폴더에는 내용이 있다.
        var bin = Path.Combine(Path.GetPathRoot(info.Folder)!, "$Recycle.Bin",
            System.Security.Principal.WindowsIdentity.GetCurrent().User!.Value);
        var record = Directory.GetFiles(bin, "$I*").Single(f => File.ReadAllText(f, System.Text.Encoding.Unicode).Contains(Path.GetFileName(info.Folder)));
        var content = Path.Combine(bin, "$R" + Path.GetFileName(record)[2..]);
        Assert.Equal("original", File.ReadAllText(Path.Combine(content, "world", "region", "r.0.0.mca")));
    }

    [Fact]
    public async Task Folder_in_use_is_not_deleted()
    {
        if (!OperatingSystem.IsWindows()) return;
        using var temp = new TempFolder();
        var info = AddServer(temp, NewStore(temp), "a", "A");
        using (File.Open(Path.Combine(info.Folder, "server.properties"), FileMode.Open, FileAccess.Read, FileShare.Read))
            await Assert.ThrowsAsync<FriendlyException>(() => RecycleBin.SendAsync(info.Folder).WaitAsync(TimeSpan.FromSeconds(30)));
        Assert.Equal("original", File.ReadAllText(Path.Combine(info.Folder, "world", "region", "r.0.0.mca")));
    }

    /// <summary>휴지통 설정을 바꾸는 시험이라 CI의 일회용 PC에서만 돈다.</summary>
    [Theory]
    [InlineData("NukeOnDelete", 1)]
    [InlineData("MaxCapacity", 1)]
    public async Task Folder_is_kept_when_the_recycle_bin_cannot_take_it(string setting, int value)
    {
        if (!OperatingSystem.IsWindows() || Environment.GetEnvironmentVariable("GITHUB_ACTIONS") != "true") return;
        using var temp = new TempFolder();
        var info = AddServer(temp, NewStore(temp), "a", "A");
        File.WriteAllBytes(Path.Combine(info.Folder, "big.bin"), new byte[5_000_000]);
        using var mountvol = Process.Start(new ProcessStartInfo("mountvol", [Path.GetPathRoot(info.Folder)!, "/L"]) { RedirectStandardOutput = true })!;
        var volume = (await mountvol.StandardOutput.ReadToEndAsync()).Trim();
        volume = volume[volume.IndexOf('{')..(volume.IndexOf('}') + 1)];
        using var key = Registry.CurrentUser.CreateSubKey($@"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{volume}");
        var before = key.GetValue(setting);
        key.SetValue(setting, value, RegistryValueKind.DWord);
        try
        {
            await Assert.ThrowsAsync<FriendlyException>(() => RecycleBin.SendAsync(info.Folder).WaitAsync(TimeSpan.FromSeconds(30)));
            Assert.Equal("original", File.ReadAllText(Path.Combine(info.Folder, "world", "region", "r.0.0.mca")));
        }
        finally
        {
            if (before is null) key.DeleteValue(setting);
            else key.SetValue(setting, before, RegistryValueKind.DWord);
        }
    }
}
