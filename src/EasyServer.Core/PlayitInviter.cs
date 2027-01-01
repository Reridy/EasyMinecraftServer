namespace EasyServer.Core;

/// <summary>계정 연결부터 외부 주소 발급까지의 전체 흐름.</summary>
public sealed class PlayitInviter(PlayitApi api, PlayitAgent agent, TimeSpan? pollInterval = null)
{
    private readonly TimeSpan _poll = pollInterval ?? TimeSpan.FromSeconds(3);

    /// <param name="openBrowser">사용자가 연결을 승인할 주소를 연다.</param>
    /// <returns>친구에게 보낼 주소.</returns>
    public async Task<string> InviteAsync(int port, Action<string> openBrowser, IProgress<string>? progress = null,
        CancellationToken ct = default)
    {
        progress?.Report("playit 프로그램을 준비하는 중");
        var exe = await agent.EnsureInstalledAsync(null, ct);

        PlayitRunData run;
        try
        {
            var saved = agent.ReadSecret() ?? await ConnectAccountAsync(openBrowser, progress, ct);
            run = await api.GetRunDataAsync(saved, port, ct);
        }
        catch (PlayitKeyRejectedException)
        {
            agent.ForgetSecret();
            run = await api.GetRunDataAsync(await ConnectAccountAsync(openBrowser, progress, ct), port, ct);
        }
        var secret = agent.ReadSecret()!;

        progress?.Report("외부 주소를 만드는 중");
        agent.Start(exe);
        if (run is { Tunnel: null, IsPending: false })
            await api.CreateMinecraftTunnelAsync(secret, run.AgentId, port, ct);

        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(90));
        try
        {
            while (true)
            {
                run = await api.GetRunDataAsync(secret, port, timeout.Token);
                if (run.Tunnel is { DisabledReason: { } reason })
                    throw new FriendlyException($"playit 터널이 꺼져 있습니다: {reason}", "playit.gg에 로그인해 터널 상태를 확인하세요.");
                if (agent.State is "disabled_over_limit")
                    throw new FriendlyException("playit 계정의 사용 한도를 넘었습니다.", "playit.gg에서 쓰지 않는 연결을 지운 뒤 다시 시도하세요.");
                if (run.Tunnel is { } tunnel && agent.State == "running") return tunnel.Address;
                await Task.Delay(_poll, timeout.Token);
            }
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            throw new FriendlyException("playit 연결이 90초 안에 끝나지 않았습니다.",
                "잠시 뒤 친구 초대를 다시 누르세요. 백신이 playitd를 막는지도 확인하세요.");
        }
    }

    private async Task<string> ConnectAccountAsync(Action<string> openBrowser, IProgress<string>? progress, CancellationToken ct)
    {
        var code = PlayitApi.NewClaimCode();
        // 코드를 먼저 등록해야 브라우저에서 연결 화면이 열린다.
        var status = await api.ClaimSetupAsync(code, ct);
        openBrowser(PlayitApi.ClaimUrl(code));
        progress?.Report("브라우저에서 playit 연결을 승인해 주세요");
        while (status != ClaimStatus.UserAccepted)
        {
            if (status == ClaimStatus.UserRejected) throw PlayitApi.Explain("UserRejected");
            await Task.Delay(_poll, ct);
            status = await api.ClaimSetupAsync(code, ct);
        }
        var secret = await api.ClaimExchangeAsync(code, ct);
        agent.SaveSecret(secret);
        return secret;
    }
}
