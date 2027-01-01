using System.Text.Json;

namespace EasyServer.Core;

public sealed record PaperVersion(string Id, int MinimumJava);

public sealed record PaperBuild(int Id, string Channel, string Url, string Sha256)
{
    public bool IsStable => Channel is "STABLE" or "RECOMMENDED";
}

public sealed class PaperClient(HttpClient http)
{
    private const string Base = "https://fill.papermc.io/v3/projects/paper/versions";
    private static readonly Version Oldest = new(1, 18, 2);

    /// <summary>정식 버전만 최신순으로 돌려준다.</summary>
    public async Task<IReadOnlyList<PaperVersion>> GetVersionsAsync(CancellationToken ct = default)
    {
        using var doc = JsonDocument.Parse(await http.GetStringAsync(Base, ct));
        return ParseVersions(doc.RootElement);
    }

    public async Task<PaperBuild> GetBestBuildAsync(string version, CancellationToken ct = default)
    {
        using var doc = JsonDocument.Parse(
            await http.GetStringAsync($"{Base}/{Uri.EscapeDataString(version)}/builds", ct));
        return PickBuild(doc.RootElement) ?? throw new FriendlyException(
            $"{version} 버전의 Paper 서버 파일이 아직 없습니다.", "다른 버전을 골라 주세요.");
    }

    public static IReadOnlyList<PaperVersion> ParseVersions(JsonElement root) =>
        [.. root.GetProperty("versions").EnumerateArray()
            .Select(v => v.GetProperty("version"))
            .Select(v => new PaperVersion(v.GetProperty("id").GetString()!,
                v.GetProperty("java").GetProperty("version").GetProperty("minimum").GetInt32()))
            .Where(v => Version.TryParse(v.Id, out var parsed) && parsed >= Oldest)
            .OrderByDescending(v => Version.Parse(v.Id))];

    /// <summary>안정 빌드를 우선하고, 없으면 베타, 알파 순으로 고른다.</summary>
    public static PaperBuild? PickBuild(JsonElement builds) =>
        builds.EnumerateArray()
            .Where(b => b.GetProperty("downloads").TryGetProperty("server:default", out _))
            .Select(b =>
            {
                var file = b.GetProperty("downloads").GetProperty("server:default");
                return new PaperBuild(b.GetProperty("id").GetInt32(), b.GetProperty("channel").GetString()!,
                    file.GetProperty("url").GetString()!,
                    file.GetProperty("checksums").GetProperty("sha256").GetString()!);
            })
            .OrderByDescending(b => b.IsStable ? 2 : b.Channel == "BETA" ? 1 : 0)
            .ThenByDescending(b => b.Id)
            .FirstOrDefault();
}
