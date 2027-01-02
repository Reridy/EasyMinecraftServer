//! 화면이 부르는 모든 동작과, 화면에 보일 상태. 화면은 상태를 그리기만 한다.

mod backups;

pub use backups::BackupList;

use std::{
    collections::VecDeque,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};

use reqwest::Client;
use serde::Serialize;
use tokio::{
    sync::{Notify, mpsc},
    task::spawn_blocking,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;

use crate::{
    Friendly, Result,
    download::http_client,
    firewall, java, live_file, paper,
    paths::Paths,
    process::{Event, ServerProcess, State, preflight},
    properties, recycle, restore,
    store::{self, CreateRequest, ServerInfo, Settings, Store},
    update::{Update, Updater},
    upnp::{self, Upnp},
    whitelist,
};

const MAX_CONSOLE_LINES: usize = 1000;
const STOP_TIMEOUT: Duration = Duration::from_secs(60);
/// 공유기가 포트를 닫기 전에 시간을 늘리는 간격.
const RENEW_EVERY: Duration = Duration::from_secs(20 * 60);
const CLOSE_PORTS_TIMEOUT: Duration = Duration::from_secs(8);

pub struct Controller {
    paths: Paths,
    http: Client,
    store: Store,
    upnp: Arc<Upnp>,
    updater: Updater,
    version: String,
    servers: Mutex<Vec<Arc<Server>>>,
    creating: Mutex<Option<Step>>,
    update: Mutex<UpdateState>,
    /// 앱을 닫거나 업데이트를 설치하는 중이면 새 일을 시작하지 않는다.
    closing: AtomicBool,
    cancel_work: Mutex<CancellationToken>,
    changed: Arc<Notify>,
}

#[derive(Clone, Serialize)]
struct Step {
    text: String,
    fraction: Option<f64>,
}

#[derive(Default)]
struct UpdateState {
    found: Option<Update>,
    progress: Option<f64>,
}

pub struct Server {
    id: String,
    process: Arc<ServerProcess>,
    inner: Mutex<Inner>,
}

struct Inner {
    info: ServerInfo,
    state: State,
    port: u16,
    /// 복제나 삭제처럼 서버 폴더를 쓰는 중이면 그 설명. 이 동안에는 서버를 켤 수 없다.
    work: Option<String>,
    /// 켜진 채로 백업하는 중이면 그 설명과 취소 표시. 서버는 계속 쓸 수 있다.
    saving: Option<(String, CancellationToken)>,
    /// 백업 목록이 바뀔 때마다 커진다.
    backups: u64,
    error: Option<Friendly>,
    players: Vec<Player>,
    can_force_stop: bool,
    public_address: Option<String>,
    invite: Option<(String, CancellationToken)>,
    console: Console,
}

/// 번호가 계속 커지는 줄 목록. 화면은 마지막으로 받은 번호 다음부터 가져가므로 알림을 놓쳐도 줄을 잃지 않는다.
#[derive(Default)]
struct Console {
    lines: VecDeque<String>,
    next: u64,
}

#[derive(Debug, Serialize)]
pub struct ConsolePage {
    /// 남아 있는 가장 오래된 줄의 번호. 이보다 앞선 줄은 화면에서도 지운다.
    pub first: u64,
    /// 다음에 물어볼 번호.
    pub next: u64,
    /// `next` 바로 앞까지의 새 줄.
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Player {
    pub name: String,
    /// 서버가 켜지면 추가된다.
    pub pending: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub servers: Vec<ServerView>,
    creating: Option<Step>,
    update: UpdateView,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateView {
    current: String,
    found: Option<Update>,
    progress: Option<f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerView {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub state: State,
    pub state_text: String,
    pub busy: bool,
    pub error: Option<Friendly>,
    pub players: Vec<Player>,
    pub can_force_stop: bool,
    pub local_address: String,
    pub public_address: Option<String>,
    pub invite_step: Option<String>,
    pub backup_step: Option<String>,
    pub backups: u64,
}

impl Console {
    fn push(&mut self, line: String) {
        self.lines.push_back(line);
        self.next += 1;
        if self.lines.len() > MAX_CONSOLE_LINES {
            self.lines.pop_front();
        }
    }

    fn since(&self, from: u64) -> ConsolePage {
        let first = self.next - self.lines.len() as u64;
        let skip = from.clamp(first, self.next) - first;
        ConsolePage { first, next: self.next, lines: self.lines.iter().skip(skip as usize).cloned().collect() }
    }
}

impl Server {
    fn settle(&self) -> Result<()> {
        self.lock().settle()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    fn view(&self) -> ServerView {
        let s = self.lock();
        let gb = format!("{:.1}", f64::from(s.info.memory_mb) / 1024.0);
        ServerView {
            id: self.id.clone(),
            name: s.info.name.clone(),
            summary: format!("Paper {} · 메모리 {}GB", s.info.version, gb.trim_end_matches(".0")),
            state: s.state,
            state_text: s.work.clone().unwrap_or_else(|| {
                match s.state {
                    State::Stopped => "꺼짐",
                    State::Starting => "켜는 중",
                    State::Running => "실행 중",
                    State::Stopping => "저장하고 끄는 중",
                }
                .into()
            }),
            busy: s.work.is_some(),
            error: s.error.clone(),
            players: s.players.clone(),
            can_force_stop: s.can_force_stop,
            local_address: if s.port == 25565 { "localhost".into() } else { format!("localhost:{}", s.port) },
            public_address: s.public_address.clone(),
            invite_step: s.invite.as_ref().map(|(step, _)| step.clone()),
            backup_step: s.saving.as_ref().map(|(step, _)| step.clone()),
            backups: s.backups,
        }
    }
}

impl Inner {
    /// 저장된 화이트리스트를 다시 읽고, 이미 들어간 사람은 대기 목록에서 뺀다.
    fn refresh_players(&mut self) -> Result<()> {
        let saved = whitelist::read(&self.info.folder);
        let before = self.info.pending_whitelist.len();
        self.info.pending_whitelist.retain(|p| !saved.iter().any(|s| s.eq_ignore_ascii_case(p)));
        let pending = self.info.pending_whitelist.iter().map(|name| Player { name: name.clone(), pending: true });
        self.players = saved.into_iter().map(|name| Player { name, pending: false }).chain(pending).collect();
        if self.info.pending_whitelist.len() != before { store::save(&self.info) } else { Ok(()) }
    }

    fn cancel_saving(&self) {
        if let Some((_, saving)) = &self.saving {
            saving.cancel();
        }
    }

    /// 중간에 끊긴 되돌리기를 마무리한다. 서버 폴더를 쓰기 전에 부른다.
    fn settle(&mut self) -> Result<()> {
        if restore::recover(&self.info.folder)? { self.reload() } else { Ok(()) }
    }

    /// 서버 폴더가 통째로 바뀐 뒤 다시 읽는다.
    fn reload(&mut self) -> Result<()> {
        if let Some(info) = store::load(self.info.folder.clone()) {
            self.info = info;
        }
        self.port = store::read_port(&self.info.folder);
        self.refresh_players()
    }

    fn require_idle(&self) -> Result<()> {
        if self.state == State::Stopped && self.work.is_none() && self.saving.is_none() {
            return Ok(());
        }
        Err(Friendly::new(
            "서버가 켜져 있거나 다른 작업을 하는 중입니다.",
            "서버를 끄고 작업이 끝난 뒤 다시 시도하세요.",
        ))
    }
}

/// 어떤 이유로 끝나도(취소, 오류) 마무리를 빠뜨리지 않는다.
struct Finally<F: FnMut()>(F);
impl<F: FnMut()> Drop for Finally<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

impl Controller {
    /// tokio 실행 환경 안에서 불러야 한다. `router`는 시험에서 가짜 공유기를 찾게 할 때만 준다.
    pub fn new(paths: Paths, version: &str, repo: &str, router: Option<SocketAddr>) -> Arc<Self> {
        let http = http_client();
        let this = Arc::new(Self {
            store: Store::new(paths.clone(), http.clone()),
            upnp: Arc::new(Upnp::new(paths.open_ports(), router)),
            updater: Updater::new(http.clone(), repo),
            version: version.into(),
            paths,
            http,
            servers: Mutex::default(),
            creating: Mutex::default(),
            update: Mutex::default(),
            closing: AtomicBool::new(false),
            cancel_work: Mutex::default(),
            changed: Arc::default(),
        });
        // 되돌리다가 앱이나 PC가 꺼졌으면 서버를 읽기 전에 마무리한다.
        let unfinished: Vec<_> =
            this.store.folders().into_iter().filter_map(|f| Some((restore::recover(&f).err()?, f))).collect();
        let mut ids = vec![];
        for mut info in this.store.list() {
            // 탐색기로 서버 폴더를 복사하면 백업 ID도 같아진다. 나중 것은 새로 정하게 한다.
            if info.backup_id.is_some() && ids.contains(&info.backup_id) {
                info.backup_id = None;
            }
            ids.push(info.backup_id.clone());
            let problem = unfinished.iter().find(|(_, f)| *f == info.folder).map(|(e, _)| e.clone());
            let server = this.add(info);
            if problem.is_some() {
                server.lock().error = problem;
            }
        }
        tokio::spawn(this.clone().keep_ports_open());
        this
    }

    /// 화면에 보일 내용이 바뀌면 깨어난다. 여러 번 바뀌어도 한 번으로 합친다.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    pub fn snapshot(&self) -> Snapshot {
        let update = self.update.lock().unwrap();
        Snapshot {
            servers: self.all().iter().map(|s| s.view()).collect(),
            creating: self.creating.lock().unwrap().clone(),
            update: UpdateView {
                current: self.version.clone(),
                found: update.found.clone(),
                progress: update.progress,
            },
        }
    }

    pub fn console(&self, id: &str, from: u64) -> Result<ConsolePage> {
        Ok(self.get(id)?.lock().console.since(from))
    }

    pub fn folder(&self, id: &str) -> Result<PathBuf> {
        Ok(self.get(id)?.lock().info.folder.clone())
    }

    // ── 만들기 ──

    pub async fn versions(&self) -> Result<Vec<paper::PaperVersion>> {
        paper::versions(&self.http).await
    }

    /// 안정 빌드가 없는 버전이면 그 사실을 알리는 문구.
    pub async fn version_note(&self, version: &str) -> Result<Option<String>> {
        let build = paper::best_build(&self.http, version).await?;
        Ok((!build.is_stable())
            .then(|| format!("{version}은(는) 아직 안정 빌드가 없어 시험용({}) 서버 파일을 씁니다.", build.channel)))
    }

    pub async fn create(self: &Arc<Self>, request: CreateRequest) -> Result<String> {
        store::validate(&request)?;
        {
            let mut creating = self.creating.lock().unwrap();
            if creating.is_some() {
                return Err(Friendly::new("이미 서버를 만드는 중입니다.", "끝난 뒤 다시 시도하세요."));
            }
            self.require_open()?;
            *creating = Some(Step { text: "준비하는 중".into(), fraction: None });
        }
        let _done = Finally(|| {
            *self.creating.lock().unwrap() = None;
            self.changed.notify_one();
        });
        let progress = |text: String, fraction: Option<f64>| {
            *self.creating.lock().unwrap() = Some(Step { text, fraction });
            self.changed.notify_one();
        };
        let cancel = self.cancel_work.lock().unwrap().clone();
        let info = tokio::select! {
            created = self.store.create(&request, &progress) => created?,
            _ = cancel.cancelled() => return Err(Friendly::new("서버 만들기를 취소했습니다.", "앱을 다시 켜고 만들어 주세요.")),
        };
        Ok(self.add(info).id.clone())
    }

    // ── 켜고 끄기 ──

    pub async fn start(&self, id: &str) -> Result<()> {
        let server = self.get(id)?;
        {
            let mut s = server.lock();
            self.require_open()?;
            s.require_idle()?;
            s.error = None;
            s.console.lines.clear();
            // 켜지기 전 틈에 삭제나 복제를 누르지 못하게 먼저 바꾼다.
            s.state = State::Starting;
            s.port = store::read_port(&s.info.folder);
        }
        self.changed.notify_one();
        let result = async {
            let target = server.clone();
            let info = spawn_blocking(move || {
                target.settle()?;
                let s = target.lock();
                let (port, info) = (s.port, s.info.clone());
                drop(s);
                preflight(port, info.memory_mb)?;
                Ok::<_, Friendly>(info)
            })
            .await??;
            let java = java::executable(&self.paths, info.java_release);
            if !java.is_file() {
                // 앱 폴더의 Java만 지워진 경우 서버를 새로 만들지 않아도 되게 다시 받는다.
                java::ensure(&self.http, &self.paths, info.java_release, &|_| {}).await?;
            }
            // 기다리는 동안 종료를 눌렀거나 앱을 닫는 중이면 켜지 않는다.
            let s = server.lock();
            if s.state != State::Starting || self.closing.load(SeqCst) {
                return Ok(false);
            }
            server.process.start(&java, &info.folder, info.memory_mb)?;
            Ok(true)
        }
        .await;
        if !matches!(result, Ok(true)) {
            let mut s = server.lock();
            s.state = State::Stopped;
            s.error = result.err();
            drop(s);
            self.changed.notify_one();
        }
        Ok(())
    }

    pub async fn stop(&self, id: &str) -> Result<()> {
        self.stop_server(&*self.get(id)?).await;
        Ok(())
    }

    async fn stop_server(&self, server: &Server) -> bool {
        {
            let mut s = server.lock();
            if let Some((_, invite)) = &s.invite {
                invite.cancel();
            }
            s.cancel_saving();
            if server.process.state() == State::Stopped {
                // 아직 프로세스를 켜기 전이면 start가 이 표시를 보고 그만둔다.
                if s.state == State::Starting {
                    s.state = State::Stopping;
                }
                return true;
            }
        }
        let stopped = server.process.stop(STOP_TIMEOUT).await;
        while server.lock().saving.is_some() {
            sleep(Duration::from_millis(20)).await; // 취소한 백업이 만들던 파일을 지우는 중
        }
        if stopped {
            return true;
        }
        let mut s = server.lock();
        s.can_force_stop = true;
        s.error = Some(Friendly::new(
            "서버가 60초 안에 꺼지지 않았습니다.",
            "월드를 저장하는 중일 수 있으니 조금 더 기다리세요. 강제 종료하면 최근 변경을 잃을 수 있습니다.",
        ));
        drop(s);
        self.changed.notify_one();
        false
    }

    pub fn force_stop(&self, id: &str) -> Result<()> {
        self.get(id)?.process.kill();
        Ok(())
    }

    pub fn send_command(&self, id: &str, command: &str) -> Result<()> {
        self.get(id)?.process.send(command);
        Ok(())
    }

    // ── 이름, 설정, 복제, 삭제 ──

    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        let server = self.get(id)?;
        let mut s = server.lock();
        if s.work.is_some() {
            return s.require_idle();
        }
        s.settle()?;
        s.info = store::rename(&s.info, name)?;
        self.changed.notify_one();
        Ok(())
    }

    pub fn settings(&self, id: &str) -> Result<Settings> {
        store::read_settings(&self.get(id)?.lock().info)
    }

    pub fn apply_settings(&self, id: &str, settings: Settings) -> Result<()> {
        let server = self.get(id)?;
        let mut s = server.lock();
        s.require_idle()?;
        s.settle()?;
        s.info = store::apply_settings(&s.info, settings)?;
        s.port = settings.port;
        self.changed.notify_one();
        Ok(())
    }

    pub async fn duplicate(self: &Arc<Self>, id: &str) -> Result<()> {
        let server = self.get(id)?;
        let _work = self.begin_work(&server, "복제하는 중")?;
        let (this, target) = (self.clone(), server.clone());
        let cancel = self.cancel_work.lock().unwrap().clone();
        let result = spawn_blocking(move || {
            target.settle()?;
            let info = target.lock().info.clone();
            this.store.duplicate(
                &info,
                |f| {
                    target.lock().work = Some(format!("복제하는 중 {:.0}%", f * 100.0));
                    this.changed.notify_one();
                },
                &cancel,
            )
        })
        .await?;
        match result {
            Ok(copy) => drop(self.add(copy)),
            Err(e) => server.lock().error = Some(e),
        }
        Ok(())
    }

    /// 확인은 화면이 먼저 받는다. `owner`는 앱 창의 핸들.
    pub async fn delete(&self, id: &str, owner: isize, with_backups: bool) -> Result<()> {
        let server = self.get(id)?;
        let _work = self.begin_work(&server, "삭제하는 중")?;
        // 백업을 먼저 보내야, 실패했을 때 서버가 목록에 남아 이유를 보고 다시 할 수 있다.
        if let Some(dir) = self.backup_dir(&server).filter(|dir| with_backups && dir.exists())
            && let Err(e) = recycle::send(&dir, owner).await
        {
            server.lock().error = Some(Friendly::new(
                format!("백업을 휴지통으로 보내지 못해 서버도 그대로 두었습니다. {}", e.cause),
                "백업 폴더를 열어 직접 지우거나, '백업도 휴지통으로 보내기'를 끄고 다시 삭제하세요.",
            ));
            return Ok(());
        }
        let folder = server.lock().info.folder.clone();
        match recycle::send(&folder, owner).await {
            Ok(()) => self.servers.lock().unwrap().retain(|s| s.id != server.id),
            Err(e) => server.lock().error = Some(e),
        }
        Ok(())
    }

    fn begin_work<'a>(&'a self, server: &'a Server, text: &str) -> Result<impl Drop + 'a> {
        let mut s = server.lock();
        self.require_open()?;
        s.require_idle()?;
        s.error = None;
        s.work = Some(text.into());
        self.changed.notify_one();
        Ok(Finally(|| {
            server.lock().work = None;
            self.changed.notify_one();
        }))
    }

    // ── 들어올 수 있는 사람 ──

    pub fn add_player(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if !whitelist::is_valid_nickname(name) {
            return Err(store::invalid_nickname());
        }
        let server = self.get(id)?;
        let mut s = server.lock();
        s.error = None;
        if s.state == State::Running {
            server.process.send(&format!("whitelist add {name}"));
        } else if !s.players.iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
            s.info.pending_whitelist.push(name.into());
            store::save(&s.info)?;
            s.refresh_players()?;
        }
        self.changed.notify_one();
        Ok(())
    }

    pub fn remove_player(&self, id: &str, name: &str) -> Result<()> {
        let server = self.get(id)?;
        let mut s = server.lock();
        let before = s.info.pending_whitelist.len();
        s.info.pending_whitelist.retain(|p| p != name);
        if s.info.pending_whitelist.len() != before {
            store::save(&s.info)?;
            s.refresh_players()?;
            self.changed.notify_one();
        } else if s.state == State::Running && whitelist::is_valid_nickname(name) {
            server.process.send(&format!("whitelist remove {name}"));
        } else {
            return Err(Friendly::new("서버가 꺼져 있어 목록에서 뺄 수 없습니다.", "서버를 켠 뒤 다시 눌러 주세요."));
        }
        Ok(())
    }

    // ── 친구 초대 ──

    /// 인터넷에 열기 전에 꺼져 있는 보호 장치의 설명.
    pub fn open_risks(&self, id: &str) -> Result<Vec<&'static str>> {
        let folder = self.folder(id)?;
        let text = live_file::read_text(&folder.join("server.properties"))?;
        let is = |key, default: &str| properties::get(&text, key).unwrap_or(default).eq_ignore_ascii_case("true");
        let mut risks = vec![];
        if !is("online-mode", "true") {
            risks.push("정품 인증이 꺼져 있어, 누구나 다른 사람의 닉네임으로 들어올 수 있습니다.");
        }
        if !is("white-list", "false") {
            risks.push("화이트리스트가 꺼져 있어, 주소를 알아낸 사람은 누구나 들어올 수 있습니다.");
        }
        Ok(risks)
    }

    pub async fn invite(&self, id: &str) -> Result<()> {
        let server = self.get(id)?;
        let cancel = CancellationToken::new();
        let (port, java) = {
            let mut s = server.lock();
            if s.state != State::Running || s.invite.is_some() {
                return Ok(());
            }
            s.error = None;
            s.invite = Some(("준비하는 중".into(), cancel.clone()));
            (s.port, java::executable(&self.paths, s.info.java_release))
        };
        self.changed.notify_one();
        let step = |text: &str| {
            if let Some((step, _)) = &mut server.lock().invite {
                *step = text.into();
            }
            self.changed.notify_one();
        };
        let open = async {
            step("공유기에서 포트를 여는 중");
            let address = self.upnp.open(port).await?;
            step("Windows 방화벽을 확인하는 중입니다. 변경을 허용할지 묻는 창이 뜨면 '예'를 누르세요");
            firewall::allow(&java).await?;
            Ok(address)
        };
        let result = tokio::select! {
            result = open => Some(result),
            _ = cancel.cancelled() => None,
        };
        if !matches!(result, Some(Ok(_))) {
            self.upnp.close(port).await;
        }
        let mut s = server.lock();
        s.invite = None;
        match result {
            Some(Ok(address)) if s.state == State::Running => s.public_address = Some(address),
            Some(Err(e)) => s.error = Some(e),
            _ => {}
        }
        self.changed.notify_one();
        Ok(())
    }

    pub fn cancel_invite(&self, id: &str) -> Result<()> {
        if let Some((_, cancel)) = &self.get(id)?.lock().invite {
            cancel.cancel();
        }
        Ok(())
    }

    // ── 앱 업데이트 ──

    /// 새 버전이 있으면 true.
    pub async fn check_update(&self) -> Result<bool> {
        let found = self.updater.check(&self.version).await?;
        let any = found.is_some();
        self.set_found(found);
        Ok(any)
    }

    fn set_found(&self, found: Option<Update>) {
        self.update.lock().unwrap().found = found;
        self.changed.notify_one();
    }

    /// 새 설치 파일을 받아 위치를 돌려준다. 돌려준 뒤에는 서버를 켤 수 없으며, 설치를 시작하지 못했으면 `reopen`을 부른다.
    pub async fn prepare_update(&self) -> Result<PathBuf> {
        self.require_all_idle()?;
        let Some(update) = self.update.lock().unwrap().found.clone() else {
            return Err(Friendly::new("받을 새 버전이 없습니다.", "업데이트 확인을 다시 누르세요."));
        };
        let set = |progress| {
            self.update.lock().unwrap().progress = progress;
            self.changed.notify_one();
        };
        {
            let mut state = self.update.lock().unwrap();
            if state.progress.is_some() {
                return Err(Friendly::new("이미 업데이트를 받는 중입니다.", "잠시 기다려 주세요."));
            }
            state.progress = Some(0.0);
        }
        let _done = Finally(|| set(None));
        let file = self.updater.download(&update, &self.paths.root.join("update"), &|f| set(Some(f))).await?;
        // 먼저 막고 나서 확인해야, 받는 동안이나 확인 직후에 켠 서버를 놓치지 않는다.
        self.closing.store(true, SeqCst);
        if let Err(e) = self.require_all_idle() {
            self.reopen();
            return Err(e);
        }
        self.close_ports().await;
        Ok(file)
    }

    pub fn reopen(&self) {
        self.closing.store(false, SeqCst);
        *self.cancel_work.lock().unwrap() = CancellationToken::new();
    }

    fn require_all_idle(&self) -> Result<()> {
        let idle =
            self.creating.lock().unwrap().is_none() && self.all().iter().all(|s| s.lock().require_idle().is_ok());
        if idle {
            return Ok(());
        }
        Err(Friendly::new(
            "켜져 있는 서버나 진행 중인 작업이 있어 업데이트하지 않았습니다.",
            "서버를 모두 끄고 작업이 끝난 뒤 다시 누르세요.",
        ))
    }

    // ── 닫기 ──

    /// 앱을 닫기 전에 모든 서버를 저장하고 끈다. 꺼지지 않은 서버가 있으면 false.
    pub async fn shutdown(&self) -> bool {
        self.closing.store(true, SeqCst);
        self.cancel_work.lock().unwrap().cancel(); // 복제와 만들기는 취소하고, 삭제는 끝나기를 기다린다.
        self.changed.notify_one();
        let mut all_stopped = true;
        let servers = self.all();
        for stopped in join_all(servers.iter().map(|s| self.stop_server(s))).await {
            all_stopped &= stopped;
        }
        if !all_stopped {
            self.reopen();
            return false;
        }
        while self.creating.lock().unwrap().is_some() || servers.iter().any(|s| s.lock().require_idle().is_err()) {
            sleep(Duration::from_millis(50)).await;
        }
        self.close_ports().await;
        true
    }

    // ── 내부 ──

    fn require_open(&self) -> Result<()> {
        if self.closing.load(SeqCst) {
            return Err(Friendly::new("앱을 닫거나 업데이트하는 중입니다.", "앱이 다시 켜진 뒤 시도하세요."));
        }
        Ok(())
    }

    fn all(&self) -> Vec<Arc<Server>> {
        self.servers.lock().unwrap().clone()
    }

    fn get(&self, id: &str) -> Result<Arc<Server>> {
        let servers = self.servers.lock().unwrap();
        servers.iter().find(|s| s.id == id).cloned().ok_or_else(|| {
            Friendly::new("그 서버를 찾지 못했습니다.", "이미 삭제됐을 수 있습니다. 목록에서 다시 골라 주세요.")
        })
    }

    fn add(self: &Arc<Self>, info: ServerInfo) -> Arc<Server> {
        let (events, received) = mpsc::unbounded_channel();
        let mut inner = Inner {
            state: State::Stopped,
            port: store::read_port(&info.folder),
            work: None,
            saving: None,
            backups: 0,
            error: None,
            players: vec![],
            can_force_stop: false,
            public_address: None,
            invite: None,
            console: Console::default(),
            info,
        };
        inner.error = inner.refresh_players().err();
        let id = inner.info.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let server = Arc::new(Server { id, process: ServerProcess::new(events), inner: Mutex::new(inner) });
        self.servers.lock().unwrap().push(server.clone());
        tokio::spawn(follow(self.clone(), server.clone(), received));
        self.changed.notify_one();
        server
    }

    /// 닫지 못한 포트는 기록에 남아 다음에 앱을 켤 때 닫으므로 오래 기다리지 않는다.
    async fn close_ports(&self) {
        let _ = timeout(CLOSE_PORTS_TIMEOUT, self.upnp.close_all()).await;
    }

    async fn keep_ports_open(self: Arc<Self>) {
        self.upnp.close_all().await; // 지난번에 비정상 종료돼 남은 것
        let lost = Friendly::new(
            "공유기에서 포트를 계속 열어 두지 못해 친구 접속이 끊길 수 있습니다.",
            "잠시 뒤 다시 시도합니다. 친구가 들어오지 못하면 서버를 껐다 켜고 친구 초대를 다시 누르세요.",
        );
        loop {
            sleep(RENEW_EVERY).await;
            for server in self.all() {
                let port = match &*server.lock() {
                    s if s.public_address.is_some() => s.port,
                    _ => continue,
                };
                let renewed = self.upnp.open(port).await;
                let stopped = {
                    let mut s = server.lock();
                    match renewed {
                        _ if s.public_address.is_none() => true,
                        Ok(address) => {
                            if s.public_address.as_ref() != Some(&address) {
                                s.public_address = Some(address);
                                s.error = Some(Friendly::new(
                                    "집의 인터넷 주소가 바뀌었습니다.",
                                    "친구에게 새 주소를 다시 보내 주세요.",
                                ));
                            } else if s.error.as_ref() == Some(&lost) {
                                s.error = None;
                            }
                            false
                        }
                        Err(_) => {
                            s.error = Some(lost.clone());
                            false
                        }
                    }
                };
                if stopped {
                    self.upnp.close(port).await;
                }
                self.changed.notify_one();
            }
        }
    }
}

/// 서버 프로세스에서 온 소식을 순서대로 상태에 반영한다.
async fn follow(app: Arc<Controller>, server: Arc<Server>, mut events: mpsc::UnboundedReceiver<Event>) {
    let mut batch = Vec::new();
    while events.recv_many(&mut batch, 500).await > 0 {
        let mut whitelist_changed = false;
        {
            let mut s = server.lock();
            for event in batch.drain(..) {
                match event {
                    Event::Line(line) => {
                        whitelist_changed |= line.to_ascii_lowercase().contains("whitelist");
                        s.console.push(upnp::hide_ips(&line));
                    }
                    Event::Problem(problem) => s.error = Some(problem),
                    Event::State(state) => {
                        s.state = state;
                        if state == State::Running {
                            for name in &s.info.pending_whitelist {
                                server.process.send(&format!("whitelist add {name}"));
                            }
                            tokio::spawn(app.clone().back_up_on_start(server.clone()));
                        } else {
                            s.cancel_saving();
                        }
                        if state == State::Stopped {
                            s.can_force_stop = false;
                            s.public_address = None;
                            if let Some((_, invite)) = &s.invite {
                                invite.cancel();
                            }
                            let (upnp, port) = (app.upnp.clone(), s.port);
                            tokio::spawn(async move { upnp.close(port).await });
                        }
                    }
                }
            }
        }
        if whitelist_changed {
            let server = server.clone();
            let _ = spawn_blocking(move || {
                let mut s = server.lock();
                if let Err(e) = s.refresh_players() {
                    s.error = Some(e);
                }
            })
            .await;
        }
        app.changed.notify_one();
    }
}

async fn join_all<T>(futures: impl Iterator<Item = impl Future<Output = T>>) -> Vec<T> {
    let mut futures: Vec<_> = futures.map(|f| (Box::pin(f), None)).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (future, done) in &mut futures {
            if done.is_none() {
                match future.as_mut().poll(cx) {
                    std::task::Poll::Ready(value) => *done = Some(value),
                    std::task::Poll::Pending => pending = true,
                }
            }
        }
        if pending { std::task::Poll::Pending } else { std::task::Poll::Ready(()) }
    })
    .await;
    futures.into_iter().filter_map(|(_, done)| done).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_survives_missed_notifications() {
        let mut console = Console::default();
        for i in 0..1500 {
            console.push(i.to_string());
        }
        let page = console.since(0);
        assert_eq!((page.first, page.next, page.lines.len(), page.lines[0].as_str()), (500, 1500, 1000, "500"));
        assert_eq!(console.since(1498).lines, ["1498", "1499"]);
        assert!(console.since(1500).lines.is_empty());
        console.lines.clear(); // 서버를 다시 켜면 옛 줄만 사라지고 번호는 이어진다.
        console.push("new".into());
        let page = console.since(1500);
        assert_eq!((page.first, page.next, page.lines.as_slice()), (1500, 1501, &["new".to_owned()][..]));
    }
}
