//! 백업으로 되돌린다. 도중에 실패하면 원래대로 돌리고, 앱이나 PC가 꺼졌으면 다음에 이어서 끝낸다.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    Friendly, Result,
    backup::{self, MANIFEST, Manifest, RESTORE_DIR, is_inside, is_left_alone, same},
    download::TempPath,
    live_file, paper,
    store::{self, ServerInfo},
};

const JOURNAL: &str = "journal.json";

/// 이 파일이 있으면 폴더를 바꾸는 중이었다.
#[derive(Serialize, Deserialize)]
struct Journal {
    /// 원래대로 돌리는 중.
    undo: bool,
    entries: Vec<Entry>,
    memory_mb: Option<u32>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    /// 백업에서 온 것이 들어갈 자리인지. 아니면 지금 것을 치우기만 한다.
    new: bool,
}

/// 서버를 끄기 전에 알 수 있는 문제를 먼저 알린다.
pub fn check(info: &ServerInfo, backup: &Manifest, everything: bool) -> Result<()> {
    let newer = match (paper::parse_version(&backup.version), paper::parse_version(&info.version)) {
        (Some(from), Some(to)) => from > to,
        _ => backup.version != info.version,
    };
    if newer {
        return Err(Friendly::new(
            format!("이 백업은 마인크래프트 {}에서 만들어 {} 서버로 되돌릴 수 없습니다.", backup.version, info.version),
            "월드는 낮은 버전으로 내릴 수 없습니다. 다른 백업을 고르세요.",
        ));
    }
    if backup.worlds.is_empty() {
        return Err(Friendly::new("이 백업에는 월드가 없습니다.", "다른 백업을 고르세요."));
    }
    let level = backup::level_name(&info.folder)?;
    if !everything && !backup.worlds.iter().any(|w| same(w, &level)) {
        return Err(Friendly::new(
            format!("지금 서버는 '{level}' 월드를 쓰는데, 백업에는 '{}' 월드가 있습니다.", backup.worlds[0]),
            "'설정과 플러그인도 되돌리기'를 선택하면 그때 쓰던 월드로 돌아갑니다.",
        ));
    }
    Ok(())
}

/// 꺼져 있는 서버를 되돌린다.
pub fn restore(
    info: &ServerInfo,
    zip: &Path,
    backup: &Manifest,
    everything: bool,
    progress: &dyn Fn(f64),
    cancel: &CancellationToken,
) -> Result<()> {
    let folder = &info.folder;
    recover(folder)?;
    let dir = folder.join(RESTORE_DIR);
    fs::create_dir(&dir)?;
    let staging = TempPath(dir);
    let new = staging.0.join("new");
    fs::create_dir(&new)?;
    extract(zip, backup, everything, &new, progress, cancel)?;
    if everything {
        for path in backup.skipped.iter().filter(|p| is_safe(p)) {
            // 백업에 못 담은 파일은 지금 것을 그대로 둔다.
            let (from, to) = (folder.join(path), new.join(path));
            if from.is_file() && !to.exists() {
                fs::create_dir_all(to.parent().expect("new 안"))?;
                fs::copy(from, to)?;
            }
        }
    }

    let mut paths = if everything {
        [tops(&new)?, tops(folder)?].concat()
    } else {
        [backup.worlds.clone(), backup::worlds(folder)?].concat()
    };
    let mut seen: Vec<String> = vec![];
    paths.retain(|p| {
        let first = !seen.iter().any(|s| same(s, p));
        seen.push(p.clone());
        first
    });
    let entries =
        backup::outermost(paths).into_iter().map(|path| Entry { new: new.join(&path).exists(), path }).collect();
    write_journal(folder, &Journal { undo: false, entries, memory_mb: everything.then_some(backup.memory_mb) })?;
    std::mem::forget(staging); // 여기서부터는 기록을 보고 recover가 마무리하거나 되돌린다.
    match finish(folder)? {
        None => Ok(()),
        Some(problem) => Err(Friendly::new(
            format!("월드 폴더를 바꾸지 못해 되돌리기 전 그대로 두었습니다: {problem}"),
            "서버 폴더나 그 안의 파일을 연 프로그램을 닫고 다시 시도하세요.",
        )),
    }
}

/// 중간에 끊긴 되돌리기가 있으면 마무리한다. 마무리한 것이 있으면 true.
pub fn recover(folder: &Path) -> Result<bool> {
    let dir = folder.join(RESTORE_DIR);
    if !dir.exists() {
        return Ok(false);
    }
    if !dir.join(JOURNAL).exists() {
        let _ = fs::remove_dir_all(dir); // 아직 아무것도 바꾸지 않았거나 이미 끝난 것
        return Ok(false);
    }
    finish(folder).map(|_| true)
}

/// 바꾸지 못해 원래대로 돌렸으면 그 이유를 돌려준다. 오류면 서버 폴더가 아직 온전하지 않다.
fn finish(folder: &Path) -> Result<Option<io::Error>> {
    let stuck = |e: io::Error| {
        Friendly::new(
            format!("되돌리기를 마무리하지 못했습니다: {e}"),
            format!(
                "서버 폴더를 연 프로그램을 닫고 서버를 다시 시작하면 이어서 합니다. 그때까지 서버 폴더의 {RESTORE_DIR} 폴더를 지우지 마세요."
            ),
        )
    };
    let dir = folder.join(RESTORE_DIR);
    let text = live_file::read(&dir.join(JOURNAL), |t| Some(t.to_owned())).map_err(stuck)?;
    let mut journal: Journal = serde_json::from_str(&text)?;
    let mut problem = None;
    if !journal.undo
        && let Err(e) = apply(folder, &journal.entries)
    {
        problem = Some(e);
        journal.undo = true;
        write_journal(folder, &journal).map_err(stuck)?;
    }
    if journal.undo {
        undo(folder, &journal.entries).map_err(stuck)?;
    } else if let Some(memory_mb) = journal.memory_mb
        && let Some(info) = store::load(folder.to_owned())
    {
        store::save(&ServerInfo { memory_mb, ..info })?;
    }
    // 기록을 먼저 지워야, 옛 월드를 지우다 꺼져도 다시 되돌리지 않는다.
    live_file::retry(|| fs::remove_file(dir.join(JOURNAL))).map_err(stuck)?;
    let _ = fs::remove_dir_all(dir);
    Ok(problem)
}

/// 어디에서 끊겼든 다시 부르면 이어서 한다.
fn apply(folder: &Path, entries: &[Entry]) -> io::Result<()> {
    for entry in entries {
        let [here, new, old] = places(folder, entry);
        if if entry.new { !new.exists() } else { old.exists() } {
            continue; // 이미 바꿨다.
        }
        if here.exists() {
            rename(&here, &old)?;
        }
        if entry.new {
            rename(&new, &here)?;
        }
    }
    Ok(())
}

fn undo(folder: &Path, entries: &[Entry]) -> io::Result<()> {
    for entry in entries.iter().rev() {
        let [here, new, old] = places(folder, entry);
        if entry.new && !new.exists() && here.exists() {
            rename(&here, &new)?;
        }
        if old.exists() {
            rename(&old, &here)?;
        }
    }
    Ok(())
}

fn places(folder: &Path, entry: &Entry) -> [std::path::PathBuf; 3] {
    let dir = folder.join(RESTORE_DIR);
    [folder.join(&entry.path), dir.join("new").join(&entry.path), dir.join("old").join(&entry.path)]
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    if to.exists() {
        return Err(io::Error::other(format!("{}이(가) 이미 있습니다", to.display())));
    }
    fs::create_dir_all(to.parent().expect("서버 폴더 안"))?;
    live_file::retry(|| fs::rename(from, to))
}

fn write_journal(folder: &Path, journal: &Journal) -> io::Result<()> {
    let path = folder.join(RESTORE_DIR).join(JOURNAL);
    let temp = path.with_extension("tmp");
    let mut file = File::create(&temp)?;
    file.write_all(&serde_json::to_vec(journal)?)?;
    file.sync_all()?;
    drop(file);
    live_file::retry(|| fs::rename(&temp, &path))
}

/// 백업에 담는 맨 위 항목.
fn tops(folder: &Path) -> Result<Vec<String>> {
    let mut found = vec![];
    for entry in fs::read_dir(folder)? {
        let name = entry?.file_name().into_string().map_err(|n| Friendly::unexpected(n.display()))?;
        if !is_left_alone(&name) {
            found.push(name);
        }
    }
    Ok(found)
}

fn extract(
    zip: &Path,
    backup: &Manifest,
    everything: bool,
    to: &Path,
    progress: &dyn Fn(f64),
    cancel: &CancellationToken,
) -> Result<()> {
    let mut zip = backup::open(zip)?;
    let mut done = 0;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(backup::damaged)?;
        let name = entry.name().map_err(backup::damaged)?.into_owned();
        let path = name.trim_end_matches('/');
        if !is_safe(path) {
            return Err(backup::damaged(format!("서버 폴더 밖을 가리키는 경로 {name}")));
        }
        let wanted = everything || backup.worlds.iter().any(|w| is_inside(path, w));
        if path == MANIFEST || is_left_alone(path.split('/').next().unwrap_or_default()) || !wanted {
            continue;
        }
        let target = to.join(path);
        if entry.is_dir() {
            fs::create_dir_all(target)?;
            continue;
        }
        fs::create_dir_all(target.parent().expect("new 안"))?;
        let mut file = File::create_new(target)?;
        backup::pump(&mut entry, &mut file, cancel, &mut |n| {
            done += n;
            progress(done as f64 / backup.bytes.max(1) as f64);
        })?;
        file.sync_all()?;
    }
    Ok(())
}

fn is_safe(path: &str) -> bool {
    !path.contains(['\\', ':', '\0']) && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

#[cfg(test)]
mod tests {
    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::backup::{
        Backup, Reason,
        tests::{FILES, back_up, server},
    };

    struct Setup {
        _temp: tempfile::TempDir,
        info: ServerInfo,
        dir: std::path::PathBuf,
        made: Backup,
    }

    /// 백업한 뒤 월드, 설정, 플러그인을 모두 바꾼 서버.
    fn setup() -> Setup {
        let temp = tempfile::tempdir().unwrap();
        let (mut info, dir) = (server(temp.path(), &FILES), temp.path().join("backups"));
        let made = back_up(&info, &dir, Reason::Manual).unwrap();
        for (path, text) in [
            ("world/region/r.0.0.mca", "broken"),
            ("world/region/r.9.9.mca", "later"),
            ("world_the_end/level.dat", "later"),
            ("whitelist.json", "[friend]"),
            ("plugins/b.jar", "later"),
            ("paper.jar", "newer program"),
        ] {
            fs::create_dir_all(info.folder.join(path).parent().unwrap()).unwrap();
            fs::write(info.folder.join(path), text).unwrap();
        }
        info.memory_mb = 4096;
        store::save(&info).unwrap();
        Setup { _temp: temp, info, dir, made }
    }

    impl Setup {
        fn restore(&self, everything: bool) -> Result<()> {
            check(&self.info, &self.made.manifest, everything)?;
            let (zip, cancel) = (self.dir.join(&self.made.file), CancellationToken::new());
            restore(&self.info, &zip, &self.made.manifest, everything, &|_| {}, &cancel)
        }
        fn read(&self, path: &str) -> Option<String> {
            fs::read_to_string(self.info.folder.join(path)).ok()
        }
        fn assert_world(&self, restored: bool) {
            let expected = if restored { ("gold", None) } else { ("broken", Some("later")) };
            assert_eq!(self.read("world/region/r.0.0.mca").as_deref(), Some(expected.0));
            assert_eq!(self.read("world/region/r.9.9.mca").as_deref(), expected.1);
            assert_eq!(self.read("world_the_end/level.dat").as_deref(), expected.1);
            assert!(!self.info.folder.join(RESTORE_DIR).exists());
        }
    }

    #[test]
    fn world_only_keeps_settings() {
        let s = setup();
        s.restore(false).unwrap();
        s.assert_world(true);
        assert_eq!(s.read("whitelist.json").as_deref(), Some("[friend]"));
        assert_eq!(s.read("plugins/b.jar").as_deref(), Some("later"));
        assert_eq!(store::load(s.info.folder.clone()).unwrap().memory_mb, 4096);
    }

    #[test]
    fn everything_keeps_the_program() {
        let s = setup();
        s.restore(true).unwrap();
        s.assert_world(true);
        assert_eq!(s.read("whitelist.json").as_deref(), Some("[]"));
        assert_eq!((s.read("plugins/a.jar").as_deref(), s.read("plugins/b.jar")), (Some("plugin"), None));
        assert_eq!(s.read("paper.jar").as_deref(), Some("newer program"));
        assert_eq!(s.read("logs/latest.log").as_deref(), Some("log"));
        assert_eq!(store::load(s.info.folder.clone()).unwrap().memory_mb, 2048);
    }

    #[test]
    fn files_missing_from_the_backup_are_kept() {
        let mut s = setup();
        s.made.manifest.skipped = vec!["plugins/b.jar".into()];
        s.restore(true).unwrap();
        assert_eq!(s.read("plugins/b.jar").as_deref(), Some("later"));
    }

    /// 폴더를 하나 옮길 때마다 앱이 꺼진 것처럼 멈춘 뒤 다시 켠다.
    #[test]
    fn interrupted_restore_is_finished_or_undone() {
        for back in [false, true] {
            for steps in 0..8 {
                let s = setup();
                let (folder, new) = (&s.info.folder, s.info.folder.join(RESTORE_DIR).join("new"));
                fs::create_dir_all(&new).unwrap();
                let (zip, cancel) = (s.dir.join(&s.made.file), CancellationToken::new());
                extract(&zip, &s.made.manifest, false, &new, &|_| {}, &cancel).unwrap();
                let entry = |(path, new): (&str, bool)| Entry { path: path.into(), new };
                let entries: Vec<_> =
                    [("world", true), ("world_nether", true), ("world_the_end", false)].map(entry).into();
                let mut moves = vec![];
                for e in &entries {
                    let [here, new, old] = places(folder, e);
                    moves.push((here.clone(), old));
                    if e.new {
                        moves.push((new, here));
                    }
                }
                for (from, to) in moves.iter().take(steps) {
                    rename(from, to).unwrap();
                }
                write_journal(folder, &Journal { undo: back, entries, memory_mb: None }).unwrap();
                assert!(recover(folder).unwrap());
                s.assert_world(!back);
                assert!(!recover(folder).unwrap());
            }
        }
    }

    #[test]
    fn unfinished_extraction_is_thrown_away() {
        let s = setup();
        fs::create_dir_all(s.info.folder.join(RESTORE_DIR).join("new/world")).unwrap();
        recover(&s.info.folder).unwrap();
        s.assert_world(false);
    }

    #[test]
    fn failed_swap_is_undone() {
        let s = setup();
        let zip = s.dir.join(&s.made.file);
        // 두 번째로 옮길 월드 자리에 옮길 수 없는 것이 있게 한다.
        let new = s.info.folder.join(RESTORE_DIR).join("new");
        fs::create_dir_all(&new).unwrap();
        extract(&zip, &s.made.manifest, false, &new, &|_| {}, &CancellationToken::new()).unwrap();
        fs::create_dir_all(s.info.folder.join(RESTORE_DIR).join("old/world_nether/blocked")).unwrap();
        let entry = |path: &str| Entry { path: path.into(), new: true };
        let entries = vec![entry("world"), entry("world_nether")];
        assert!(apply(&s.info.folder, &entries).is_err());
        assert_eq!(s.read("world/region/r.0.0.mca").as_deref(), Some("gold"));
        fs::remove_dir_all(s.info.folder.join(RESTORE_DIR).join("old/world_nether")).unwrap();
        undo(&s.info.folder, &entries).unwrap();
        assert_eq!(s.read("world/region/r.0.0.mca").as_deref(), Some("broken"));
        assert_eq!(s.read("world_nether/level.dat").as_deref(), Some("nether"));
    }

    #[cfg(windows)]
    #[test]
    fn open_file_keeps_the_old_world() {
        use std::os::windows::fs::OpenOptionsExt;
        let s = setup();
        let path = s.info.folder.join("world_nether/level.dat");
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap();
        let e = s.restore(false).unwrap_err();
        assert!(e.cause.contains("그대로"), "{e}");
        drop(held);
        s.assert_world(false);
    }

    #[test]
    fn damaged_or_hostile_backup_changes_nothing() {
        let mut s = setup();
        let zip = s.dir.join(&s.made.file);
        let mut bytes = fs::read(&zip).unwrap();
        let at = bytes.windows(4).position(|w| w == b"gold").unwrap();
        bytes[at] = b'X';
        fs::write(&zip, bytes).unwrap();
        assert!(s.restore(false).unwrap_err().cause.contains("손상"));
        s.assert_world(false);

        for name in ["../evil", "world/../../evil", "C:evil", "/evil", "world\\..\\evil"] {
            s.made.file = "evil.zip".into();
            let mut writer = ZipWriter::new(File::create(s.dir.join("evil.zip")).unwrap());
            writer.start_file(name, SimpleFileOptions::default()).unwrap();
            writer.finish().unwrap();
            assert!(s.restore(true).is_err(), "{name}");
            s.assert_world(false);
        }
    }

    #[test]
    fn impossible_restores_are_refused_first() {
        let mut s = setup();
        s.made.manifest.version = "26.5".into();
        assert!(s.restore(false).unwrap_err().cause.contains("26.5"));
        s.made.manifest.version = "1.21.11".into();
        fs::write(s.info.folder.join("server.properties"), "level-name=other\n").unwrap();
        assert!(s.restore(false).unwrap_err().cause.contains("other"));
        s.restore(true).unwrap();
        s.assert_world(true);
    }
}
