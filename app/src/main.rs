#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{process::Command, sync::Arc, time::Duration};

use easyserver_core::{
    Friendly, Result,
    controller::{BackupList, ConsolePage, Controller, Snapshot},
    memory,
    paper::PaperVersion,
    paths::Paths,
    store::{CreateRequest, Settings},
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};

// 저장소 이름이 바뀌어도 GitHub이 새 주소로 보내 준다.
const REPO: &str = "https://api.github.com/repos/Reridy/EasyMinecraftServer";
const TITLE: &str = "ServerNook";
const EULA: &str = "https://www.minecraft.net/ko-kr/eula";

type App<'a> = State<'a, Arc<Controller>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MemoryInfo {
    total_gb: Option<u64>,
    recommended_gb: u32,
}

#[tauri::command]
fn snapshot(app: App) -> Snapshot {
    app.snapshot()
}

#[tauri::command]
fn console(app: App, id: &str, from: u64) -> Result<ConsolePage> {
    app.console(id, from)
}

#[tauri::command]
fn memory_info() -> MemoryInfo {
    let total = memory::read().map(|m| m.total);
    MemoryInfo {
        total_gb: total.map(|mb| (mb + 512) / 1024),
        recommended_gb: memory::recommended_mb(total.unwrap_or(0)) / 1024,
    }
}

#[tauri::command]
async fn versions(app: App<'_>) -> Result<Vec<PaperVersion>> {
    app.versions().await
}

#[tauri::command]
async fn version_note(app: App<'_>, version: String) -> Result<Option<String>> {
    app.version_note(&version).await
}

#[tauri::command]
async fn create(app: App<'_>, request: CreateRequest) -> Result<String> {
    app.create(request).await
}

#[tauri::command]
async fn start(app: App<'_>, id: String) -> Result<()> {
    app.start(&id).await
}

#[tauri::command]
async fn stop(app: App<'_>, id: String) -> Result<()> {
    app.stop(&id).await
}

#[tauri::command]
fn force_stop(app: App, id: &str) -> Result<()> {
    app.force_stop(id)
}

#[tauri::command]
fn send_command(app: App, id: &str, command: &str) -> Result<()> {
    app.send_command(id, command)
}

#[tauri::command(async)]
fn rename(app: App, id: &str, name: &str) -> Result<()> {
    app.rename(id, name)
}

#[tauri::command(async)]
fn settings(app: App, id: &str) -> Result<Settings> {
    app.settings(id)
}

#[tauri::command(async)]
fn apply_settings(app: App, id: &str, settings: Settings) -> Result<()> {
    app.apply_settings(id, settings)
}

#[tauri::command]
async fn duplicate(app: App<'_>, id: String) -> Result<()> {
    app.duplicate(&id).await
}

/// 휴지통 확인 창이 뒤에 숨지 않게 할 앱 창의 핸들.
fn owner(window: &WebviewWindow) -> isize {
    #[cfg(windows)]
    return window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    #[cfg(not(windows))]
    {
        let _ = window;
        0
    }
}

#[tauri::command]
async fn delete(app: App<'_>, window: WebviewWindow, id: String, with_backups: bool) -> Result<()> {
    app.delete(&id, owner(&window), with_backups).await
}

#[tauri::command]
async fn delete_backup(app: App<'_>, window: WebviewWindow, id: String, file: String) -> Result<()> {
    app.delete_backup(&id, &file, owner(&window)).await
}

#[tauri::command(async)]
fn backups(app: App, id: &str) -> Result<BackupList> {
    app.backups(id)
}

#[tauri::command]
async fn back_up(app: App<'_>, id: String, name: String) -> Result<()> {
    app.back_up(&id, &name).await
}

#[tauri::command]
async fn online(app: App<'_>, id: String) -> Result<Option<u32>> {
    app.online(&id).await
}

#[tauri::command]
async fn restore(app: App<'_>, id: String, file: String, everything: bool, restart: bool) -> Result<()> {
    app.restore(&id, &file, everything, restart).await
}

#[tauri::command(async)]
fn open_backups(app: App, id: &str) -> Result<()> {
    tauri_plugin_opener::open_path(app.backup_folder(id)?, None::<&str>).map_err(Friendly::unexpected)
}

#[tauri::command(async)]
fn add_player(app: App, id: &str, name: &str) -> Result<()> {
    app.add_player(id, name)
}

#[tauri::command(async)]
fn remove_player(app: App, id: &str, name: &str) -> Result<()> {
    app.remove_player(id, name)
}

#[tauri::command(async)]
fn open_risks(app: App, id: &str) -> Result<Vec<&'static str>> {
    app.open_risks(id)
}

#[tauri::command]
async fn invite(app: App<'_>, id: String) -> Result<()> {
    app.invite(&id).await
}

#[tauri::command]
fn cancel_invite(app: App, id: &str) -> Result<()> {
    app.cancel_invite(id)
}

#[tauri::command(async)]
fn open_folder(app: App, id: &str) -> Result<()> {
    tauri_plugin_opener::open_path(app.folder(id)?, None::<&str>).map_err(Friendly::unexpected)
}

#[tauri::command(async)]
fn open_eula() {
    let _ = tauri_plugin_opener::open_url(EULA, None::<&str>);
}

#[tauri::command]
async fn check_update(app: App<'_>) -> Result<bool> {
    app.check_update().await
}

/// 새 설치 파일을 받아 실행하고 앱을 닫는다. 설치가 끝나면 설치 프로그램이 앱을 다시 켠다.
#[tauri::command]
async fn install_update(app: App<'_>, handle: AppHandle) -> Result<()> {
    let installer = app.prepare_update().await?;
    // 조용히 설치(/P), 끝나면 앱 실행(/R), 바로 가기를 새로 만들지 않음(/UPDATE)
    if let Err(e) = Command::new(installer).args(["/P", "/R", "/UPDATE"]).spawn() {
        app.reopen();
        return Err(Friendly::new(
            format!("설치 프로그램을 실행하지 못했습니다: {e}"),
            "백신이 막았는지 확인하고 다시 시도하세요.",
        ));
    }
    handle.exit(0);
    Ok(())
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .setup(|app| {
            let repo = std::env::var("EASYSERVER_UPDATE_REPO").unwrap_or_else(|_| REPO.into());
            let router = std::env::var("EASYSERVER_UPNP_ROUTER").ok().and_then(|a| a.parse().ok());
            let version = app.package_info().version.to_string();
            let controller =
                tauri::async_runtime::block_on(async { Controller::new(Paths::from_env(), &version, &repo, router) });
            app.manage(controller.clone());

            let (handle, changes) = (app.handle().clone(), controller.clone());
            tauri::async_runtime::spawn(async move {
                loop {
                    changes.changed().await;
                    let _ = handle.emit("changed", ());
                    // 로그가 쏟아져도 화면이 멈추지 않게 모아서 알린다.
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            });
            tauri::async_runtime::spawn(async move {
                loop {
                    // 스스로 확인하다 실패한 것은 알리지 않는다. 직접 누르면 이유가 나온다.
                    let _ = controller.check_update().await;
                    tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            let WindowEvent::CloseRequested { api, .. } = event else { return };
            // 서버를 저장하고 끈 다음에 창을 닫는다.
            api.prevent_close();
            let window = window.clone();
            tauri::async_runtime::spawn(async move {
                let _ = window.set_title(&format!("{TITLE}: 서버를 저장하고 끄는 중"));
                if window.state::<Arc<Controller>>().shutdown().await {
                    window.app_handle().exit(0);
                } else {
                    let _ = window.set_title(TITLE);
                }
            });
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            console,
            memory_info,
            versions,
            version_note,
            create,
            start,
            stop,
            force_stop,
            send_command,
            rename,
            settings,
            apply_settings,
            duplicate,
            delete,
            delete_backup,
            backups,
            back_up,
            online,
            restore,
            open_backups,
            add_player,
            remove_player,
            open_risks,
            invite,
            cancel_invite,
            open_folder,
            open_eula,
            check_update,
            install_update,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = app {
        eprintln!("앱을 열지 못했습니다: {e}");
        std::process::exit(1);
    }
}
