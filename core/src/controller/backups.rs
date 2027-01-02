//! 백업과 되돌리기. 켜진 서버는 저장을 멈추게 한 뒤 복사하고 다시 켠다.

use std::sync::atomic::AtomicBool;

use super::*;
use crate::{
    backup::{self, Backup, Job, Reason},
    java::random_hex,
};

const SAVE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_NAME: usize = 50;

#[derive(Debug, Serialize)]
pub struct BackupList {
    /// 최신순.
    pub items: Vec<Backup>,
    pub total: u64,
}

impl Controller {
    /// 백업한 적이 없으면 None.
    pub(super) fn backup_dir(&self, server: &Server) -> Option<PathBuf> {
        let id = server.lock().info.backup_id.clone()?;
        // 파일에서 읽은 값이라, 백업 폴더 밖을 가리키면 없는 것으로 친다.
        let valid = !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit());
        valid.then(|| self.paths.backups().join(id))
    }

    fn new_backup_dir(&self, server: &Server) -> Result<PathBuf> {
        if let Some(dir) = self.backup_dir(server) {
            return Ok(dir);
        }
        let mut s = server.lock();
        let id = random_hex(8);
        let info = ServerInfo { backup_id: Some(id.clone()), ..s.info.clone() };
        store::save(&info)?;
        s.info = info;
        Ok(self.paths.backups().join(id))
    }

    pub fn backups(&self, id: &str) -> Result<BackupList> {
        let items = self.backup_dir(&*self.get(id)?).map(|dir| backup::list(&dir)).unwrap_or_default();
        Ok(BackupList { total: items.iter().map(|b| b.size).sum(), items })
    }

    /// 백업 하나를 휴지통으로 보낸다. 확인은 화면이 먼저 받는다.
    pub async fn delete_backup(&self, id: &str, file: &str, owner: isize) -> Result<()> {
        let server = self.get(id)?;
        {
            let s = server.lock();
            self.require_open()?;
            if s.work.is_some() || s.saving.is_some() {
                return Err(Friendly::new("백업하거나 다른 작업을 하는 중입니다.", "끝난 뒤 다시 시도하세요."));
            }
        }
        // 목록에 있는 이름만 지워, 백업 폴더 밖의 파일을 건드리지 않는다.
        let dir = self.backup_dir(&server).unwrap_or_default();
        if backup::list(&dir).iter().any(|b| b.file == file) {
            recycle::send(&dir.join(file), owner).await.map_err(|_| {
                Friendly::new(
                    "백업을 휴지통으로 보내지 못해 그대로 두었습니다.",
                    "백업 파일을 연 프로그램을 닫고 다시 시도하세요. 백업이 휴지통보다 크면 백업 폴더를 열어 직접 지우세요.",
                )
            })?;
        }
        server.lock().backups += 1;
        self.changed.notify_one();
        Ok(())
    }

    /// 탐색기로 열 백업 폴더.
    pub fn backup_folder(&self, id: &str) -> Result<PathBuf> {
        let dir = self.new_backup_dir(&*self.get(id)?)?;
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// 사용자가 누른 백업.
    pub async fn back_up(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.chars().count() > MAX_NAME {
            return Err(Friendly::new("백업 이름이 너무 깁니다.", format!("{MAX_NAME}자 이하로 줄이세요.")));
        }
        let server = self.get(id)?;
        if server.lock().state == State::Running {
            return self.back_up_live(&server, name, Reason::Manual).await;
        }
        let _work = self.begin_work(&server, "백업하는 중")?;
        self.back_up_stopped(&server, name, Reason::Manual).await
    }

    /// 서버가 켜질 때마다. 실패해도 서버는 계속 켜 둔다.
    pub(super) async fn back_up_on_start(self: Arc<Self>, server: Arc<Server>) {
        let Err(e) = self.back_up_live(&server, "", Reason::Auto).await else { return };
        let mut s = server.lock();
        // 켜자마자 끄거나 직접 백업을 눌러 못 한 것은 알릴 일이 아니다.
        if s.state == State::Running && s.saving.is_none() {
            s.error = Some(Friendly::new(format!("자동 백업을 만들지 못했습니다. {}", e.cause), e.fix));
            drop(s);
            self.changed.notify_one();
        }
    }

    async fn back_up_live(&self, server: &Arc<Server>, name: &str, reason: Reason) -> Result<()> {
        let cancel = CancellationToken::new();
        {
            let mut s = server.lock();
            self.require_open()?;
            if s.state != State::Running || s.work.is_some() || s.saving.is_some() {
                return Err(Friendly::new("이미 백업하거나 다른 작업을 하는 중입니다.", "끝난 뒤 다시 시도하세요."));
            }
            s.saving = Some(("백업하는 중".into(), cancel.clone()));
        }
        self.changed.notify_one();
        let _done = Finally(|| {
            let mut s = server.lock();
            s.saving = None;
            s.backups += 1;
            drop(s);
            self.changed.notify_one();
        });
        let dir = self.new_backup_dir(server)?;

        let copied = {
            let mut lines = server.process.listen();
            let was_saving = AtomicBool::new(true);
            // 어떻게 끝나든 저장을 다시 켠다. 사용자가 꺼 둔 것이면 그대로 둔다.
            let _resume = Finally(|| {
                if was_saving.load(SeqCst) {
                    server.process.send("minecraft:save-on");
                }
            });
            server.process.send("minecraft:save-off");
            let on = answer(&mut lines, SAVE_TIMEOUT, &cancel, |line| match line {
                "Automatic saving is now disabled" => Some(true),
                "Saving is already turned off" => Some(false),
                _ => None,
            });
            was_saving.store(on.await?, SeqCst);
            server.process.send("minecraft:save-all flush");
            let saved = answer(&mut lines, SAVE_TIMEOUT, &cancel, |line| match line {
                "Saved the game" => Some(true),
                _ => line.starts_with("Unable to save the game").then_some(false),
            });
            if !saved.await? {
                return Err(Friendly::new(
                    "서버가 월드를 저장하지 못해 백업하지 않았습니다.",
                    "디스크 공간이 남아 있는지 확인하고 콘솔에서 오류를 확인하세요.",
                ));
            }
            self.run_backup(server, dir.clone(), name, reason, true, cancel.clone()).await?
        };
        self.verify(server, copied, cancel).await?;
        if reason == Reason::Auto {
            spawn_blocking(move || backup::prune(&dir)).await?;
        }
        Ok(())
    }

    /// 부르는 쪽이 `work`를 맡아 둔 꺼진 서버.
    async fn back_up_stopped(&self, server: &Arc<Server>, name: &str, reason: Reason) -> Result<()> {
        let cancel = self.cancel_work.lock().unwrap().clone();
        let target = server.clone();
        spawn_blocking(move || target.settle()).await??;
        let dir = self.new_backup_dir(server)?;
        let copied = self.run_backup(server, dir, name, reason, false, cancel.clone()).await?;
        self.verify(server, copied, cancel).await?;
        server.lock().backups += 1;
        Ok(())
    }

    async fn run_backup(
        &self,
        server: &Arc<Server>,
        dir: PathBuf,
        name: &str,
        reason: Reason,
        live: bool,
        cancel: CancellationToken,
    ) -> Result<backup::Copied> {
        let progress = self.progress(server, "백업하는 중");
        let (info, name) = (server.lock().info.clone(), name.to_owned());
        spawn_blocking(move || {
            backup::copy(&Job {
                info: &info,
                dir: &dir,
                name: &name,
                reason,
                live,
                progress: &progress,
                cancel: &cancel,
            })
        })
        .await?
    }

    async fn verify(&self, server: &Arc<Server>, copied: backup::Copied, cancel: CancellationToken) -> Result<()> {
        let progress = self.progress(server, "백업을 확인하는 중");
        spawn_blocking(move || copied.verify(&progress, &cancel)).await??;
        Ok(())
    }

    /// 진행률을 지금 하는 일의 설명에 적는다.
    fn progress(&self, server: &Arc<Server>, text: &'static str) -> impl Fn(f64) + Send + use<> {
        let (server, changed) = (server.clone(), self.changed.clone());
        move |f| {
            let step = format!("{text} {:.0}%", f * 100.0);
            let mut s = server.lock();
            match &mut *s {
                Inner { saving: Some((text, _)), .. } | Inner { work: Some(text), .. } => *text = step,
                _ => return,
            }
            drop(s);
            changed.notify_one();
        }
    }

    /// 접속한 사람 수. 꺼져 있거나 서버가 대답하지 않으면 None.
    pub async fn online(&self, id: &str) -> Result<Option<u32>> {
        let server = self.get(id)?;
        if server.lock().state != State::Running {
            return Ok(None);
        }
        let mut lines = server.process.listen();
        server.process.send("minecraft:list");
        let count = |line: &str| line.strip_prefix("There are ")?.split(' ').next()?.parse().ok();
        Ok(answer(&mut lines, Duration::from_secs(3), &CancellationToken::new(), count).await.ok())
    }

    /// 확인은 화면이 먼저 받는다. `restart`면 켜진 서버를 끄고, 되돌린 뒤 다시 켠다.
    pub async fn restore(&self, id: &str, file: &str, everything: bool, restart: bool) -> Result<()> {
        let server = self.get(id)?;
        let was_open = {
            let mut s = server.lock();
            self.require_open()?;
            let ready = match s.state {
                State::Running => restart && s.work.is_none(),
                State::Stopped => s.require_idle().is_ok(),
                _ => false,
            };
            if !ready {
                return Err(Friendly::new(
                    "그사이 서버의 상태가 바뀌어 되돌리지 않았습니다.",
                    "서버의 상태를 확인하고 다시 누르세요.",
                ));
            }
            s.error = None;
            s.work = Some("되돌릴 준비를 하는 중".into());
            s.public_address.is_some()
        };
        self.changed.notify_one();
        let work = Finally(|| {
            server.lock().work = None;
            self.changed.notify_one();
        });

        // 서버를 끄기 전에 알 수 있는 문제를 먼저 거른다.
        let dir = self.backup_dir(&server).unwrap_or_default();
        let (wanted, target) = (file.to_owned(), server.clone());
        let chosen = spawn_blocking(move || {
            let chosen = backup::list(&dir).into_iter().find(|b| b.file == wanted).ok_or_else(|| {
                Friendly::new("그 백업을 찾지 못했습니다.", "백업 폴더에서 지웠는지 확인하고 다른 백업을 고르세요.")
            })?;
            let info = target.lock().info.clone();
            restore::check(&info, &chosen.manifest, everything)?;
            backup::require_space(&dir, backup::needed(&info.folder)? + chosen.manifest.bytes)?;
            Ok::<_, Friendly>((dir.join(&chosen.file), chosen.manifest))
        })
        .await??;
        let risks = self.open_risks(id)?;

        if !self.stop_server(&server).await {
            return Ok(()); // 이유와 강제 종료 버튼은 서버 화면에 나온다.
        }
        while server.lock().state != State::Stopped {
            sleep(Duration::from_millis(20)).await;
        }
        let result = self.restore_stopped(&server, chosen, everything).await;
        drop(work);
        if restart && !self.closing.load(SeqCst) {
            // 되돌리지 못했어도 월드는 그대로이니, 켜져 있던 서버는 다시 켠다.
            self.start(id).await?;
            if was_open {
                self.reopen_invite(&server, &risks).await?;
            }
        }
        result
    }

    async fn restore_stopped(
        &self,
        server: &Arc<Server>,
        (zip, manifest): (PathBuf, backup::Manifest),
        everything: bool,
    ) -> Result<()> {
        self.back_up_stopped(server, "", Reason::BeforeRestore).await.map_err(|e| {
            Friendly::new(format!("지금 상태를 먼저 백업하지 못해 되돌리지 않았습니다. {}", e.cause), e.fix)
        })?;
        let cancel = self.cancel_work.lock().unwrap().clone();
        let (target, progress) = (server.clone(), self.progress(server, "되돌리는 중"));
        spawn_blocking(move || {
            let info = target.lock().info.clone();
            restore::restore(&info, &zip, &manifest, everything, &progress, &cancel)?;
            target.lock().reload()
        })
        .await?
    }

    async fn reopen_invite(&self, server: &Arc<Server>, risks_before: &[&str]) -> Result<()> {
        loop {
            match server.lock().state {
                State::Running => break,
                State::Starting => {}
                _ => return Ok(()),
            }
            sleep(Duration::from_millis(100)).await;
        }
        // 옛 설정으로 돌아가며 보호 장치가 꺼졌으면, 처음 열 때처럼 사용자가 확인해야 한다.
        if self.open_risks(&server.id)?.iter().any(|r| !risks_before.contains(r)) {
            server.lock().error = Some(Friendly::new(
                "되돌린 설정에서 정품 인증이나 화이트리스트가 꺼져 있어 친구 초대를 다시 열지 않았습니다.",
                "설정을 확인한 뒤 친구 초대를 다시 누르세요.",
            ));
            self.changed.notify_one();
            return Ok(());
        }
        self.invite(&server.id).await
    }
}

/// 명령의 결과가 나올 때까지 기다린다.
async fn answer<T>(
    lines: &mut mpsc::UnboundedReceiver<String>,
    limit: Duration,
    cancel: &CancellationToken,
    pick: impl Fn(&str) -> Option<T>,
) -> Result<T> {
    let found = async {
        while let Some(line) = lines.recv().await {
            if let Some(found) = pick(&line) {
                return Some(found);
            }
        }
        None
    };
    tokio::select! {
        _ = cancel.cancelled() => Err(backup::cancelled()),
        found = timeout(limit, found) => found.ok().flatten().ok_or_else(|| {
            Friendly::new(
                "서버가 저장을 마쳤다고 알리지 않아 백업하지 않았습니다.",
                "서버가 바쁠 수 있으니 잠시 뒤 다시 하거나, 서버를 끄고 백업하세요.",
            )
        }),
    }
}
