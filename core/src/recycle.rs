//! 폴더나 파일을 Windows 휴지통으로 보낸다. 휴지통에 넣을 수 없으면 영구 삭제하지 않고 멈춘다.

use std::path::Path;

use crate::{Friendly, Result};

/// `owner`는 Windows가 직접 물어볼 때 그 창이 뒤에 숨지 않도록 할 앱 창의 핸들(없으면 0).
pub async fn send(folder: &Path, owner: isize) -> Result<()> {
    let folder = folder.to_owned();
    // 셸 기능은 STA로 준비한 전용 스레드에서만 안전하다.
    let (done, result) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || done.send(platform::send(&folder, owner)));
    result.await.map_err(Friendly::unexpected)?
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn send(_: &Path, _: isize) -> Result<()> {
        Err(Friendly::new("휴지통으로 보내기는 Windows에서만 됩니다.", "서버 폴더를 열어 직접 지우세요."))
    }
}

#[cfg(windows)]
mod platform {
    use std::{
        fs, io,
        path::Component,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicI32, Ordering::SeqCst},
        },
    };

    use windows::Win32::{
        Foundation::{E_ABORT, HWND},
        Storage::FileSystem::GetVolumeNameForVolumeMountPointW,
        System::{
            Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        },
        UI::Shell::*,
    };
    use windows_core::{HRESULT, HSTRING, PCWSTR, Ref, implement};

    use super::*;

    pub fn send(folder: &Path, owner: isize) -> Result<()> {
        if is_too_big(folder) {
            return Err(not_recyclable());
        }
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(failed)?;
            let result = delete(folder, owner);
            CoUninitialize();
            result
        }
    }

    unsafe fn delete(folder: &Path, owner: isize) -> Result<()> {
        let blocked = Arc::new(AtomicBool::new(false));
        let error = Arc::new(AtomicI32::new(0));
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(folder), None).map_err(failed)?;
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(failed)?;
            // 확인 창은 앱이 이미 띄웠다. WANTNUKEWARNING을 켜면, 위에서 못 거른 이유로 휴지통에 못 넣을 때
            // Windows가 조용히 영구 삭제하지 않고 사용자에게 먼저 묻는다.
            let flags = FOF_SILENT
                | FOF_NOCONFIRMATION
                | FOF_NOCONFIRMMKDIR
                | FOF_NOERRORUI
                | FOF_WANTNUKEWARNING
                | FOFX_RECYCLEONDELETE
                | FOFX_ADDUNDORECORD;
            operation.SetOperationFlags(flags).map_err(failed)?;
            if owner != 0 {
                operation.SetOwnerWindow(HWND(owner as _)).map_err(failed)?;
            }
            let sink: IFileOperationProgressSink = Sink { blocked: blocked.clone(), error: error.clone() }.into();
            operation.DeleteItem(&item, &sink).map_err(failed)?;
            let result = operation.PerformOperations();
            if blocked.load(SeqCst) {
                return Err(not_recyclable());
            }
            result.map_err(failed)?;
            HRESULT(error.load(SeqCst)).ok().map_err(failed)?;
            if operation.GetAnyOperationsAborted().is_ok_and(|a| a.as_bool()) || folder.exists() {
                return Err(failed(()));
            }
        }
        Ok(())
    }

    fn failed<E>(_: E) -> Friendly {
        Friendly::new(
            "서버 폴더를 휴지통으로 보내지 못했습니다.",
            "서버 폴더나 그 안의 파일을 연 프로그램을 닫고 다시 시도하세요.",
        )
    }

    fn not_recyclable() -> Friendly {
        Friendly::new(
            "이 서버는 휴지통에 넣을 수 없어 삭제하지 않았습니다.",
            "휴지통 속성에서 최대 크기를 늘리거나 '파일을 휴지통에 버리지 않고 바로 제거' 설정을 끄세요. 완전히 지우려면 서버 폴더를 열어 직접 지우세요.",
        )
    }

    /// 월드가 휴지통 최대 크기보다 크면 Windows는 영구 삭제를 권하므로 미리 거른다.
    fn is_too_big(folder: &Path) -> bool {
        let Some(limit_mb) = recycle_limit_mb(folder) else { return false };
        size(folder).is_ok_and(|bytes| bytes > u64::from(limit_mb) << 20)
    }

    fn recycle_limit_mb(folder: &Path) -> Option<u32> {
        let Some(Component::Prefix(drive)) = folder.components().next() else { return None };
        let root = HSTRING::from(format!("{}\\", drive.as_os_str().to_str()?));
        let mut volume = [0u16; 50]; // \\?\Volume{GUID}\ 는 항상 49자다.
        unsafe { GetVolumeNameForVolumeMountPointW(&root, &mut volume) }.ok()?;
        let volume = String::from_utf16_lossy(&volume);
        let id = &volume[volume.find('{')?..=volume.find('}')?];
        let key = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{id}");
        let (mut value, mut length) = (0u32, 4u32);
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key),
                &HSTRING::from("MaxCapacity"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut length),
            )
        }
        .ok()
        .ok()?;
        Some(value)
    }

    fn size(folder: &Path) -> io::Result<u64> {
        let data = fs::metadata(folder)?;
        if data.is_file() {
            return Ok(data.len());
        }
        let mut total = 0;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            total += if kind.is_dir() { size(&entry.path())? } else { entry.metadata()?.len() };
        }
        Ok(total)
    }

    #[implement(IFileOperationProgressSink)]
    struct Sink {
        blocked: Arc<AtomicBool>,
        error: Arc<AtomicI32>,
    }

    type Item<'a> = Ref<'a, IShellItem>;
    type Done = windows_core::Result<()>;

    #[rustfmt::skip]
    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Item) -> Done {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 {
                return Ok(());
            }
            self.blocked.store(true, SeqCst);
            Err(E_ABORT.into())
        }
        fn PostDeleteItem(&self, _: u32, _: Item, result: HRESULT, _: Item) -> Done {
            if result.is_err() {
                self.error.store(result.0, SeqCst);
            }
            Ok(())
        }
        fn StartOperations(&self) -> Done { Ok(()) }
        fn FinishOperations(&self, _: HRESULT) -> Done { Ok(()) }
        fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> Done { Ok(()) }
        fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Done { Ok(()) }
        fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Done { Ok(()) }
        fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Done { Ok(()) }
        fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Done { Ok(()) }
        fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Done { Ok(()) }
        fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Done { Ok(()) }
        fn PostNewItem(&self, _: u32, _: Item, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Item) -> Done { Ok(()) }
        fn UpdateProgress(&self, _: u32, _: u32) -> Done { Ok(()) }
        fn ResetTimer(&self) -> Done { Ok(()) }
        fn PauseTimer(&self) -> Done { Ok(()) }
        fn ResumeTimer(&self) -> Done { Ok(()) }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::{fs, path::PathBuf, process::Command};

    use super::*;

    fn world(root: &Path) -> PathBuf {
        let folder = root.join(format!("recycle-{}", crate::java::random_hex(8)));
        fs::create_dir_all(folder.join("world")).unwrap();
        fs::write(folder.join("world/r.0.0.mca"), "original").unwrap();
        folder
    }

    fn powershell(script: &str) -> String {
        let out = Command::new("powershell").args(["-NoProfile", "-Command", script]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[tokio::test]
    async fn recycled_folder_can_be_found_in_the_bin() {
        let temp = tempfile::tempdir().unwrap();
        let folder = world(temp.path());
        send(&folder, 0).await.unwrap();
        assert!(!folder.exists());
        let name = folder.file_name().unwrap().display();
        let found = powershell(&format!(
            "$i = (New-Object -ComObject Shell.Application).Namespace(10).Items() | ? Name -eq '{name}'; Get-Content (Join-Path $i.Path 'world\\r.0.0.mca')"
        ));
        assert_eq!(found, "original");
    }

    #[tokio::test]
    async fn folder_in_use_is_kept() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        let folder = world(temp.path());
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(folder.join("world/r.0.0.mca")).unwrap();
        assert!(send(&folder, 0).await.is_err());
        drop(held);
        assert_eq!(fs::read_to_string(folder.join("world/r.0.0.mca")).unwrap(), "original");
    }

    /// 휴지통 설정을 바꾸는 시험이라 CI의 일회용 PC에서만 `--ignored`로 따로 돌린다.
    #[tokio::test]
    #[ignore]
    async fn folder_is_kept_when_the_bin_cannot_take_it() {
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        for setting in ["NukeOnDelete", "MaxCapacity"] {
            let temp = tempfile::tempdir().unwrap();
            let folder = world(temp.path());
            fs::write(folder.join("big.bin"), vec![0; 5_000_000]).unwrap();
            let file = temp.path().join("backup.zip");
            fs::write(&file, vec![0; 5_000_000]).unwrap();
            let drive = &temp.path().to_str().unwrap()[..2];
            let key = format!(
                "$v = (mountvol {drive}\\ /L).Trim(); $id = $v.Substring($v.IndexOf('{{'), 38); $k = \"HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\$id\"; "
            );
            powershell(&format!("{key} New-Item $k -Force; Set-ItemProperty $k {setting} 1 -Type DWord"));
            let result = send(&folder, 0).await;
            let file_result = send(&file, 0).await;
            powershell(&format!("{key} Remove-ItemProperty $k {setting}"));
            assert!(result.is_err(), "{setting}");
            assert!(file_result.is_err() && file.exists(), "{setting}");
            assert_eq!(fs::read_to_string(folder.join("world/r.0.0.mca")).unwrap(), "original", "{setting}");
        }
    }
}
