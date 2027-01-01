using System.Formats.Tar;
using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace EasyServer.Core;

/// <summary>앱 폴더 안에만 Java를 설치한다. PC에 이미 있는 Java는 건드리지 않는다.</summary>
public sealed class JavaInstaller(HttpClient http, Downloader downloader, AppPaths paths)
{
    private static readonly int[] LongTermReleases = [17, 21, 25];

    public static int PickRelease(int minimum) =>
        LongTermReleases.FirstOrDefault(r => r >= minimum, minimum);

    public string ExecutablePath(int release) => Path.Combine(paths.Java, release.ToString(), "bin",
        OperatingSystem.IsWindows() ? "java.exe" : "java");

    public async Task<string> EnsureAsync(int release, IProgress<double>? progress = null, CancellationToken ct = default)
    {
        var exe = ExecutablePath(release);
        if (File.Exists(exe)) return exe;

        var os = OperatingSystem.IsWindows() ? "windows" : "linux";
        var arch = RuntimeInformation.OSArchitecture == Architecture.Arm64 && os == "linux" ? "aarch64" : "x64";
        using var doc = JsonDocument.Parse(await http.GetStringAsync(
            $"https://api.adoptium.net/v3/assets/latest/{release}/hotspot?os={os}&architecture={arch}&image_type=jre", ct));
        if (doc.RootElement.GetArrayLength() == 0)
            throw new FriendlyException($"이 PC에 맞는 Java {release}을(를) 찾지 못했습니다.", "다른 마인크래프트 버전을 골라 주세요.");
        var package = doc.RootElement[0].GetProperty("binary").GetProperty("package");

        var archive = Path.Combine(paths.Java, Path.GetFileName(package.GetProperty("name").GetString()!));
        var staging = Path.Combine(paths.Java, $".{release}-{Guid.NewGuid():N}");
        try
        {
            await downloader.DownloadAsync(package.GetProperty("link").GetString()!,
                package.GetProperty("checksum").GetString()!, archive, progress, ct);
            Directory.CreateDirectory(staging);
            if (archive.EndsWith(".zip", StringComparison.OrdinalIgnoreCase))
                await ZipFile.ExtractToDirectoryAsync(archive, staging, ct);
            else
            {
                await using var gzip = new GZipStream(File.OpenRead(archive), CompressionMode.Decompress);
                await TarFile.ExtractToDirectoryAsync(gzip, staging, overwriteFiles: false, ct);
            }
            // 압축 안의 최상위 폴더(jdk-…-jre) 하나를 통째로 옮긴다.
            var target = Path.Combine(paths.Java, release.ToString());
            if (Directory.Exists(target)) Directory.Delete(target, recursive: true); // 실행 파일이 없는 불완전한 설치
            Directory.Move(Directory.GetDirectories(staging).Single(), target);
        }
        finally
        {
            if (File.Exists(archive)) File.Delete(archive);
            if (Directory.Exists(staging)) Directory.Delete(staging, recursive: true);
        }
        return exe;
    }
}
