using System.Runtime.InteropServices;

namespace EasyServer.Core;

public static partial class SystemMemory
{
    /// <summary>PC 전체 메모리와 지금 쓸 수 있는 메모리(MB). 알 수 없으면 null.</summary>
    public static (long Total, long Available)? Read()
    {
        if (OperatingSystem.IsWindows())
        {
            var status = new MemoryStatus { Length = (uint)Marshal.SizeOf<MemoryStatus>() };
            return GlobalMemoryStatusEx(ref status) ? ((long)(status.Total >> 20), (long)(status.Available >> 20)) : null;
        }
        if (!File.Exists("/proc/meminfo")) return null;
        var values = File.ReadLines("/proc/meminfo").Select(l => l.Split([':', ' '], StringSplitOptions.RemoveEmptyEntries))
            .Where(p => p.Length > 1).ToDictionary(p => p[0], p => long.Parse(p[1]) / 1024);
        return (values["MemTotal"], values["MemAvailable"]);
    }

    public static int RecommendedMb(long totalMb) => totalMb switch { >= 15000 => 4096, >= 7500 => 3072, _ => 2048 };

    [StructLayout(LayoutKind.Sequential)]
    private struct MemoryStatus
    {
        public uint Length, Load;
        public ulong Total, Available, TotalPageFile, AvailablePageFile, TotalVirtual, AvailableVirtual, Extended;
    }

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GlobalMemoryStatusEx(ref MemoryStatus status);
}
