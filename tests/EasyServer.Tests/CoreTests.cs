using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace EasyServer.Tests;

public sealed class CoreTests
{
    [Fact]
    public void Properties_change_only_the_given_keys()
    {
        const string before = "#주석\r\nmotd=old\r\n\r\ncustom = mine\r\n#motd=x\r\n";
        var after = ServerProperties.Set(before, new Dictionary<string, string> { ["motd"] = "내 서버\\", ["pvp"] = "false" });
        Assert.Equal("#주석\r\nmotd=\\uB0B4 \\uC11C\\uBC84\\\\\r\n\r\ncustom = mine\r\n#motd=x\r\npvp=false\r\n", after);
        Assert.Equal("mine", ServerProperties.Get(after, "custom"));
        Assert.Null(ServerProperties.Get(after, "missing"));
    }

    [Theory]
    [InlineData("Steve_01", true)]
    [InlineData("ab", false)]
    [InlineData("스티브", false)]
    [InlineData("a\nstop", false)]
    [InlineData("Steve\n", false)]
    [InlineData("name stop", false)]
    public void Nickname_cannot_carry_a_command(string name, bool valid) =>
        Assert.Equal(valid, Whitelist.IsValidNickname(name));

    [Theory]
    [InlineData("내 서버", "server")]
    [InlineData("My SMP!", "server-my-smp")]
    [InlineData("../../evil", "server-evil")]
    [InlineData("con", "server-con")]
    public void Folder_name_is_safe(string name, string slug) => Assert.Equal(slug, ServerStore.Slug(name));

    [Theory]
    [InlineData(17, 17)]
    [InlineData(18, 21)]
    [InlineData(21, 21)]
    [InlineData(25, 25)]
    [InlineData(29, 29)]
    public void Java_uses_a_long_term_release(int minimum, int release) =>
        Assert.Equal(release, JavaInstaller.PickRelease(minimum));

    [Fact]
    public void Versions_hide_prereleases_and_sort_numerically()
    {
        using var doc = JsonDocument.Parse("""
            {"versions":[
              {"version":{"id":"1.21.9","java":{"version":{"minimum":21}}}},
              {"version":{"id":"1.21.11","java":{"version":{"minimum":21}}}},
              {"version":{"id":"26.4.1","java":{"version":{"minimum":25}}}},
              {"version":{"id":"26.4-rc-2","java":{"version":{"minimum":25}}}},
              {"version":{"id":"1.8.8","java":{"version":{"minimum":8}}}}]}
            """);
        Assert.Equal(["26.4.1", "1.21.11", "1.21.9"], PaperClient.ParseVersions(doc.RootElement).Select(v => v.Id));
    }

    [Fact]
    public void Stable_build_wins_over_newer_beta()
    {
        static string Build(int id, string channel) => $$"""
            {"id":{{id}},"channel":"{{channel}}","downloads":{"server:default":{"url":"u","checksums":{"sha256":"s"} } } }
            """;
        using var mixed = JsonDocument.Parse($"[{Build(9, "BETA")},{Build(7, "STABLE")},{Build(6, "STABLE")}]");
        using var beta = JsonDocument.Parse($"[{Build(3, "ALPHA")},{Build(2, "BETA")}]");
        Assert.Equal(7, PaperClient.PickBuild(mixed.RootElement)!.Id);
        Assert.Equal(2, PaperClient.PickBuild(beta.RootElement)!.Id);
    }

    [Fact]
    public async Task Download_with_wrong_hash_leaves_nothing_behind()
    {
        using var temp = new TempFolder();
        var downloader = new Downloader(new HttpClient(new FakeHttp((_, _) => "data")));
        var target = Path.Combine(temp.Path, "file.jar");
        await Assert.ThrowsAsync<FriendlyException>(() => downloader.DownloadAsync("https://x.test/f", new string('0', 64), target));
        Assert.Empty(Directory.GetFiles(temp.Path));
        await downloader.DownloadAsync("https://x.test/f", Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes("data"))), target);
        Assert.Equal("data", File.ReadAllText(target));
    }

    [Fact]
    public void Eula_must_be_accepted() => Assert.Contains("EULA", Assert.Throws<FriendlyException>(() =>
        ServerStore.Validate(new("a", new("26.4.1", 25), 2048, 10, "Steve", EulaAccepted: false))).Cause);

    [Theory]
    [InlineData("[10:00:00 ERROR]: **** FAILED TO BIND TO PORT!", "포트")]
    [InlineData("Error occurred during initialization of VM: Could not reserve enough space for object heap", "메모리")]
    [InlineData("[10:00:00 INFO]: <Steve> java.lang.OutOfMemoryError", null)]
    [InlineData("[10:00:00 INFO]: Done (3.2s)!", null)]
    public void Known_errors_are_explained_in_korean(string line, string? expected)
    {
        var problem = LogDiagnosis.Explain(line);
        if (expected is null) Assert.Null(problem);
        else Assert.Contains(expected, problem!.Cause);
    }

    [Fact]
    public void Network_failure_is_explained() =>
        Assert.Contains("인터넷", FriendlyException.From(new HttpRequestException("x")).Cause);

    [Fact]
    public void Files_are_readable_while_the_server_writes_them()
    {
        using var temp = new TempFolder();
        File.WriteAllText(Path.Combine(temp.Path, "server.properties"), "server-port=25570\n");
        using (new FileStream(Path.Combine(temp.Path, "server.properties"), FileMode.Open, FileAccess.Write, FileShare.ReadWrite))
            Assert.Equal(25570, ServerProcess.ReadPort(temp.Path));

        // 절반만 쓰인 목록을 읽으면 다 쓰일 때까지 다시 읽는다.
        var whitelist = Path.Combine(temp.Path, "whitelist.json");
        File.WriteAllText(whitelist, """[{"name":"Ste""");
        var reads = 0;
        var names = LiveFile.Read(whitelist, text =>
        {
            if (++reads == 2) File.WriteAllText(whitelist, """[{"name":"Steve"}]""");
            using var doc = JsonDocument.Parse(text);
            return doc.RootElement[0].GetProperty("name").GetString();
        });
        Assert.Equal("Steve", names);
        Assert.Equal(3, reads);
    }
}
