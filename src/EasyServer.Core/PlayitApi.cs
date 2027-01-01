using System.Net;
using System.Net.Http.Json;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace EasyServer.Core;

public enum ClaimStatus { WaitingForUserVisit, WaitingForUser, UserAccepted, UserRejected }

public sealed record PlayitTunnel(string Id, string Address, string? DisabledReason);

public sealed record PlayitRunData(string AgentId, PlayitTunnel? Tunnel, bool IsPending);

/// <summary>playit 공식 에이전트(playit-agent v2.1.1)가 쓰는 API 중 필요한 것만 구현한다.</summary>
public sealed class PlayitApi(HttpClient http)
{
    private const string Base = "https://api.playit.gg";

    public static string NewClaimCode() => Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(5));
    public static string ClaimUrl(string code) => $"https://playit.gg/claim/{code}";

    public async Task<ClaimStatus> ClaimSetupAsync(string code, CancellationToken ct = default)
    {
        var data = await CallAsync("/claim/setup", new JsonObject
        {
            ["code"] = code, ["agent_type"] = "assignable", ["version"] = "easy-server-app 0.1.0",
        }, null, ct);
        return Enum.Parse<ClaimStatus>(data.GetString()!);
    }

    public async Task<string> ClaimExchangeAsync(string code, CancellationToken ct = default) =>
        (await CallAsync("/claim/exchange", new JsonObject { ["code"] = code }, null, ct))
        .GetProperty("secret_key").GetString()!;

    public async Task<PlayitRunData> GetRunDataAsync(string secret, int port, CancellationToken ct = default) =>
        ParseRunData(await CallAsync("/v1/agents/rundata", new JsonObject(), secret, ct), port);

    public Task CreateMinecraftTunnelAsync(string secret, string agentId, int port, CancellationToken ct = default) =>
        CallAsync("/v1/tunnels/create", new JsonObject
        {
            ["ports"] = new JsonObject { ["type"] = "tunnel-type", ["details"] = "minecraft-java" },
            ["origin"] = new JsonObject
            {
                ["type"] = "agent",
                ["data"] = new JsonObject
                {
                    ["agent_id"] = agentId,
                    ["config"] = new JsonObject
                    {
                        ["fields"] = new JsonArray(
                            new JsonObject { ["name"] = "local_ip", ["value"] = "127.0.0.1" },
                            new JsonObject { ["name"] = "local_port", ["value"] = port.ToString() }),
                    },
                },
            },
            ["enabled"] = true,
            ["alloc"] = null,
            ["name"] = TunnelName(port),
            ["firewall_id"] = null,
        }, secret, ct);

    private static string TunnelName(int port) => $"easy-server-{port}";

    public static PlayitRunData ParseRunData(JsonElement data, int port)
    {
        PlayitTunnel? found = null;
        foreach (var tunnel in data.GetProperty("tunnels").EnumerateArray())
        {
            if (tunnel.GetProperty("tunnel_type").GetString() != "minecraft-java") continue;
            var localPort = tunnel.GetProperty("agent_config").GetProperty("fields").EnumerateArray()
                .Where(f => f.GetProperty("name").GetString() == "local_port")
                .Select(f => f.GetProperty("value").GetString()).FirstOrDefault() ?? "25565";
            if (localPort != port.ToString()) continue;
            found = new(tunnel.GetProperty("id").GetString()!, tunnel.GetProperty("display_address").GetString()!,
                tunnel.GetProperty("disabled_reason").GetString());
            if (found.DisabledReason is null) break;
        }
        var pending = data.GetProperty("pending").EnumerateArray()
            .Any(p => p.GetProperty("name").GetString() == TunnelName(port));
        return new(data.GetProperty("agent_id").GetString()!, found, pending);
    }

    private async Task<JsonElement> CallAsync(string path, JsonObject body, string? secret, CancellationToken ct)
    {
        using var request = new HttpRequestMessage(HttpMethod.Post, Base + path) { Content = JsonContent.Create(body) };
        if (secret is not null) request.Headers.TryAddWithoutValidation("Authorization", $"Agent-Key {secret}");
        using var response = await http.SendAsync(request, ct);
        if (response.StatusCode == HttpStatusCode.TooManyRequests)
            throw new FriendlyException("playit에 너무 자주 요청했습니다.", "1분쯤 기다린 뒤 다시 시도하세요.");

        JsonElement root;
        try { root = JsonSerializer.Deserialize<JsonElement>(await response.Content.ReadAsStringAsync(ct)); }
        catch (JsonException e)
        {
            throw new FriendlyException("playit의 응답을 이해하지 못했습니다.", "잠시 뒤 다시 시도하세요. 계속되면 playit 장애일 수 있습니다.", e);
        }
        var data = root.GetProperty("data");
        if (root.GetProperty("status").GetString() == "success") return data;
        throw Explain(data.ToString());
    }

    public static Exception Explain(string error)
    {
        if (error.Contains("InvalidAgentKey") || error.Contains("InvalidApiKey")) return new PlayitKeyRejectedException();
        if (error.Contains("RequiresVerifiedAccount"))
            return new FriendlyException("playit 계정의 이메일 인증이 필요합니다.", "playit.gg에 로그인해 이메일을 인증한 뒤 다시 시도하세요.");
        if (error.Contains("RequiresPlayitPremium"))
            return new FriendlyException("playit 무료 범위를 넘었습니다.", "playit.gg에서 쓰지 않는 터널을 지운 뒤 다시 시도하세요.");
        if (error.Contains("CodeExpired"))
            return new FriendlyException("playit 연결 시간이 지났습니다.", "친구 초대를 다시 눌러 새로 연결하세요.");
        if (error.Contains("UserRejected"))
            return new FriendlyException("playit 연결이 거절됐습니다.", "친구 초대를 다시 누르고 브라우저에서 승인하세요.");
        return new FriendlyException($"playit에서 오류를 돌려줬습니다: {error}", "잠시 뒤 다시 시도하세요.");
    }
}

/// <summary>저장된 연결 키가 더는 유효하지 않다. 다시 연결해야 한다.</summary>
public sealed class PlayitKeyRejectedException : Exception;
