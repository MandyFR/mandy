#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bindings;
mod config;
mod diagnostics;
mod hardware;
mod pcsetup;
mod process;
mod runtimes;
mod settings;
mod stats;
mod updater;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use config::{Config, LaunchOptions, validate_path};
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Manager, State, WindowEvent, async_runtime};

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<()>>,
    runner: process::Runner,
    /// The full game file check is running (PLAY waits for it).
    file_check: Arc<AtomicBool>,
    /// Asks the running full check to stop.
    file_check_cancel: Arc<AtomicBool>,
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    app_version: String,
    config: Config,
    config_path: PathBuf,
    default_launch: LaunchOptions,
    definitions: Vec<settings::Definition>,
    notice: Option<String>,
}

#[tauri::command]
fn bootstrap(state: State<'_, Launcher>) -> Bootstrap {
    let (config, notice) = match Config::load(&state.base) {
        Ok(config) => (config, None),
        Err(error) => (Config::initial(&state.base), Some(format!("{error:#}"))),
    };
    Bootstrap {
        app_version: updater::CURRENT_VERSION.to_owned(),
        config,
        config_path: state.base.join("launcher-config.json"),
        default_launch: LaunchOptions::default(),
        definitions: settings::definitions(),
        notice,
    }
}

#[tauri::command]
fn hardware_info() -> hardware::Hardware {
    hardware::detect()
}

/// The launcher's record of the last runs (launcher-stats.json): the Play page's Pipelines card.
#[tauri::command]
fn launcher_stats(state: State<'_, Launcher>) -> stats::Stats {
    stats::load(&state.base)
}

#[tauri::command]
fn check_path(key: String, path: PathBuf) -> Reply<()> {
    reply(validate_path(&key, &path))
}

#[tauri::command]
fn save_config(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config.save(&state.base))
}

#[tauri::command]
fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config::data_dir(&data_dir).and_then(|dir| settings::load(&dir)))
}

#[tauri::command]
fn save_settings(state: State<'_, Launcher>, data_dir: PathBuf, changes: Values) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config::data_dir(&data_dir).and_then(|dir| settings::save(&dir, &changes)))
}

#[tauri::command]
fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::load(&target))
}

#[tauri::command]
fn save_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    bindings: bindings::Bindings,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::save(&target, bindings))
}

#[tauri::command]
fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::save(&target, bindings::Bindings::default()))
}

#[tauri::command]
fn start_process(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    kind: process::Kind,
    changes: Values,
    diagnostic: Option<bool>,
) -> Reply<()> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| "Runtime installation is in progress".to_owned())?;
    if state.file_check.load(Ordering::SeqCst) {
        return Err("The game files are being checked: wait until the check ends, or cancel it in PC Setup.".to_owned());
    }
    let _settings = state.settings_io.lock().unwrap();
    reply(state.runner.start(app, &state.base, config, kind, changes, diagnostic.unwrap_or(false)))
}

/// Mandy's "Copy my info": the launcher, the PC, the options PLAY passes and the game folder's state, as text.
#[tauri::command]
async fn copy_info(state: State<'_, Launcher>, config: Config, diagnostic: bool) -> Reply<String> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || diagnostics::collect_info(&config, &base, diagnostic))
        .await
        .map_err(|error| error.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedLogs {
    path: PathBuf,
    /// Why leonida.exe made no zip (the zip then holds the launcher's files only).
    warning: Option<String>,
}

/// Mandy's "Save logs for a bug report": `leonida.exe zip-logs` with the launcher's own files added, then Explorer
/// on the zip.
#[tauri::command]
async fn save_logs(state: State<'_, Launcher>, config: Config, diagnostic: bool) -> Reply<SavedLogs> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let (path, warning) = diagnostics::save_logs(&config, &base, diagnostic)?;
            diagnostics::reveal(&path)?;
            Ok(SavedLogs { path, warning })
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The full check of the game's files: every file's SHA-256 against the manifest, in the background, with its
/// progress as `gamefiles-progress` events; the result goes to the logs folder too (Copy my info reads it).
#[tauri::command]
async fn check_game_files(app: AppHandle, state: State<'_, Launcher>, config: Config) -> Reply<diagnostics::FullCheck> {
    if state.runner.busy() {
        return Err("Close the game first: the check reads the files it uses.".to_owned());
    }
    if state.file_check.swap(true, Ordering::SeqCst) {
        return Err("The game files are already being checked.".to_owned());
    }
    state.file_check_cancel.store(false, Ordering::SeqCst);
    let (running, cancel, base) = (state.file_check.clone(), state.file_check_cancel.clone(), state.base.clone());
    let result = async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let mut shown = Instant::now();
        let result = diagnostics::full_check(&config.paths.game_dir, diagnostics::manifest(), &cancel, |progress| {
            if shown.elapsed().as_millis() >= 200 || progress.done_files == progress.total_files {
                shown = Instant::now();
                let _ = app.emit("gamefiles-progress", progress);
            }
        });
        if matches!(result.state, "ok" | "bad") {
            let logs = base.join("logs");
            let _ = fs::create_dir_all(&logs)
                .and_then(|()| fs::write(logs.join(diagnostics::FULL_CHECK_FILE), diagnostics::full_check_text(&result)));
        }
        result
    })
    .await
    .map_err(|error| error.to_string());
    running.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
fn cancel_game_files_check(state: State<'_, Launcher>) {
    state.file_check_cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn stop_process(state: State<'_, Launcher>) -> Reply<()> {
    reply(state.runner.stop())
}

#[tauri::command]
async fn runtime_status(leonida_exe: PathBuf) -> Reply<Vec<runtimes::Status>> {
    async_runtime::spawn_blocking(move || {
        let root = process::runtime_dir(&leonida_exe).ok();
        runtimes::list(root.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

fn runtime_operation(
    state: &Launcher,
    exe: &Path,
    action: impl FnOnce(&Path) -> Result<()>,
) -> Result<Vec<runtimes::Status>> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("An installation is already in progress"))?;
    ensure!(
        !state.runner.busy(),
        "Stop the current LEONIDA operation before installing runtimes"
    );
    let root = process::runtime_dir(exe)?;
    action(&root)?;
    Ok(runtimes::list(Some(&root)))
}

#[tauri::command]
async fn install_runtimes(
    app: AppHandle,
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
    id: Option<String>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &leonida_exe, |root| {
            runtimes::install(&app, root, id.as_deref())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_runtime(
    app: AppHandle,
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
    id: String,
    files: Vec<PathBuf>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &leonida_exe, |root| {
            runtimes::import(&app, root, &id, &files)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_update() -> Reply<updater::UpdateInfo> {
    async_runtime::spawn_blocking(|| reply(updater::check()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop Mandy before installing an update"
            );
            updater::install_and_restart(&app, &state.base, &leonida_exe)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Community links the launcher may open. Only these fixed URLs are accepted.
const COMMUNITY_LINKS: &[(&str, &str)] = &[
    ("mandy-releases", "https://git.leonida.now/leonida/mandy/releases"),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
];

/// The folder `leonida.exe` runs from (its runtimes, the MFG ini), or the
/// launcher's own folder when leonida.exe is not chosen yet.
fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.leonida_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
async fn pc_checks(state: State<'_, Launcher>, config: Config, console: String, texture: String) -> Reply<Vec<pcsetup::Check>> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || pcsetup::run_checks(&config, &root, &console, &texture))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn pc_fix(state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    let root = runtime_root(&state, &config);
    let result = async_runtime::spawn_blocking(move || pcsetup::apply(&id, &config, &root))
        .await
        .map_err(|error| error.to_string())?;
    reply(result)
}

/// What the game would find for frame generation with these settings (`leonida.exe fg-tools --json`); null when
/// this leonida.exe cannot say.
#[tauri::command]
async fn fg_tools(state: State<'_, Launcher>, config: Config) -> Reply<Option<serde_json::Value>> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || process::fg_tools(&config, &root).ok().flatten())
        .await
        .map_err(|error| error.to_string())
}

/// The settings `leonida.exe recommend` proposes for this PC; `action` "apply" or "decline" answers it.
#[tauri::command]
async fn recommend(state: State<'_, Launcher>, config: Config, action: String) -> Reply<Option<serde_json::Value>> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || process::recommend(&config, &root, &action))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Vec<pcsetup::SaveSource> {
    pcsetup::find_saves(&data_dir, extra.as_deref())
}

#[tauri::command]
fn import_saves(state: State<'_, Launcher>, source: PathBuf, data_dir: PathBuf) -> Reply<String> {
    let _settings = state.settings_io.lock().unwrap();
    reply(pcsetup::import_saves(&source, &data_dir))
}

#[tauri::command]
fn open_link(name: String) -> Reply<()> {
    reply((|| {
        let url = COMMUNITY_LINKS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, url)| *url)
            .context("Unknown link")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(url)
            .spawn()
            .context("Opening the link in your browser")?;
        Ok(())
    })())
}

/// Mandy's "Clear shader cache": everything made so far in the cache folder (translated shaders, pipeline blobs,
/// precompile marks) goes, the saves and settings stay. Refused while the game runs, and for a folder that is
/// not a cache (the data folder, the game folder, a drive root, one holding the game's saves).
#[tauri::command]
fn clear_shader_cache(state: State<'_, Launcher>, config: config::Config) -> Reply<u64> {
    let _guard = state.operations.lock().unwrap_or_else(|e| e.into_inner());
    reply((|| {
        anyhow::ensure!(!state.runner.busy(), "Close the game first: its cache is in use.");
        let cache = &config.paths.cache_dir;
        anyhow::ensure!(cache.is_absolute() && cache.parent().is_some(), "The cache folder is not set.");
        let same = |other: &std::path::Path| {
            !other.as_os_str().is_empty()
                && (fs::canonicalize(other).ok() == fs::canonicalize(cache).ok() || other.starts_with(cache))
        };
        anyhow::ensure!(
            !same(&config.paths.data_dir) && !same(&config.paths.game_dir) && !cache.join("7952987A").exists(),
            "The cache folder holds the saves or the game: nothing was deleted."
        );
        if !cache.is_dir() {
            return Ok(0);
        }
        let mut freed = 0u64;
        for entry in fs::read_dir(cache)?.flatten() {
            let path = entry.path();
            freed += dir_size(&path);
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                fs::remove_dir_all(&path).with_context(|| format!("Deleting {}", path.display()))?;
            } else {
                fs::remove_file(&path).with_context(|| format!("Deleting {}", path.display()))?;
            }
        }
        Ok(freed)
    })())
}

fn dir_size(path: &std::path::Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| dir_size(&e.path()))
            .sum(),
        Ok(meta) => meta.len(),
        Err(_) => 0,
    }
}

#[tauri::command]
fn open_logs(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        let logs = state.base.join("logs");
        fs::create_dir_all(&logs).context("Creating the logs folder")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(logs)
            .spawn()
            .context("Opening the logs folder")?;
        Ok(())
    })())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            updater::cleanup_old_launcher();
            let user_data = Path::new("F:/UserData");
            let portable = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned))
                .filter(|dir| dir.join("launcher-config.json").is_file());
            let base = if let Some(dir) = portable {
                dir
            } else if user_data.is_dir() {
                user_data.join("leonida-launcher")
            } else {
                app.path().app_config_dir()?
            };
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            app.manage(Launcher {
                base,
                operations: Arc::default(),
                settings_io: Arc::default(),
                runner: process::Runner::default(),
                file_check: Arc::default(),
                file_check_cancel: Arc::default(),
            });
            let window = &app.config().app.windows[0];
            tauri::WebviewWindowBuilder::from_config(app, window)?
                .data_directory(webview_data)
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                let _ = window.state::<Launcher>().runner.stop();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            clear_shader_cache,
            hardware_info,
            launcher_stats,
            check_path,
            save_config,
            load_settings,
            save_settings,
            load_bindings,
            save_bindings,
            reset_bindings,
            start_process,
            stop_process,
            copy_info,
            save_logs,
            check_game_files,
            cancel_game_files_check,
            runtime_status,
            install_runtimes,
            import_runtime,
            check_update,
            install_update,
            open_logs,
            open_link,
            pc_checks,
            pc_fix,
            fg_tools,
            recommend,
            find_saves,
            import_saves,
        ])
        .run(tauri::generate_context!())
        .expect("LEONIDA Launcher failed to start");
}
