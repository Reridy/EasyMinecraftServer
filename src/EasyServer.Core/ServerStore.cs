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

public sealed record CreateProgress(string Step, double? Fraction);

public sealed partial class ServerStore(AppPaths paths, PaperClient paper, JavaInstaller java, Downloader downloader)
{
    public const string JarName = "paper.jar";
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
        if (string.IsNullOrWhiteSpace(request.Name))
            throw new FriendlyException("서버 이름이 비어 있습니다.", "서버 이름을 입력하세요.");
        if (!Whitelist.IsValidNickname(request.OwnerNickname.Trim()))
            throw new FriendlyException("마인크래프트 닉네임이 올바르지 않습니다.", "영문, 숫자, 밑줄로 된 3~16자 닉네임을 입력하세요.");
        if (request.MemoryMb < 1024)
            throw new FriendlyException("메모리가 너무 적습니다.", "1GB 이상으로 정하세요.");
        if (request.MaxPlayers < 1)
            throw new FriendlyException("최대 인원이 올바르지 않습니다.", "1명 이상으로 정하세요.");
        if (!request.EulaAccepted)
            throw new FriendlyException("마인크래프트 EULA에 동의하지 않았습니다.", "약관을 읽고 동의해야 서버를 만들 수 있습니다.");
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
