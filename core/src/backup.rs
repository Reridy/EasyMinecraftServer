//! 서버 폴더를 zip 하나로 백업한다. 켜진 서버의 저장을 멈추고 다시 켜는 일은 controller가 맡는다.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::{
    Friendly, Result,
    download::TempPath,
    java::random_hex,
    live_file, properties,
    store::{self, ServerInfo},
};

pub const KEEP_AUTO: usize = 10;
/// zip 안에서 백업 자체를 설명하는 파일.
pub const MANIFEST: &str = "easyserver-backup.json";
/// 되돌리는 동안만 서버 폴더 안에 있는 폴더.
pub const RESTORE_DIR: &str = ".easyserver-restore";
/// 다시 받을 수 있거나 되돌리면 안 되어, 담지도 되돌리지도 않는 것.
const LEFT_ALONE: [&str; 8] =
    [store::JAR_NAME, "libraries", "versions", "cache", "logs", store::INFO, MANIFEST, RESTORE_DIR];
/// 이보다 큰 파일은 메모리에 통째로 올리지 않는다.
const SMALL: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Manual,
    Auto,
    BeforeRestore,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    /// 1970년부터의 밀리초.
    pub time: i64,
    pub name: String,
    pub reason: Reason,
    pub version: String,
    pub memory_mb: u32,
    /// 서버 폴더에서 본 월드 폴더의 위치.
    pub worlds: Vec<String>,
    /// 압축을 푼 크기.
    pub bytes: u64,
    /// 서버가 잠가서 담지 못한 플러그인 파일.
    #[serde(default)]
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub file: String,
    pub size: u64,
    #[serde(flatten)]
    pub manifest: Manifest,
}

pub struct Job<'a> {
    pub info: &'a ServerInfo,
    /// 이 서버의 백업을 모아 두는 폴더.
    pub dir: &'a Path,
    pub name: &'a str,
    pub reason: Reason,
    /// 켜진 서버면 서버가 잠근 플러그인 파일은 빼고 담는다.
    pub live: bool,
    pub progress: &'a dyn Fn(f64),
    pub cancel: &'a CancellationToken,
}

/// 다 썼지만 아직 확인하지 않은 백업. 확인하지 않고 버리면 파일도 지워진다.
pub struct Copied {
    part: TempPath,
    dir: PathBuf,
    manifest: Manifest,
}

type Stamp = (u64, SystemTime);

#[derive(Default)]
struct Scan {
    folders: Vec<String>,
    files: Vec<(String, u64)>,
}

impl Scan {
    fn bytes(&self) -> u64 {
        self.files.iter().map(|(_, size)| size).sum()
    }
}

enum Attempt {
    Done(Manifest),
    /// 지형 파일이 복사하는 동안 바뀌었다.
    Changed,
}

/// Windows는 폴더 이름의 대소문자를 구별하지 않는다.
pub(crate) fn same(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.to_lowercase() == b.to_lowercase() } else { a == b }
}

pub(crate) fn is_inside(path: &str, folder: &str) -> bool {
    let parts = |p: &str| p.split('/').map(str::to_owned).collect::<Vec<_>>();
    let (path, folder) = (parts(path), parts(folder));
    path.len() >= folder.len() && folder.iter().zip(&path).all(|(a, b)| same(a, b))
}

pub(crate) fn is_left_alone(top: &str) -> bool {
    LEFT_ALONE.iter().any(|n| n.eq_ignore_ascii_case(top))
}

pub(crate) fn cancelled() -> Friendly {
    Friendly::new("백업이나 되돌리기를 취소했습니다.", "만들던 파일은 지웠습니다. 필요하면 다시 시도하세요.")
}

// ── 월드 찾기 ──

/// server.properties의 level-name이 가리키는 폴더.
pub(crate) fn level_name(folder: &Path) -> Result<String> {
    let text = live_file::read_text(&folder.join("server.properties"))?;
    let name = properties::get(&text, "level-name").map(properties::unescape).unwrap_or_default().replace('\\', "/");
    let outside = name.starts_with('/') || name.contains(':') || name.split('/').any(|p| p == "..");
    let parts: Vec<_> = name.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if outside || (parts.is_empty() && !name.trim().is_empty()) {
        return Err(Friendly::new(
            format!("월드 폴더(level-name={name})가 서버 폴더 안의 폴더가 아니어서 백업하거나 되돌릴 수 없습니다."),
            "월드를 서버 폴더 안으로 옮기고 server.properties의 level-name을 고치세요.",
        ));
    }
    Ok(if parts.is_empty() { "world".into() } else { parts.join("/") })
}

/// 지금 있는 월드 폴더. level-name이 가리키는 것이 있으면 맨 앞에 둔다.
pub(crate) fn worlds(folder: &Path) -> Result<Vec<String>> {
    let level = level_name(folder)?;
    let parent = level.rsplit_once('/').map_or("", |(parent, _)| parent);
    let mut found: Vec<String> = vec![];
    for place in ["", parent] {
        let Ok(entries) = fs::read_dir(folder.join(place)) else { continue };
        for entry in entries {
            let name = text(&entry?.path())?;
            let path = if place.is_empty() { name } else { format!("{place}/{name}") };
            // 저장하는 순간에는 level.dat이 잠깐 없고 level.dat_old만 있을 수 있다.
            let here = folder.join(&path);
            let is_world = ["level.dat", "level.dat_old"].iter().any(|f| here.join(f).is_file());
            let is_level = same(&path, &level) && here.is_dir();
            if (is_world || is_level) && !is_left_alone(&path) && !found.iter().any(|f| same(f, &path)) {
                found.push(path);
            }
        }
    }
    found.sort_by_key(|w| (!same(w, &level), w.clone()));
    Ok(outermost(found))
}

/// 다른 항목 안에 들어 있는 것은 뺀다.
pub(crate) fn outermost(paths: Vec<String>) -> Vec<String> {
    let inner = |p: &String| paths.iter().any(|other| !same(other, p) && is_inside(p, other));
    paths.iter().filter(|p| !inner(p)).cloned().collect()
}

fn text(path: &Path) -> Result<String> {
    let name = path.file_name().unwrap_or_default();
    name.to_str().map(str::to_owned).ok_or_else(|| {
        Friendly::new(format!("이름을 읽을 수 없는 파일({})이 있습니다.", path.display()), "파일 이름을 바꾸세요.")
    })
}

// ── 만들기 ──

/// 지금 백업하면 필요한 크기. 압축되는 만큼은 덜 쓴다.
pub fn needed(folder: &Path) -> Result<u64> {
    Ok(scan(folder)?.bytes())
}

pub fn require_space(place: &Path, needed: u64) -> Result<()> {
    fs::create_dir_all(place)?;
    enough(needed, fs4::available_space(place)?)
}

fn enough(needed: u64, free: u64) -> Result<()> {
    // 서버가 월드를 저장할 자리는 남긴다.
    let needed = needed + (500 << 20);
    if free >= needed {
        return Ok(());
    }
    let gb = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    Err(Friendly::new(
        format!("디스크 공간이 모자랍니다. {:.1}GB가 필요한데 {:.1}GB만 비어 있습니다.", gb(needed), gb(free)),
        "필요 없는 파일이나 오래된 백업을 지운 뒤 다시 시도하세요. 있던 백업과 월드는 그대로입니다.",
    ))
}

pub fn copy(job: &Job) -> Result<Copied> {
    let worlds = worlds(&job.info.folder)?;
    if worlds.is_empty() && job.reason != Reason::BeforeRestore {
        return Err(Friendly::new("아직 월드가 없어 백업할 것이 없습니다.", "서버를 한 번 켠 뒤 다시 시도하세요."));
    }
    fs::create_dir_all(job.dir)?;
    for entry in fs::read_dir(job.dir)?.flatten() {
        if entry.path().extension().is_some_and(|e| e == "part") {
            let _ = fs::remove_file(entry.path()); // 앱이 갑자기 꺼져 남은 것
        }
    }
    for _ in 0..2 {
        let scan = scan(&job.info.folder)?;
        require_space(job.dir, scan.bytes())?;
        let part = TempPath(job.dir.join(format!("{}.part", random_hex(8))));
        if let Attempt::Done(manifest) = write(job, &worlds, scan, &part.0)? {
            return Ok(Copied { part, dir: job.dir.to_owned(), manifest });
        }
    }
    Err(Friendly::new(
        "백업하는 동안 서버가 월드를 계속 저장해서 백업하지 못했습니다.",
        "자동 저장이나 백업 플러그인이 있다면 끝난 뒤 다시 하거나, 서버를 끄고 백업하세요.",
    ))
}

impl Copied {
    /// 다시 열어 모든 파일의 CRC를 확인한 뒤에만 목록에 나오는 이름을 붙인다.
    pub fn verify(self, progress: &dyn Fn(f64), cancel: &CancellationToken) -> Result<Backup> {
        let mut zip = open(&self.part.0)?;
        let mut done = 0;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(damaged)?;
            pump(&mut entry, &mut io::sink(), cancel, &mut |n| {
                done += n;
                progress(done as f64 / self.manifest.bytes.max(1) as f64);
            })?;
        }
        drop(zip);
        let time = chrono::DateTime::from_timestamp_millis(self.manifest.time).unwrap_or_default();
        let reason = match self.manifest.reason {
            Reason::Manual => "manual",
            Reason::Auto => "auto",
            Reason::BeforeRestore => "before-restore",
        };
        let stem = format!("{}-{reason}", time.with_timezone(&chrono::Local).format("%Y-%m-%d_%H-%M-%S"));
        let file = (1..)
            .map(|i| if i == 1 { format!("{stem}.zip") } else { format!("{stem}-{i}.zip") })
            .find(|name| !self.dir.join(name).exists())
            .expect("빈 이름");
        let to = self.dir.join(&file);
        live_file::retry(|| fs::rename(&self.part.0, &to))?;
        Ok(Backup { file, size: fs::metadata(&to)?.len(), manifest: self.manifest.clone() })
    }
}

fn write(job: &Job, worlds: &[String], scan: Scan, to: &Path) -> Result<Attempt> {
    let folder = &job.info.folder;
    let in_world = |path: &str| worlds.iter().any(|w| is_inside(path, w));
    let total = scan.bytes().max(1);
    let options = SimpleFileOptions::default();
    let mut zip = ZipWriter::new(BufWriter::new(File::create(to)?));
    for path in &scan.folders {
        zip.add_directory(path.as_str(), options).map_err(zip_failed)?;
    }
    let mut bytes = 0;
    let mut skipped = vec![];
    let mut streamed = BTreeMap::new();
    for (path, size) in &scan.files {
        if job.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let source = folder.join(path);
        let packed = ["mca", "mcc", "jar", "zip", "gz", "png"].iter().any(|e| path.ends_with(&format!(".{e}")));
        let method = if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let options = options.compression_method(method).large_file(*size > 3 << 30);
        let result = if is_region(path) || *size > SMALL {
            stamp(&source).and_then(|before| Ok((before, File::open(&source)?))).map(|(before, file)| {
                streamed.insert(path.clone(), before);
                Some(Content::Stream(file))
            })
        } else {
            read_small(&source, in_world(path)).map(|data| data.map(Content::Whole))
        };
        match result {
            Ok(Some(content)) => {
                zip.start_file(path.as_str(), options).map_err(zip_failed)?;
                let mut count = |n: u64| {
                    bytes += n;
                    (job.progress)((bytes as f64 / total as f64).min(1.0));
                };
                match content {
                    Content::Whole(data) => pump(&mut data.as_slice(), &mut zip, job.cancel, &mut count)?,
                    Content::Stream(file) => pump(&mut BufReader::new(file), &mut zip, job.cancel, &mut count)?,
                }
            }
            Ok(None) => {} // 목록을 만든 뒤 서버가 지운 파일
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Attempt::Changed),
            Err(e) if job.live && is_locked(&e) && !in_world(path) => skipped.push(path.clone()),
            Err(e) => {
                return Err(Friendly::new(
                    format!("{path} 파일을 읽지 못해 백업하지 못했습니다: {e}"),
                    "그 파일을 연 프로그램을 닫고 다시 시도하세요. 켜진 서버라면 서버를 끄고 백업해 보세요.",
                ));
            }
        }
    }

    // 먼저 담은 지형 파일이 나중에 바뀌었어도 서로 다른 때의 월드가 섞이므로 끝에 한꺼번에 확인한다.
    let now = self::scan(folder)?;
    let new_region = now.files.iter().any(|(path, _)| is_region(path) && !streamed.contains_key(path));
    let moved = |(path, before): (&String, &Stamp)| {
        // 월드 밖의 큰 파일(플러그인 데이터베이스)은 계속 바뀔 수 있어 막지 않는다.
        in_world(path) && stamp(&folder.join(path)).ok() != Some(*before)
    };
    if new_region || streamed.iter().any(moved) {
        return Ok(Attempt::Changed);
    }

    let manifest = Manifest {
        time: chrono::Utc::now().timestamp_millis(),
        name: job.name.to_owned(),
        reason: job.reason,
        version: job.info.version.clone(),
        memory_mb: job.info.memory_mb,
        worlds: worlds.to_vec(),
        bytes,
        skipped,
    };
    zip.start_file(MANIFEST, options).map_err(zip_failed)?;
    zip.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;
    let file = zip.finish().map_err(zip_failed)?.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    Ok(Attempt::Done(manifest))
}

enum Content {
    Whole(Vec<u8>),
    Stream(File),
}

/// `save-off` 뒤에 바뀌면 안 되는 파일.
fn is_region(path: &str) -> bool {
    path.ends_with(".mca") || path.ends_with(".mcc")
}

/// 폴더에 적힌 정보는 Windows에서 늦게 바뀌므로 파일에서 직접 읽는다.
fn stamp(path: &Path) -> io::Result<Stamp> {
    let data = fs::metadata(path)?;
    Ok((data.len(), data.modified()?))
}

/// 한 번에 읽고 바로 닫는다. 읽는 동안 바뀌었으면 다시 읽는다. 지워졌으면 None.
fn read_small(path: &Path, strict: bool) -> io::Result<Option<Vec<u8>>> {
    let mut last = Ok(None);
    for attempt in 0..10 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(50));
        }
        let read = || Ok((stamp(path)?, fs::read(path)?, stamp(path)?));
        last = match read() {
            Ok((before, data, after)) if before == after => return Ok(Some(data)),
            Ok((_, data, _)) if !strict => Ok(Some(data)),
            Ok(_) => Err(io::Error::other("서버가 계속 쓰고 있습니다")),
            Err(e) if io::Error::kind(&e) == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        };
    }
    last
}

fn is_locked(e: &io::Error) -> bool {
    // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33))
}

fn scan(folder: &Path) -> Result<Scan> {
    fn walk(root: &Path, at: &str, found: &mut Scan) -> Result<()> {
        let entries = match fs::read_dir(root.join(at)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && !at.is_empty() => return Ok(()),
            other => other?,
        };
        for entry in entries {
            let entry = entry?;
            let name = text(&entry.path())?;
            if name == "session.lock" || (at.is_empty() && is_left_alone(&name)) {
                continue; // session.lock은 켜진 서버가 잠그고 있고, 켤 때마다 새로 만든다.
            }
            let path = if at.is_empty() { name } else { format!("{at}/{name}") };
            let kind = match entry.file_type() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                other => other?,
            };
            if kind.is_symlink() {
                return Err(store::has_link(&path));
            }
            if kind.is_dir() {
                found.folders.push(path.clone());
                walk(root, &path, found)?;
            } else {
                let size = fs::metadata(entry.path()).map_or(0, |m| m.len());
                found.files.push((path, size));
            }
        }
        Ok(())
    }
    let mut found = Scan::default();
    walk(folder, "", &mut found)?;
    // 저장하는 순간이라 잠깐 없는 level.dat을 빠뜨리지 않는다.
    let hidden: Vec<_> = found
        .files
        .iter()
        .filter_map(|(path, size)| Some((format!("{}level.dat", path.strip_suffix("level.dat_old")?), *size)))
        .filter(|(path, _)| !found.files.iter().any(|(f, _)| f == path))
        .collect();
    found.files.extend(hidden);
    found.files.sort();
    Ok(found)
}

/// 취소할 수 있게 나눠 옮기며, 옮긴 크기를 알린다.
pub(crate) fn pump(
    from: &mut dyn Read,
    to: &mut dyn Write,
    cancel: &CancellationToken,
    moved: &mut dyn FnMut(u64),
) -> Result<()> {
    let mut buffer = vec![0; 1 << 20];
    loop {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let n = match from.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::Other) => return Err(damaged(e)),
            Err(e) => return Err(e.into()),
        };
        to.write_all(&buffer[..n])?;
        moved(n as u64);
    }
}

// ── 읽기와 정리 ──

pub(crate) fn open(path: &Path) -> Result<ZipArchive<BufReader<File>>> {
    ZipArchive::new(BufReader::new(File::open(path)?)).map_err(damaged)
}

pub(crate) fn damaged(e: impl std::fmt::Display) -> Friendly {
    Friendly::new(format!("백업 파일이 손상됐습니다: {e}"), "다른 백업을 쓰세요. 지금 월드는 그대로입니다.")
}

fn zip_failed(e: zip::result::ZipError) -> Friendly {
    match e {
        zip::result::ZipError::Io(e) => e.into(),
        e => Friendly::unexpected(e),
    }
}

fn read_manifest(path: &Path) -> Result<Manifest> {
    let mut text = String::new();
    open(path)?.by_name(MANIFEST).map_err(damaged)?.take(1 << 20).read_to_string(&mut text)?;
    Ok(serde_json::from_str(&text)?)
}

/// 최신순. 읽을 수 없는 파일은 백업으로 치지 않는다.
pub fn list(dir: &Path) -> Vec<Backup> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut found: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "zip"))
        .filter_map(|e| {
            let file = e.file_name().to_str()?.to_owned();
            Some(Backup { file, size: e.metadata().ok()?.len(), manifest: read_manifest(&e.path()).ok()? })
        })
        .collect();
    found.sort_by_key(|b| std::cmp::Reverse(b.manifest.time));
    found
}

/// 오래된 자동 백업만 지운다.
pub fn prune(dir: &Path) {
    for old in list(dir).iter().filter(|b| b.manifest.reason == Reason::Auto).skip(KEEP_AUTO) {
        let _ = fs::remove_file(dir.join(&old.file)); // 못 지우면 다음 자동 백업 때 다시 한다.
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn server(root: &Path, files: &[(&str, &str)]) -> ServerInfo {
        let info = ServerInfo {
            name: "A".into(),
            version: "26.4.1".into(),
            build: 1,
            java_release: 25,
            memory_mb: 2048,
            pending_whitelist: vec![],
            backup_id: None,
            folder: root.join("server"),
        };
        for (path, text) in files {
            let path = info.folder.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        store::save(&info).unwrap();
        info
    }

    pub const FILES: [(&str, &str); 9] = [
        ("server.properties", "level-name=world\n"),
        ("world/level.dat", "level"),
        ("world/region/r.0.0.mca", "gold"),
        ("world/session.lock", "x"),
        ("world_nether/level.dat", "nether"),
        ("plugins/a.jar", "plugin"),
        ("whitelist.json", "[]"),
        ("paper.jar", "program"),
        ("logs/latest.log", "log"),
    ];

    pub fn back_up(info: &ServerInfo, dir: &Path, reason: Reason) -> Result<Backup> {
        let cancel = CancellationToken::new();
        let job = Job { info, dir, name: "이름", reason, live: false, progress: &|_| {}, cancel: &cancel };
        copy(&job)?.verify(&|_| {}, &cancel)
    }

    #[test]
    fn backup_holds_everything_but_the_program() {
        let temp = tempfile::tempdir().unwrap();
        let (info, dir) = (server(temp.path(), &FILES), temp.path().join("backups"));
        fs::create_dir_all(info.folder.join("world/datapacks")).unwrap();
        let made = back_up(&info, &dir, Reason::Manual).unwrap();
        assert_eq!(list(&dir), std::slice::from_ref(&made));
        assert_eq!(made.manifest.worlds, ["world", "world_nether"]);
        let zip = open(&dir.join(&made.file)).unwrap();
        let mut names: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(
            names,
            [
                MANIFEST,
                "plugins/",
                "plugins/a.jar",
                "server.properties",
                "whitelist.json",
                "world/",
                "world/datapacks/",
                "world/level.dat",
                "world/region/",
                "world/region/r.0.0.mca",
                "world_nether/",
                "world_nether/level.dat"
            ]
        );
    }

    #[test]
    fn only_old_automatic_backups_are_removed() {
        let temp = tempfile::tempdir().unwrap();
        let (info, dir) = (server(temp.path(), &FILES), temp.path().join("backups"));
        let first = back_up(&info, &dir, Reason::Manual).unwrap();
        let before = back_up(&info, &dir, Reason::BeforeRestore).unwrap();
        let mut autos = vec![];
        for _ in 0..12 {
            autos.push(back_up(&info, &dir, Reason::Auto).unwrap().manifest.time);
            thread::sleep(Duration::from_millis(3));
            prune(&dir);
        }
        let left: Vec<_> = list(&dir).into_iter().map(|b| b.manifest.time).collect();
        assert!(left.contains(&first.manifest.time) && left.contains(&before.manifest.time));
        assert_eq!(left.len(), 2 + KEEP_AUTO);
        assert!(!left.contains(&autos[0]) && !left.contains(&autos[1]) && left.contains(&autos[2]));
    }

    #[test]
    fn region_written_while_copying_restarts_then_fails() {
        for times in [1, 99] {
            let temp = tempfile::tempdir().unwrap();
            let (info, dir) = (server(temp.path(), &FILES), temp.path().join("backups"));
            let (count, region) = (std::cell::Cell::new(0), info.folder.join("world/region/r.0.0.mca"));
            // 지형 파일을 담은 뒤(whitelist.json 차례)에 서버가 다시 쓴다.
            let progress = |_| {
                count.set(count.get() + 1);
                if count.get() <= times * 6 && count.get() % 6 == 0 {
                    fs::write(&region, format!("changed {}", count.get())).unwrap();
                }
            };
            let cancel = CancellationToken::new();
            let job = Job {
                info: &info,
                dir: &dir,
                name: "",
                reason: Reason::Auto,
                live: true,
                progress: &progress,
                cancel: &cancel,
            };
            let result = copy(&job).map(|c| c.verify(&|_| {}, &cancel).unwrap());
            assert_eq!(result.is_ok(), times == 1);
            drop(result);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), usize::from(times == 1), "임시 파일이 남음");
        }
    }

    #[test]
    fn replaced_small_file_is_whole() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("level.dat");
        fs::write(&file, vec![0u8; 300_000]).unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        thread::scope(|s| {
            s.spawn(|| {
                for i in 0u8.. {
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    let next = temp.path().join("next");
                    fs::write(&next, vec![i; 300_000]).unwrap();
                    let _ = fs::rename(&next, &file);
                    thread::sleep(Duration::from_millis(5));
                }
            });
            for _ in 0..50 {
                if let Ok(Some(data)) = read_small(&file, true) {
                    assert!(data.len() == 300_000 && data.iter().all(|b| *b == data[0]));
                }
            }
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
        });
    }

    #[test]
    fn worlds_follow_level_name() {
        let temp = tempfile::tempdir().unwrap();
        let info = server(temp.path(), &[("server.properties", "level-name=maps/lobby\n"), ("maps/lobby/a", "")]);
        fs::create_dir_all(info.folder.join("maps/lobby_nether")).unwrap();
        fs::write(info.folder.join("maps/lobby_nether/level.dat"), "").unwrap();
        fs::create_dir_all(info.folder.join("plugins")).unwrap();
        assert_eq!(worlds(&info.folder).unwrap(), ["maps/lobby", "maps/lobby_nether"]);
        for bad in ["../other", "C:\\\\world", "/abs", "."] {
            fs::write(info.folder.join("server.properties"), format!("level-name={bad}\n")).unwrap();
            assert!(worlds(&info.folder).is_err(), "{bad}");
        }
    }

    #[test]
    fn lack_of_space_is_explained() {
        let e = enough(5 << 30, 2 << 30).unwrap_err();
        assert!(e.cause.contains("5.5GB") && e.cause.contains("2.0GB"), "{e}");
        assert!(enough(1 << 30, 2 << 30).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn files_locked_by_a_plugin_are_skipped_only_while_running() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        let (info, dir) = (server(temp.path(), &FILES), temp.path().join("backups"));
        let hold = |p: &str| fs::OpenOptions::new().read(true).share_mode(0).open(info.folder.join(p)).unwrap();
        let cancel = CancellationToken::new();
        let job = |live| Job {
            info: &info,
            dir: &dir,
            name: "",
            reason: Reason::Auto,
            live,
            progress: &|_| {},
            cancel: &cancel,
        };
        let plugin = hold("plugins/a.jar");
        assert!(copy(&job(false)).is_err());
        assert_eq!(copy(&job(true)).unwrap().manifest.skipped, ["plugins/a.jar"]);
        drop(plugin);
        let _world = hold("world/level.dat");
        assert!(copy(&job(true)).is_err());
    }
}
