using System.Net;
using System.Text;

namespace EasyServer.Tests;

public sealed class TempFolder : IDisposable
{
    public string Path { get; } = Directory.CreateTempSubdirectory("easyserver-").FullName;
    public AppPaths Paths => new(Path);
    public void Dispose()
    {
        // Windows는 방금 끝난 프로세스의 파일을 잠깐 잡고 있을 수 있다.
        for (var i = 0; ; i++)
            try { Directory.Delete(Path, true); return; }
            catch (Exception e) when (i < 20 && e is IOException or UnauthorizedAccessException) { Thread.Sleep(250); }
    }
}

public sealed class FakeHttp(Func<HttpRequestMessage, string, string> respond) : HttpMessageHandler
{
    public List<(string Path, string Body, string? Auth)> Calls { get; } = [];

    protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken ct)
    {
        var body = request.Content is null ? "" : await request.Content.ReadAsStringAsync(ct);
        Calls.Add((request.RequestUri!.AbsolutePath, body,
            request.Headers.TryGetValues("Authorization", out var a) ? a.Single() : null));
        return new(HttpStatusCode.OK) { Content = new StringContent(respond(request, body), Encoding.UTF8, "application/json") };
    }
}
