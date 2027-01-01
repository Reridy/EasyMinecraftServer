//! 업데이트를 받을 때 쓰는 GitHub 읽기 전용 키. Windows 자격 증명 관리자에 보관한다.

use crate::{Result, paths::Paths};

#[cfg(windows)]
mod platform {
    use windows::Win32::Security::Credentials::*;
    use windows_core::{HSTRING, PWSTR};

    use super::*;
    use crate::Friendly;

    // 시험용 위치를 쓸 때 실제 키를 건드리지 않게 이름을 나눈다.
    fn target(paths: &Paths) -> HSTRING {
        HSTRING::from(format!("EasyMinecraftServer/github/{}", paths.root.display()))
    }

    pub fn read(paths: &Paths) -> Option<String> {
        let mut found = std::ptr::null_mut();
        unsafe {
            CredReadW(&target(paths), CRED_TYPE_GENERIC, None, &mut found).ok()?;
            let blob = std::slice::from_raw_parts((*found).CredentialBlob, (*found).CredentialBlobSize as usize);
            let key = String::from_utf8(blob.to_vec()).ok();
            CredFree(found.cast());
            key
        }
    }

    pub fn save(paths: &Paths, key: &str) -> Result<()> {
        let (target, mut blob) = (target(paths), key.as_bytes().to_vec());
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_ptr().cast_mut()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&credential, 0) }.map_err(Friendly::unexpected)
    }

    #[cfg(test)]
    pub fn forget(paths: &Paths) {
        let _ = unsafe { CredDeleteW(&target(paths), CRED_TYPE_GENERIC, None) };
    }
}

/// Windows가 아닌 곳은 개발과 시험에만 쓴다.
#[cfg(not(windows))]
mod platform {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::*;

    pub fn read(paths: &Paths) -> Option<String> {
        fs::read_to_string(paths.root.join("github.key")).ok()
    }

    pub fn save(paths: &Paths, key: &str) -> Result<()> {
        let file = paths.root.join("github.key");
        fs::create_dir_all(&paths.root)?;
        fs::write(&file, key)?;
        Ok(fs::set_permissions(file, fs::Permissions::from_mode(0o600))?)
    }

    #[cfg(test)]
    pub fn forget(paths: &Paths) {
        let _ = fs::remove_file(paths.root.join("github.key"));
    }
}

pub use platform::{read, save};

#[cfg(test)]
mod tests {
    use super::{platform::forget, *};

    #[test]
    fn key_is_remembered_and_forgotten() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path());
        assert_eq!(read(&paths), None);
        save(&paths, "github_pat_x").unwrap();
        assert_eq!(read(&paths).as_deref(), Some("github_pat_x"));
        forget(&paths);
        assert_eq!(read(&paths), None);
    }
}
