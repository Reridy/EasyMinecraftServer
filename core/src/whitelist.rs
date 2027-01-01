use std::path::Path;

use serde::Deserialize;

/// 콘솔 명령에 그대로 들어가므로 이 검사를 통과한 이름만 쓴다.
pub fn is_valid_nickname(name: &str) -> bool {
    (3..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 서버를 켜기 전이라 아직 없거나 손으로 고치다 형식이 깨졌으면 빈 목록.
pub fn read(server_folder: &Path) -> Vec<String> {
    #[derive(Deserialize)]
    struct Entry {
        name: String,
    }
    crate::live_file::read(&server_folder.join("whitelist.json"), |text| serde_json::from_str::<Vec<Entry>>(text).ok())
        .map(|entries| entries.into_iter().map(|e| e.name).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nickname_cannot_carry_a_command() {
        assert!(is_valid_nickname("Steve_01"));
        for bad in ["ab", "스티브", "a\nstop", "Steve\n", "name stop", "abcdefghijklmnopq"] {
            assert!(!is_valid_nickname(bad), "{bad:?}");
        }
    }

    #[test]
    fn half_written_list_is_read_again() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("whitelist.json");
        std::fs::write(&file, r#"[{"name":"Ste"#).unwrap();
        let writer = std::thread::spawn({
            let file = file.clone();
            move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                std::fs::write(file, r#"[{"name":"Steve","uuid":"x"}]"#).unwrap();
            }
        });
        assert_eq!(read(temp.path()), ["Steve"]);
        writer.join().unwrap();
    }
}
