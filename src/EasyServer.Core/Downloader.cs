using System.Security.Cryptography;

namespace EasyServer.Core;

public sealed class Downloader(HttpClient http)
{
    public const string UserAgent = "easy-server-app/0.1.0";

    public static HttpClient CreateHttpClient()
    {
        var http = new HttpClient { Timeout = TimeSpan.FromSeconds(100) };
        http.DefaultRequestHeaders.UserAgent.ParseAdd(UserAgent);
        return http;
    }

    /// <summary>임시 파일로 받아 SHA-256을 검증한 뒤에만 최종 위치로 옮긴다.</summary>
    public async Task DownloadAsync(string url, string sha256, string destination,
        IProgress<double>? progress = null, CancellationToken ct = default)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(destination)!);
        var part = destination + ".part";
        try
        {
            using (var response = await http.GetAsync(url, HttpCompletionOption.ResponseHeadersRead, ct))
            {
                response.EnsureSuccessStatusCode();
                var total = response.Content.Headers.ContentLength;
                await using var input = await response.Content.ReadAsStreamAsync(ct);
                await using var output = File.Create(part);
                using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                var buffer = new byte[128 * 1024];
                long done = 0;
                while (true)
                {
                    // 연결이 살아 있는데 데이터가 오지 않는 상태로 영원히 기다리지 않는다.
                    using var stall = CancellationTokenSource.CreateLinkedTokenSource(ct);
                    stall.CancelAfter(TimeSpan.FromSeconds(60));
                    var read = await input.ReadAsync(buffer, stall.Token);
                    if (read == 0) break;
                    hash.AppendData(buffer, 0, read);
                    await output.WriteAsync(buffer.AsMemory(0, read), ct);
                    done += read;
                    if (total > 0) progress?.Report((double)done / total.Value);
                }
                if (!Convert.ToHexString(hash.GetHashAndReset()).Equals(sha256, StringComparison.OrdinalIgnoreCase))
                    throw new FriendlyException("받은 파일이 원본과 다릅니다.",
                        "다운로드 중 손상됐을 수 있습니다. 다시 시도하세요. 반복되면 네트워크나 백신을 확인하세요.");
            }
            File.Move(part, destination, overwrite: true);
        }
        finally
        {
            if (File.Exists(part)) File.Delete(part);
        }
    }
}
