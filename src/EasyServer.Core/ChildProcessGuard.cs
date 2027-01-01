using System.Diagnostics;
using System.Runtime.InteropServices;

namespace EasyServer.Core;

/// <summary>앱이 비정상 종료돼도 자식 프로세스가 남지 않게 Windows 작업 개체에 묶는다.</summary>
internal static partial class ChildProcessGuard
{
    private static readonly nint Job = OperatingSystem.IsWindows() ? CreateJob() : 0;

    public static void Attach(Process process)
    {
        if (Job != 0) AssignProcessToJobObject(Job, process.Handle);
    }

    private static unsafe nint CreateJob()
    {
        var job = CreateJobObjectW(0, 0);
        if (job == 0) return 0;
        var info = new ExtendedLimit { Basic = { LimitFlags = 0x2000 } }; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        return SetInformationJobObject(job, 9, &info, (uint)sizeof(ExtendedLimit)) ? job : 0;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BasicLimit
    {
        public long PerProcessUserTimeLimit, PerJobUserTimeLimit;
        public uint LimitFlags;
        public nuint MinimumWorkingSetSize, MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public nuint Affinity;
        public uint PriorityClass, SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ExtendedLimit
    {
        public BasicLimit Basic;
        public ulong ReadOps, WriteOps, OtherOps, ReadBytes, WriteBytes, OtherBytes;
        public nuint ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
    }

    [LibraryImport("kernel32.dll")] private static partial nint CreateJobObjectW(nint attributes, nint name);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool SetInformationJobObject(nint job, int infoClass, void* info, uint length);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool AssignProcessToJobObject(nint job, nint process);
}
