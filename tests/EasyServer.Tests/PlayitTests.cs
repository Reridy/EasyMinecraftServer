using System.Text.Json;

namespace EasyServer.Tests;

public sealed class PlayitTests
{
    private const string Agent = "11111111-1111-1111-1111-111111111111";

    private static string RunData(string tunnels = "", string pending = "") =>
        $$"""{"status":"success","data":{"agent_id":"{{Agent}}","tunnels":[{{tunnels}}],"pending":[{{pending}}],"notices":[],"permissions":{} } }""";

    private static string Tunnel(string address, string? port, string type = "minecraft-java", string? disabled = null) => $$"""
        {"id":"t","display_address":"{{address}}","tunnel_type":"{{type}}","disabled_reason":{{(disabled is null ? "null" : $"\"{disabled}\"")}},
         "agent_config":{"fields":[{{(port is null ? "" : $$"""{"name":"local_port","value":"{{port}}"}""")}}] } }
        """;

    private static PlayitRunData Parse(string json, int port)
    {
        using var doc = JsonDocument.Parse(json);
        return PlayitApi.ParseRunData(doc.RootElement.GetProperty("data"), port);
    }

    [Fact]
    public void Only_a_java_tunnel_for_this_port_is_reused()
    {
        var json = RunData(string.Join(",", Tunnel("bedrock", "25565", "minecraft-bedrock"), Tunnel("other", "25570"), Tunnel("mine", null)));
        Assert.Equal("mine", Parse(json, 25565).Tunnel!.Address);
        Assert.Equal("other", Parse(json, 25570).Tunnel!.Address);
        Assert.Null(Parse(json, 25580).Tunnel);
    }

    [Fact]
    public async Task Claim_waits_for_approval_then_creates_a_tunnel()
    {
        var (setups, created) = (0, false);
        var fake = new FakeHttp((request, _) => request.RequestUri!.AbsolutePath switch
        {
            "/claim/setup" => $$"""{"status":"success","data":"{{(++setups) switch { 1 => "WaitingForUserVisit", 2 => "WaitingForUser", _ => "UserAccepted" }}}"}""",
            "/claim/exchange" => """{"status":"success","data":{"secret_key":"abcd"}}""",
            "/v1/tunnels/create" => Create(),
            _ => created ? RunData(Tunnel("survival.joinmc.link", "25565")) : RunData(),
        });
        string Create() { created = true; return """{"status":"success","data":{"id":"t"}}"""; }

        using var temp = new TempFolder();
        var agent = new PlayitAgent(temp.Paths, new Downloader(Downloader.CreateHttpClient()));
        var inviter = new PlayitInviter(new PlayitApi(new HttpClient(fake)), agent, TimeSpan.FromMilliseconds(10));
        string? opened = null;
        using var cancel = new CancellationTokenSource();
        // 진짜 playitd는 가짜 키로 running이 되지 않으므로, 터널을 만든 뒤 조회하는 데까지만 확인한다.
        var invite = inviter.InviteAsync(25565, url => opened = url, null, cancel.Token);
        for (var i = 0; i < 600 && !created && !invite.IsCompleted; i++) await Task.Delay(100);
        cancel.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => invite);
        await agent.StopAsync();

        Assert.True(created);
        Assert.Matches("^https://playit.gg/claim/[0-9a-f]{10}$", opened);
        Assert.Equal("abcd", agent.ReadSecret());
        var create = fake.Calls.Single(c => c.Path == "/v1/tunnels/create");
        Assert.Equal("Agent-Key abcd", create.Auth);
        using var body = JsonDocument.Parse(create.Body);
        Assert.Equal("minecraft-java", body.RootElement.GetProperty("ports").GetProperty("details").GetString());
        Assert.Equal(Agent, body.RootElement.GetProperty("origin").GetProperty("data").GetProperty("agent_id").GetString());
    }

    [Theory]
    [InlineData("""{"message_kind":"response","data":{"ipc_version":3,"request_id":1,"response":{"type":"subscribe","data":{"snapshot":{"lifecycle":{"state":"waiting_for_secret"}}}}}}""", "waiting_for_secret")]
    [InlineData("""{"message_kind":"event","data":{"ipc_version":3,"event":{"type":"lifecycle","data":{"state":"running","data":{}}}}}""", "running")]
    [InlineData("""{"message_kind":"event","data":{"ipc_version":3,"event":{"type":"log","data":{"level":"info"}}}}""", null)]
    [InlineData("not json", null)]
    public void Agent_state_is_read_from_messages(string line, string? state) => Assert.Equal(state, PlayitAgent.ParseState(line));

    [Fact]
    public void Rejected_key_is_recognised() => Assert.IsType<PlayitKeyRejectedException>(
        PlayitApi.Explain("""{"type":"auth","message":"InvalidAgentKey"}"""));
}
