using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using Microsoft.Win32;

namespace EasyServer.Core;

/// <summary>폴더를 Windows 휴지통으로 보낸다. 휴지통에 넣을 수 없으면 영구 삭제하지 않고 멈춘다.</summary>
public static class RecycleBin
{
    /// <param name="owner">Windows가 직접 물어볼 때 그 창이 뒤에 숨지 않도록 할 앱 창.</param>
    public static Task SendAsync(string folder, nint owner = 0)
    {
        if (!OperatingSystem.IsWindows())
            throw new FriendlyException("휴지통으로 보내기는 Windows에서만 됩니다.", "서버 폴더를 열어 직접 지우세요.");
        return RunAsync(folder, owner);
    }

    [SupportedOSPlatform("windows")]
    private static Task RunAsync(string folder, nint owner)
    {
        var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try
            {
                Send(folder, owner);
                done.SetResult();
            }
            catch (Exception e) { done.SetException(e); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA); // 셸 기능은 STA 스레드에서만 안전하다.
        thread.Start();
        return done.Task;
    }

    [SupportedOSPlatform("windows")]
    private static void Send(string folder, nint owner)
    {
        if (IsTooBig(folder)) throw NotRecyclable();
        // 확인 창은 앱이 이미 띄웠다. WantNukeWarning을 켜면, 위에서 못 거른 이유로 휴지통에 못 넣을 때
        // Windows가 조용히 영구 삭제하지 않고 사용자에게 먼저 묻는다.
        const uint silent = 0x4, noConfirmation = 0x10, noConfirmMkdir = 0x200, noErrorUi = 0x400, wantNukeWarning = 0x4000,
            recycleOnDelete = 0x80000, addUndoRecord = 0x20000000;
        var itemId = typeof(IShellItem).GUID;
        SHCreateItemFromParsingName(folder, 0, in itemId, out var item);
        var operation = (IFileOperation)Activator.CreateInstance(
            Type.GetTypeFromCLSID(new Guid("3ad05575-8857-4850-9277-11b85bdb8e09"), throwOnError: true)!)!;
        var sink = new Sink();
        operation.SetOperationFlags(silent | noConfirmation | noConfirmMkdir | noErrorUi | wantNukeWarning | recycleOnDelete | addUndoRecord);
        if (owner != 0) operation.SetOwnerWindow(owner);
        operation.DeleteItem(item, sink);
        var result = operation.PerformOperations();
        if (sink.NotRecyclable)
            throw NotRecyclable();
        if (result < 0 || sink.Result < 0 || operation.GetAnyOperationsAborted() || Directory.Exists(folder))
            throw new FriendlyException("서버 폴더를 휴지통으로 보내지 못했습니다.",
                "서버 폴더나 그 안의 파일을 연 프로그램을 닫고 다시 시도하세요.",
                Marshal.GetExceptionForHR(result < 0 ? result : sink.Result));
    }

    private static FriendlyException NotRecyclable() => new("이 서버는 휴지통에 넣을 수 없어 삭제하지 않았습니다.",
        "휴지통 속성에서 최대 크기를 늘리거나 '파일을 휴지통에 버리지 않고 바로 제거' 설정을 끄세요. 완전히 지우려면 서버 폴더를 열어 직접 지우세요.");

    /// <summary>월드가 휴지통 최대 크기보다 크면 Windows는 영구 삭제를 권하므로 미리 거른다.</summary>
    [SupportedOSPlatform("windows")]
    private static bool IsTooBig(string folder)
    {
        var volume = new char[50]; // \\?\Volume{GUID}\ 는 항상 49자다.
        if (!GetVolumeNameForVolumeMountPoint(Path.GetPathRoot(folder)!, volume, volume.Length)) return false;
        var name = new string(volume);
        var id = name[name.IndexOf('{')..(name.IndexOf('}') + 1)];
        using var key = Registry.CurrentUser.OpenSubKey($@"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{id}");
        if (key?.GetValue("MaxCapacity") is not int capacityMb) return false;
        var all = new EnumerationOptions { RecurseSubdirectories = true, AttributesToSkip = 0 };
        return new DirectoryInfo(folder).EnumerateFiles("*", all).Sum(f => f.Length) > (uint)capacityMb * 1024L * 1024;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, EntryPoint = "GetVolumeNameForVolumeMountPointW")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetVolumeNameForVolumeMountPoint(string mountPoint, [Out] char[] name, int length);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    private static extern void SHCreateItemFromParsingName(string path, nint context, in Guid id, out IShellItem item);

    [ComVisible(true)]
    private sealed class Sink : IFileOperationProgressSink
    {
        private const uint RecycleIfPossible = 0x80;
        private const int Abort = unchecked((int)0x80004004);

        public bool NotRecyclable { get; private set; }
        public int Result { get; private set; }

        public int PreDeleteItem(uint flags, nint item)
        {
            if ((flags & RecycleIfPossible) != 0) return 0;
            NotRecyclable = true;
            return Abort;
        }

        public int PostDeleteItem(uint flags, nint item, int result, nint created)
        {
            if (result < 0) Result = result;
            return 0;
        }

        public int StartOperations() => 0;
        public int FinishOperations(int result) => 0;
        public int PreRenameItem(uint flags, nint item, nint name) => 0;
        public int PostRenameItem(uint flags, nint item, nint name, int result, nint created) => 0;
        public int PreMoveItem(uint flags, nint item, nint target, nint name) => 0;
        public int PostMoveItem(uint flags, nint item, nint target, nint name, int result, nint created) => 0;
        public int PreCopyItem(uint flags, nint item, nint target, nint name) => 0;
        public int PostCopyItem(uint flags, nint item, nint target, nint name, int result, nint created) => 0;
        public int PreNewItem(uint flags, nint target, nint name) => 0;
        public int PostNewItem(uint flags, nint target, nint name, nint template, uint attributes, int result, nint created) => 0;
        public int UpdateProgress(uint total, uint done) => 0;
        public int ResetTimer() => 0;
        public int PauseTimer() => 0;
        public int ResumeTimer() => 0;
    }

    [ComImport, Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItem;

    // COM은 메서드를 이름이 아니라 순서로 찾으므로 쓰지 않는 메서드도 shobjidl_core.h의 순서대로 둔다.
    [ComImport, Guid("947aab5f-0a5c-4c13-b4d6-4bf7836fc9f8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileOperation
    {
        void Advise(IFileOperationProgressSink sink, out uint cookie);
        void Unadvise(uint cookie);
        void SetOperationFlags(uint flags);
        void SetProgressMessage(nint message);
        void SetProgressDialog(nint dialog);
        void SetProperties(nint properties);
        void SetOwnerWindow(nint window);
        void ApplyPropertiesToItem(nint item);
        void ApplyPropertiesToItems(nint items);
        void RenameItem(nint item, nint name, nint sink);
        void RenameItems(nint items, nint name);
        void MoveItem(nint item, nint target, nint name, nint sink);
        void MoveItems(nint items, nint target);
        void CopyItem(nint item, nint target, nint name, nint sink);
        void CopyItems(nint items, nint target);
        void DeleteItem(IShellItem item, IFileOperationProgressSink sink);
        void DeleteItems(nint items);
        void NewItem(nint target, uint attributes, nint name, nint template, nint sink);
        [PreserveSig] int PerformOperations();
        [return: MarshalAs(UnmanagedType.Bool)] bool GetAnyOperationsAborted();
    }

    [ComImport, Guid("04b0f1a7-9490-44bc-96e1-4296a31252e2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileOperationProgressSink
    {
        [PreserveSig] int StartOperations();
        [PreserveSig] int FinishOperations(int result);
        [PreserveSig] int PreRenameItem(uint flags, nint item, nint name);
        [PreserveSig] int PostRenameItem(uint flags, nint item, nint name, int result, nint created);
        [PreserveSig] int PreMoveItem(uint flags, nint item, nint target, nint name);
        [PreserveSig] int PostMoveItem(uint flags, nint item, nint target, nint name, int result, nint created);
        [PreserveSig] int PreCopyItem(uint flags, nint item, nint target, nint name);
        [PreserveSig] int PostCopyItem(uint flags, nint item, nint target, nint name, int result, nint created);
        [PreserveSig] int PreDeleteItem(uint flags, nint item);
        [PreserveSig] int PostDeleteItem(uint flags, nint item, int result, nint created);
        [PreserveSig] int PreNewItem(uint flags, nint target, nint name);
        [PreserveSig] int PostNewItem(uint flags, nint target, nint name, nint template, uint attributes, int result, nint created);
        [PreserveSig] int UpdateProgress(uint total, uint done);
        [PreserveSig] int ResetTimer();
        [PreserveSig] int PauseTimer();
        [PreserveSig] int ResumeTimer();
    }
}
