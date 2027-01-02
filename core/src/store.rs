use std::{
    fs,
    path::{Path, PathBuf},
};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    Friendly, Result,
    download::{TempPath, download},
    java, live_file, paper,
    paths::Paths,
    properties, whitelist,
};

pub const JAR_NAME: &str = "paper.jar";
pub const MAX_NAME_LENGTH: usize = 50;
const PROPERTIES: &str = "server.properties";
pub(crate) const INFO: &str = "easyserver.json";

/// 서버 폴더의 easyserver.json. C#판과 같은 형식이라 두 판이 같은 서버를 읽는다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub build: u32,
    pub java_release: u32,
    pub memory_mb: u32,
    /// 서버가 켜지면 화이트리스트에 넣을 닉네임.
    #[serde(default)]
    pub pending_whitelist: Vec<String>,
    /// 백업 폴더의 이름. 서버 폴더 이름은 서버를 지우면 다시 쓰여서 따로 둔다. 처음 백업할 때 정한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_id: Option<String>,
    #[serde(skip)]
    pub folder: PathBuf,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRequest {
    pub name: String,
    pub version: paper::PaperVersion,
    pub memory_mb: u32,
    pub max_players: u32,
    pub owner_nickname: String,
    pub eula_accepted: bool,
}

/// 서버 목록의 설정 창에서 고치는 항목.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub memory_mb: u32,
    pub max_players: u32,
    pub port: u16,
}

#[derive(Clone)]
pub struct Store {
    paths: Paths,
    http: Client,
}

impl Store {
    pub fn new(paths: Paths, http: Client) -> Self {
        Self { paths, http }
    }

    pub fn folders(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.paths.servers()) else { return vec![] };
        let mut folders: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        folders.sort();
        folders
    }

    pub fn list(&self) -> Vec<ServerInfo> {
        // 손상된 항목 하나 때문에 나머지 서버까지 숨기지 않는다.
        self.folders().into_iter().filter_map(load).collect()
    }

    pub async fn create(
        &self,
        request: &CreateRequest,
        progress: &(dyn Fn(String, Option<f64>) + Send + Sync),
    ) -> Result<ServerInfo> {
        validate(request)?;
        let version = &request.version.id;
        progress("서버 파일 정보를 확인하는 중".into(), None);
        let build = paper::best_build(&self.http, version).await?;

        let java_release = java::pick_release(request.version.minimum_java);
        let step = |f| progress(format!("Java {java_release} 받는 중"), Some(f));
        java::ensure(&self.http, &self.paths, java_release, &step).await?;

        let folder = TempFolder::create(self.new_folder(&request.name))?;
        let (url, sha256) = build.download();
        let step = |f| progress(format!("Paper {version} 받는 중"), Some(f));
        download(&self.http, url, sha256, &folder.path().join(JAR_NAME), &step).await?;
        let name = request.name.trim().to_owned();
        fs::write(folder.path().join("eula.txt"), "eula=true\n")?;
        let text = properties::set(
            "",
            &[
                ("motd", name.clone()),
                ("max-players", request.max_players.to_string()),
                ("server-port", "25565".into()),
                ("online-mode", "true".into()),
                ("white-list", "true".into()),
                ("enforce-whitelist", "true".into()),
            ],
        );
        fs::write(folder.path().join(PROPERTIES), text)?;
        let info = ServerInfo {
            name,
            version: version.clone(),
            build: build.id,
            java_release,
            memory_mb: request.memory_mb,
            pending_whitelist: vec![request.owner_nickname.trim().to_owned()],
            backup_id: None,
            folder: folder.path().to_owned(),
        };
        save(&info)?;
        folder.keep();
        Ok(info)
    }

    /// 꺼져 있는 서버를 월드까지 통째로 복사한다.
    pub fn duplicate(
        &self,
        info: &ServerInfo,
        progress: impl Fn(f64),
        cancel: &CancellationToken,
    ) -> Result<ServerInfo> {
        let taken: Vec<_> = self.list().into_iter().map(|s| s.name).collect();
        let name = copy_name(&info.name, &taken);
        let (mut folders, mut files) = (vec![], vec![]);
        collect(&info.folder, &mut folders, &mut files)?;

        let target = TempFolder::create(self.new_folder(&name))?;
        let moved = |path: &Path| target.path().join(path.strip_prefix(&info.folder).expect("서버 폴더 안"));
        for folder in &folders {
            fs::create_dir(moved(folder))?;
        }
        let total = files.iter().map(|(_, size)| size).sum::<u64>().max(1);
        let mut done = 0;
        for (file, size) in &files {
            if cancel.is_cancelled() {
                return Err(Friendly::new("복제를 취소했습니다.", "만들던 사본은 지웠습니다."));
            }
            // 정보 파일은 마지막에 쓴다. 중간에 앱이 죽어도 덜 복사된 서버가 목록에 나오지 않는다.
            if *file != info.folder.join(INFO) {
                fs::copy(file, moved(file))?;
            }
            done += size;
            progress(done as f64 / total as f64);
        }
        let copy = ServerInfo { name, backup_id: None, folder: target.path().to_owned(), ..info.clone() };
        update_motd(&copy.folder, &info.name, &copy.name)?;
        save(&copy)?;
        target.keep();
        Ok(copy)
    }

    fn new_folder(&self, name: &str) -> PathBuf {
        // Java와 플러그인이 한글 경로에서 문제를 일으킬 수 있어 폴더 이름은 영문으로 만든다.
        let slug = slug(name);
        let servers = self.paths.servers();
        (1..)
            .map(|i| servers.join(if i == 1 { slug.clone() } else { format!("{slug}-{i}") }))
            .find(|f| !f.exists())
            .expect("빈 폴더 이름")
    }
}

pub(crate) fn load(folder: PathBuf) -> Option<ServerInfo> {
    let text = live_file::read(&folder.join(INFO), |t| Some(t.to_owned())).ok()?;
    let info: ServerInfo = serde_json::from_str(&text).ok()?;
    Some(ServerInfo { folder, ..info })
}

pub fn save(info: &ServerInfo) -> Result<()> {
    Ok(live_file::replace(&info.folder.join(INFO), &serde_json::to_string_pretty(info)?)?)
}

/// 앱에 보이는 이름을 바꾼다. 폴더 이름은 그대로 둔다.
pub fn rename(info: &ServerInfo, name: &str) -> Result<ServerInfo> {
    validate_name(name)?;
    let renamed = ServerInfo { name: name.trim().to_owned(), ..info.clone() };
    update_motd(&renamed.folder, &info.name, &renamed.name)?;
    save(&renamed)?;
    Ok(renamed)
}

pub fn read_port(folder: &Path) -> u16 {
    let text = live_file::read_text(&folder.join(PROPERTIES)).unwrap_or_default();
    properties::get(&text, "server-port").and_then(|p| p.parse().ok()).unwrap_or(25565)
}

pub fn read_settings(info: &ServerInfo) -> Result<Settings> {
    let text = live_file::read_text(&info.folder.join(PROPERTIES))?;
    Ok(Settings {
        memory_mb: info.memory_mb,
        max_players: properties::get(&text, "max-players").and_then(|p| p.parse().ok()).unwrap_or(20),
        port: read_port(&info.folder),
    })
}

/// 꺼져 있는 서버의 기본 설정을 바꾼다.
pub fn apply_settings(info: &ServerInfo, settings: Settings) -> Result<ServerInfo> {
    validate_limits(settings.memory_mb, settings.max_players)?;
    if settings.port == 0 {
        return Err(Friendly::new("포트 번호가 올바르지 않습니다.", "1~65535 사이로 정하세요. 보통 25565를 씁니다."));
    }
    edit_properties(&info.folder, |_| {
        vec![("max-players", settings.max_players.to_string()), ("server-port", settings.port.to_string())]
    })?;
    let updated = ServerInfo { memory_mb: settings.memory_mb, ..info.clone() };
    save(&updated)?;
    Ok(updated)
}

pub fn validate(request: &CreateRequest) -> Result<()> {
    validate_name(&request.name)?;
    if !whitelist::is_valid_nickname(request.owner_nickname.trim()) {
        return Err(invalid_nickname());
    }
    validate_limits(request.memory_mb, request.max_players)?;
    if !request.eula_accepted {
        return Err(Friendly::new(
            "마인크래프트 EULA에 동의하지 않았습니다.",
            "약관을 읽고 동의해야 서버를 만들 수 있습니다.",
        ));
    }
    Ok(())
}

pub fn invalid_nickname() -> Friendly {
    Friendly::new("마인크래프트 닉네임이 올바르지 않습니다.", "영문, 숫자, 밑줄로 된 3~16자 닉네임을 입력하세요.")
}

fn validate_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(Friendly::new("서버 이름이 비어 있습니다.", "서버 이름을 입력하세요."));
    }
    if name.trim().chars().count() > MAX_NAME_LENGTH {
        return Err(Friendly::new("서버 이름이 너무 깁니다.", format!("{MAX_NAME_LENGTH}자 이하로 줄이세요.")));
    }
    Ok(())
}

fn validate_limits(memory_mb: u32, max_players: u32) -> Result<()> {
    if memory_mb < 1024 {
        return Err(Friendly::new("메모리가 너무 적습니다.", "1GB 이상으로 정하세요."));
    }
    if max_players < 1 {
        return Err(Friendly::new("최대 인원이 올바르지 않습니다.", "1명 이상으로 정하세요."));
    }
    Ok(())
}

fn copy_name(name: &str, taken: &[String]) -> String {
    (1..)
        .map(|i| {
            let suffix = if i == 1 { " (복사본)".to_owned() } else { format!(" (복사본 {i})") };
            let kept: String = name.chars().take(MAX_NAME_LENGTH - suffix.chars().count()).collect();
            kept.trim_end().to_owned() + &suffix
        })
        .find(|copy| !taken.contains(copy))
        .expect("빈 이름")
}

// 사용자가 직접 정한 소개 문구는 건드리지 않고, 앱이 넣은 이름 그대로일 때만 바꾼다.
fn update_motd(folder: &Path, old: &str, new: &str) -> Result<()> {
    edit_properties(folder, |text| match properties::get(text, "motd") {
        Some(motd) if properties::unescape(motd).trim() == old => vec![("motd", new.to_owned())],
        _ => vec![],
    })
}

fn edit_properties(folder: &Path, changes: impl Fn(&str) -> Vec<(&'static str, String)>) -> Result<()> {
    let file = folder.join(PROPERTIES);
    let text = live_file::read_text(&file)?;
    let changes = changes(&text);
    if !changes.is_empty() {
        live_file::replace(&file, &properties::set(&text, &changes))?;
    }
    Ok(())
}

/// 링크를 따라가면 원본과 복사본이 같은 월드를 쓸 수 있어 먼저 확인한다.
fn collect(folder: &Path, folders: &mut Vec<PathBuf>, files: &mut Vec<(PathBuf, u64)>) -> Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(has_link(&entry.file_name().display().to_string()));
        }
        if kind.is_dir() {
            folders.push(entry.path());
            collect(&entry.path(), folders, files)?;
        } else {
            files.push((entry.path(), entry.metadata()?.len()));
        }
    }
    Ok(())
}

pub(crate) fn has_link(path: &str) -> Friendly {
    Friendly::new(
        format!("서버 폴더 안에 다른 곳을 가리키는 링크({path})가 있어 복사할 수 없습니다."),
        "링크 대신 실제 폴더를 넣은 뒤 다시 시도하세요.",
    )
}

pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(30);
    // con, nul 같은 이름은 Windows에서 폴더로 쓸 수 없어 접두사를 붙인다.
    match slug.trim_end_matches('-') {
        "" => "server".into(),
        slug => format!("server-{slug}"),
    }
}

/// 방금 만든 폴더. `keep`을 부르기 전에 실패하거나 취소되면 지운다.
struct TempFolder(Option<TempPath>);

impl TempFolder {
    fn create(path: PathBuf) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir(&path)?; // 이미 있는 폴더를 지우는 일이 없게 새로 만들 때만 맡는다.
        Ok(Self(Some(TempPath(path))))
    }
    fn path(&self) -> &Path {
        &self.0.as_ref().expect("보관 전").0
    }
    fn keep(mut self) {
        std::mem::forget(self.0.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(root: &Path) -> Store {
        Store::new(Paths::new(root), Client::new())
    }

    fn add(root: &Path, name: &str) -> ServerInfo {
        let folder = root.join("servers/a");
        fs::create_dir_all(folder.join("world/region")).unwrap();
        fs::write(folder.join("world/region/r.0.0.mca"), "original").unwrap();
        fs::write(
            folder.join(PROPERTIES),
            properties::set("", &[("motd", name.into()), ("max-players", "10".into()), ("custom", "mine".into())]),
        )
        .unwrap();
        let info = ServerInfo {
            name: name.into(),
            version: "26.4.1".into(),
            build: 94,
            java_release: 25,
            memory_mb: 1536,
            pending_whitelist: vec!["Steve".into()],
            backup_id: Some("0123".into()),
            folder,
        };
        save(&info).unwrap();
        info
    }

    fn property(info: &ServerInfo, key: &str) -> String {
        properties::unescape(properties::get(&fs::read_to_string(info.folder.join(PROPERTIES)).unwrap(), key).unwrap())
    }

    #[test]
    fn servers_made_by_the_csharp_app_are_listed() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("servers/server");
        fs::create_dir_all(&folder).unwrap();
        // C#판이 실제로 쓰는 모양: 한글은 \u로, 줄바꿈은 CRLF.
        let text = "{\r\n  \"Name\": \"\\uB0B4 \\uC11C\\uBC84\",\r\n  \"Version\": \"26.4.1\",\r\n  \"Build\": 94,\r\n  \"JavaRelease\": 25,\r\n  \"MemoryMb\": 4096,\r\n  \"PendingWhitelist\": []\r\n}";
        fs::write(folder.join(INFO), text).unwrap();
        fs::create_dir_all(temp.path().join("servers/broken")).unwrap();
        fs::write(temp.path().join("servers/broken").join(INFO), "{").unwrap();
        let list = store(temp.path()).list();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].name.as_str(), list[0].memory_mb, &list[0].folder), ("내 서버", 4096, &folder));
    }

    #[test]
    fn rename_keeps_a_custom_motd() {
        let temp = tempfile::tempdir().unwrap();
        let info = rename(&add(temp.path(), "내 서버: 1"), " 새 이름 ").unwrap();
        assert_eq!(store(temp.path()).list(), std::slice::from_ref(&info));
        assert_eq!((info.name.as_str(), property(&info, "motd").as_str()), ("새 이름", "새 이름"));
        fs::write(info.folder.join(PROPERTIES), "motd=직접 쓴 소개\n").unwrap();
        let info = rename(&info, "또 다른 이름").unwrap();
        assert_eq!(property(&info, "motd"), "직접 쓴 소개");
        assert!(rename(&info, "  ").is_err());
    }

    #[test]
    fn settings_change_only_their_own_keys() {
        let temp = tempfile::tempdir().unwrap();
        let info = add(temp.path(), "A");
        assert_eq!(read_settings(&info).unwrap(), Settings { memory_mb: 1536, max_players: 10, port: 25565 });
        let wanted = Settings { memory_mb: 3072, max_players: 30, port: 25570 };
        let info = apply_settings(&info, wanted).unwrap();
        assert_eq!(read_settings(&store(temp.path()).list()[0]).unwrap(), wanted);
        assert_eq!(property(&info, "custom"), "mine");
        assert!(apply_settings(&info, Settings { port: 0, ..wanted }).is_err());
    }

    #[test]
    fn duplicate_is_independent_of_the_original() {
        let temp = tempfile::tempdir().unwrap();
        let (store, info) = (store(temp.path()), add(temp.path(), "A"));
        let cancel = CancellationToken::new();
        let copy = store.duplicate(&info, |_| {}, &cancel).unwrap();
        assert_eq!((copy.name.as_str(), property(&copy, "motd").as_str()), ("A (복사본)", "A (복사본)"));
        assert_eq!(copy.backup_id, None, "복제본이 원본의 백업을 함께 쓰면 안 됨");
        assert_eq!(store.duplicate(&info, |_| {}, &cancel).unwrap().name, "A (복사본 2)");
        fs::write(copy.folder.join("world/region/r.0.0.mca"), "changed").unwrap();
        assert_eq!(fs::read_to_string(info.folder.join("world/region/r.0.0.mca")).unwrap(), "original");
        assert_eq!(property(&info, "motd"), "A");

        cancel.cancel();
        assert!(store.duplicate(&info, |_| {}, &cancel).is_err());
        assert_eq!(fs::read_dir(temp.path().join("servers")).unwrap().count(), 3, "취소한 사본이 남음");
    }

    #[test]
    fn long_names_are_shortened_when_copied() {
        let copy = copy_name(&"가".repeat(50), &[]);
        assert!(copy.chars().count() == 50 && copy.ends_with(" (복사본)"));
    }

    #[test]
    fn folder_name_is_safe() {
        for (name, expected) in
            [("내 서버", "server"), ("My SMP!", "server-my-smp"), ("../../evil", "server-evil"), ("con", "server-con")]
        {
            assert_eq!(slug(name), expected);
        }
    }

    #[test]
    fn eula_must_be_accepted() {
        let request = CreateRequest {
            name: "a".into(),
            version: paper::PaperVersion { id: "26.4.1".into(), minimum_java: 25 },
            memory_mb: 2048,
            max_players: 10,
            owner_nickname: "Steve".into(),
            eula_accepted: false,
        };
        assert!(validate(&request).unwrap_err().cause.contains("EULA"));
    }
}
