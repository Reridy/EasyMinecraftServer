using System.Text.Json;
using System.Text.RegularExpressions;

namespace EasyServer.Core;

public sealed record ServerInfo
{
    public required string Name { get; init; }
    public required string Version { get; init; }
    public required int Build { get; init; }
    public required int JavaRelease { get; init; }
    public required int MemoryMb { get; init; }
    /// <summary>서버가 켜지면 화이트리스트에 넣을 닉네임.</summary>
    public List<string> PendingWhitelist { get; init; } = [];
    [System.Text.Json.Serialization.JsonIgnore] public string Folder { get; init; } = "";
}

public sealed record CreateServerRequest(string Name, PaperVersion Version, int MemoryMb, int MaxPlayers,
    string OwnerNickname, bool EulaAccepted);

/// <summary>서버 목록의 설정 창에서 고치는 항목.</summary>
public sealed record ServerSettings(int MemoryMb, int MaxPlayers, int Port);

public sealed record CreateProgress(string Step, double? Fraction);

public sealed partial class ServerStore(AppPaths paths, PaperClient paper, JavaInstaller java, Downloader downloader)
{
    public const string JarName = "paper.jar";
    public const int MaxNameLength = 50;
    private const string PropertiesName = "server.properties";
    private const string InfoName = "easyserver.json";
    private static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    public IReadOnlyList<ServerInfo> List()
    {
        if (!Directory.Exists(paths.Servers)) return [];
        var servers = new List<ServerInfo>();
        foreach (var folder in Directory.GetDirectories(paths.Servers).Order())
        {
            var file = Path.Combine(folder, InfoName);
            if (!File.Exists(file)) continue;
            try
            {
                if (JsonSerializer.Deserialize<ServerInfo>(File.ReadAllText(file)) is { } info)
                    servers.Add(info with { Folder = folder });
            }
            catch (JsonException) { /* 손상된 항목 하나 때문에 나머지 서버까지 숨기지 않는다. */ }
        }
        return servers;
    }

    public void Save(ServerInfo info)
    {
        var file = Path.Combine(info.Folder, InfoName);
        File.WriteAllText(file + ".tmp", JsonSerializer.Serialize(info, Json));
        File.Move(file + ".tmp", file, overwrite: true);
    }

    public async Task<ServerInfo> CreateAsync(CreateServerRequest request, IProgress<CreateProgress>? progress = null,
        CancellationToken ct = default)
    {
        Validate(request);
        progress?.Report(new("서버 파일 정보를 확인하는 중", null));
        var build = await paper.GetBestBuildAsync(request.Version.Id, ct);

        var release = JavaInstaller.PickRelease(request.Version.MinimumJava);
        await java.EnsureAsync(release, Step($"Java {release} 받는 중"), ct);

        var folder = NewFolder(request.Name);
        Directory.CreateDirectory(folder);
        try
        {
            await downloader.DownloadAsync(build.Url, build.Sha256, Path.Combine(folder, JarName),
                Step($"Paper {request.Version.Id} 받는 중"), ct);
            await File.WriteAllTextAsync(Path.Combine(folder, "eula.txt"), "eula=true\n", ct);
            await File.WriteAllTextAsync(Path.Combine(folder, "server.properties"),
                ServerProperties.Set("", new Dictionary<string, string>
                {
                    ["motd"] = request.Name,
                    ["max-players"] = request.MaxPlayers.ToString(),
                    ["server-port"] = "25565",
                    ["online-mode"] = "true",
                    ["white-list"] = "true",
                    ["enforce-whitelist"] = "true",
                }), ct);
            var info = new ServerInfo
            {
                Name = request.Name.Trim(), Version = request.Version.Id, Build = build.Id, JavaRelease = release,
                MemoryMb = request.MemoryMb, PendingWhitelist = [request.OwnerNickname.Trim()], Folder = folder,
            };
            Save(info);
            return info;
        }
        catch
        {
            Directory.Delete(folder, recursive: true); // 방금 이 메서드가 만든 폴더만 지운다.
            throw;
        }

        IProgress<double> Step(string text) => new Relay(f => progress?.Report(new(text, f)));
    }

    public static void Validate(CreateServerRequest request)
    {
        ValidateName(request.Name);
        if (!Whitelist.IsValidNickname(request.OwnerNickname.Trim()))
            throw new FriendlyException("마인크래프트 닉네임이 올바르지 않습니다.", "영문, 숫자, 밑줄로 된 3~16자 닉네임을 입력하세요.");
        if (request.MemoryMb < 1024)
            throw new FriendlyException("메모리가 너무 적습니다.", "1GB 이상으로 정하세요.");
        if (request.MaxPlayers < 1)
            throw new FriendlyException("최대 인원이 올바르지 않습니다.", "1명 이상으로 정하세요.");
        if (!request.EulaAccepted)
            throw new FriendlyException("마인크래프트 EULA에 동의하지 않았습니다.", "약관을 읽고 동의해야 서버를 만들 수 있습니다.");
    }

    private static void ValidateName(string name)
    {
        if (string.IsNullOrWhiteSpace(name))
            throw new FriendlyException("서버 이름이 비어 있습니다.", "서버 이름을 입력하세요.");
        if (name.Trim().Length > MaxNameLength)
            throw new FriendlyException("서버 이름이 너무 깁니다.", $"{MaxNameLength}자 이하로 줄이세요.");
    }

    /// <summary>앱에 보이는 이름을 바꾼다. 폴더 이름은 그대로 둔다.</summary>
    public ServerInfo Rename(ServerInfo info, string name)
    {
        ValidateName(name);
        var renamed = info with { Name = name.Trim() };
        UpdateMotd(renamed.Folder, info.Name, renamed.Name);
        Save(renamed);
        return renamed;
    }

    public static ServerSettings ReadSettings(ServerInfo info)
    {
        var file = Path.Combine(info.Folder, PropertiesName);
        var text = File.Exists(file) ? LiveFile.Read(file, t => t) : "";
        return new(info.MemoryMb,
            int.TryParse(ServerProperties.Get(text, "max-players"), out var players) ? players : 20,
            ServerProcess.ReadPort(info.Folder));
    }

    /// <summary>꺼져 있는 서버의 기본 설정을 바꾼다.</summary>
    public ServerInfo ApplySettings(ServerInfo info, ServerSettings settings)
    {
        if (settings.MemoryMb < 1024)
            throw new FriendlyException("메모리가 너무 적습니다.", "1GB 이상으로 정하세요.");
        if (settings.MaxPlayers < 1)
            throw new FriendlyException("최대 인원이 올바르지 않습니다.", "1명 이상으로 정하세요.");
        if (settings.Port is < 1 or > 65535)
            throw new FriendlyException("포트 번호가 올바르지 않습니다.", "1~65535 사이로 정하세요. 보통 25565를 씁니다.");
        EditProperties(info.Folder, _ => new()
        {
            ["max-players"] = settings.MaxPlayers.ToString(), ["server-port"] = settings.Port.ToString(),
        });
        var updated = info with { MemoryMb = settings.MemoryMb };
        Save(updated);
        return updated;
    }

    /// <summary>꺼져 있는 서버를 월드까지 통째로 복사한다.</summary>
    public ServerInfo Duplicate(ServerInfo info, IProgress<double>? progress = null, CancellationToken ct = default)
    {
        var name = CopyName(info.Name, List().Select(s => s.Name).ToHashSet());
        // 숨김 파일도 빠뜨리지 않는다. 링크를 따라가면 원본과 복사본이 같은 월드를 쓸 수 있어 먼저 확인한다.
        var all = new EnumerationOptions { RecurseSubdirectories = true, AttributesToSkip = 0, IgnoreInaccessible = false };
        var entries = new DirectoryInfo(info.Folder).EnumerateFileSystemInfos("*", all).ToList();
        if (entries.FirstOrDefault(e => e.LinkTarget is not null) is { } link)
            throw new FriendlyException($"서버 폴더 안에 다른 곳을 가리키는 링크({link.Name})가 있어 복제할 수 없습니다.",
                "링크 대신 실제 폴더를 넣은 뒤 다시 시도하세요.");

        var folder = NewFolder(name);
        Directory.CreateDirectory(folder);
        try
        {
            foreach (var directory in entries.OfType<DirectoryInfo>())
                Directory.CreateDirectory(Path.Combine(folder, Path.GetRelativePath(info.Folder, directory.FullName)));
            var files = entries.OfType<FileInfo>().ToList();
            var (total, done) = (Math.Max(1, files.Sum(f => f.Length)), 0L);
            foreach (var file in files)
            {
                ct.ThrowIfCancellationRequested();
                var relative = Path.GetRelativePath(info.Folder, file.FullName);
                // 정보 파일은 마지막에 쓴다. 중간에 앱이 죽어도 덜 복사된 서버가 목록에 나오지 않는다.
                if (relative != InfoName) file.CopyTo(Path.Combine(folder, relative));
                done += file.Length;
                progress?.Report((double)done / total);
            }
            var copy = info with { Name = name, Folder = folder, PendingWhitelist = [.. info.PendingWhitelist] };
            UpdateMotd(folder, info.Name, name);
            Save(copy);
            return copy;
        }
        catch
        {
            Directory.Delete(folder, recursive: true); // 방금 이 메서드가 만든 폴더만 지운다.
            throw;
        }
    }

    public static string CopyName(string name, IReadOnlySet<string> taken)
    {
        for (var i = 1; ; i++)
        {
            var suffix = i == 1 ? " (복사본)" : $" (복사본 {i})";
            var copy = name[..Math.Min(name.Length, MaxNameLength - suffix.Length)].TrimEnd() + suffix;
            if (!taken.Contains(copy)) return copy;
        }
    }

    // 사용자가 직접 정한 소개 문구는 건드리지 않고, 앱이 넣은 이름 그대로일 때만 바꾼다.
    private static void UpdateMotd(string folder, string oldName, string newName) => EditProperties(folder, text =>
        ServerProperties.Get(text, "motd") is { } motd && ServerProperties.Unescape(motd).Trim() == oldName
            ? new() { ["motd"] = newName } : []);

    private static void EditProperties(string folder, Func<string, Dictionary<string, string>> changes)
    {
        var file = Path.Combine(folder, PropertiesName);
        var text = File.Exists(file) ? LiveFile.Read(file, t => t) : "";
        var changed = changes(text);
        if (changed.Count == 0) return;
        File.WriteAllText(file + ".tmp", ServerProperties.Set(text, changed));
        File.Move(file + ".tmp", file, overwrite: true);
    }

    private string NewFolder(string name)
    {
        // Java와 플러그인이 한글 경로에서 문제를 일으킬 수 있어 폴더 이름은 영문으로 만든다.
        var slug = Slug(name);
        for (var i = 1; ; i++)
        {
            var folder = Path.Combine(paths.Servers, i == 1 ? slug : $"{slug}-{i}");
            if (!Directory.Exists(folder)) return folder;
        }
    }

    public static string Slug(string name)
    {
        var slug = NotSlug().Replace(name.ToLowerInvariant(), "-").Trim('-');
        // con, nul 같은 이름은 Windows에서 폴더로 쓸 수 없어 접두사를 붙인다.
        return slug.Length == 0 ? "server" : "server-" + slug[..Math.Min(slug.Length, 30)].Trim('-');
    }

    [GeneratedRegex("[^a-z0-9]+")] private static partial Regex NotSlug();

    private sealed class Relay(Action<double> report) : IProgress<double>
    {
        public void Report(double value) => report(value);
    }
}
