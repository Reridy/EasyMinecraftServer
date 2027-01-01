namespace EasyServer.Core;

/// <summary>서버가 동시에 쓰고 있을 수 있는 파일을 읽는다.</summary>
internal static class LiveFile
{
    /// <summary>
    /// Windows의 File.ReadAllText는 다른 프로세스의 쓰기를 막는다. 서버의 저장이 실패하지 않도록 모든 공유를 허용한다.
    /// 쓰는 도중이라 열 수 없거나 내용이 덜 쓰였으면 잠깐 뒤 다시 읽는다.
    /// </summary>
    public static T Read<T>(string path, Func<string, T> parse)
    {
        for (var attempt = 1; ; attempt++)
            try
            {
                using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                using var reader = new StreamReader(stream);
                return parse(reader.ReadToEnd());
            }
            catch (Exception e) when (attempt < 10 && e is IOException and not (FileNotFoundException or DirectoryNotFoundException)
                                                         or System.Text.Json.JsonException)
            {
                Thread.Sleep(50);
            }
    }
}
