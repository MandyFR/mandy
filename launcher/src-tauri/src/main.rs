// (The tests have a console: without one, each program they start opens a window of its own on the screen.)
#![cfg_attr(not(any(test, debug_assertions)), windows_subsystem = "windows")]

mod address_book;
#[cfg(target_os = "linux")]
mod bc250;
mod benchmark;
mod card_textures;
mod closing;
mod config;
mod device_removed;
mod diagnostics;
mod displays;
#[cfg(windows)]
mod dll_search;
mod drive;
mod foreground;
mod hardware;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod hungry;
#[cfg(target_os = "linux")]
mod linux;
mod live_count;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod mac_parts;
mod memory;
mod message;
mod mods;
mod moves;
mod my_reports;
mod native_engine;
mod page_file;
mod partial;
mod pcsetup;
mod place;
mod playtime;
mod process;
#[cfg(target_os = "linux")]
mod proton_setup;
mod rebar;
#[cfg(target_os = "linux")]
mod render;
mod replace;
mod report;
mod report_log;
mod runtimes;
mod scramble;
mod scrub;
mod seal;
mod selfinstall;
mod settings;
mod shortcuts;
#[cfg(any(windows, target_os = "linux"))]
#[cfg_attr(target_os = "linux", path = "single_instance_linux.rs")]
mod single_instance;
mod slow_mods;
mod start_check;
mod start_error;
mod stats;
mod textures;
mod updater;
mod video_memory;
#[cfg(windows)]
mod windows_log;
#[cfg(not(windows))]
mod wine;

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
// What runs a Windows program on this system, and opens things on its desktop.
#[cfg(target_os = "linux")]
use linux as host;
#[cfg(target_os = "macos")]
use mac as host;
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Manager, State, WindowEvent, async_runtime};

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<()>>,
    runner: process::Runner,
    benchmark: Arc<benchmark::Control>,
    /// The textures made ready ahead.
    textures: textures::Control,
    /// The full game file check is running (PLAY waits for it).
    file_check: Arc<AtomicBool>,
    /// Asks the running full check to stop.
    file_check_cancel: Arc<AtomicBool>,
    /// Asks PC Setup's fix under way to stop: the ones that download (Linux).
    fix_cancel: Arc<AtomicBool>,
    /// The report the window shows, the one that is sent or saved (`report.rs`).
    report: Arc<Mutex<Option<report::Report>>>,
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
    /// Whether the first start offers to install Mandy in its own folder (`selfinstall.rs`).
    self_install: selfinstall::Status,
    /// The games can be counted (`live_count.rs`): its switch is shown.
    live_count: bool,
    /// There are places to look for updates at (`address_book.rs`).
    knows_places: bool,
    /// A bug report can be sent (`report.rs`), not only saved.
    sends_reports: bool,
}

/// Off the window's thread: a first start reads the card's memory, which takes a second or two on Linux.
#[tauri::command(async)]
fn bootstrap(state: State<'_, Launcher>) -> Bootstrap {
    let (config, notice) = match Config::load(&state.base) {
        Ok(config) => (config, None),
        Err(error) => (Config::initial(&state.base), Some(format!("{error:#}"))),
    };
    let self_install = self_install_status(&config);
    Bootstrap {
        self_install,
        app_version: updater::CURRENT_VERSION.to_owned(),
        config,
        config_path: state.base.join("launcher-config.json"),
        default_launch: LaunchOptions::default(),
        definitions: settings::definitions(),
        notice,
        live_count: live_count::available(),
        knows_places: !address_book::nowhere(&state.base),
        sends_reports: report::can_send(),
    }
}

/// How long the drives are looked at for the game. The player may choose its folder meanwhile.
const GAME_SEARCH: std::time::Duration = std::time::Duration::from_secs(6);

/// The paths to change once the game is found on this PC's drives; null when it is not, or is known already.
#[tauri::command]
async fn find_game(state: State<'_, Launcher>, config: Config) -> Reply<Option<config::Paths>> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || config.found_game(&base, GAME_SEARCH)).await.map_err(|error| error.to_string())
}

/// How long is looked for the game around a folder just chosen: the player waits for the answer.
const NEAR_SEARCH: std::time::Duration = std::time::Duration::from_secs(3);

/// The folder with the whole game near `folder`, where that one does not hold it; null when it does, or none is near.
#[tauri::command]
async fn game_near(config: Config, folder: PathBuf) -> Reply<Option<PathBuf>> {
    let look = move || {
        let mut search = config::GameSearch::beside_the_launcher();
        search.skip_check |= diagnostics::file_check_skipped(&config.launch.advanced, None);
        search.until = Some(std::time::Instant::now() + NEAR_SEARCH);
        search.near(&folder)
    };
    async_runtime::spawn_blocking(look).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn hardware_info() -> Reply<hardware::Hardware> {
    async_runtime::spawn_blocking(hardware::detect).await.map_err(|error| error.to_string())
}

/// Whether the launcher's window, or a window it owns, is the foreground window: the starting focus of the front end's
/// motion budget and session clock (`foreground.rs`).
#[tauri::command]
fn window_is_foreground(window: tauri::WebviewWindow) -> Reply<bool> {
    foreground::is_foreground(&window)
}

/// The launcher's record of the last runs (launcher-stats.json): the Play page's Pipelines card.
#[tauri::command]
fn launcher_stats(state: State<'_, Launcher>) -> stats::Stats {
    stats::load(&state.base)
}

#[derive(Serialize)]
struct PrepareStatus {
    state: stats::PrepareState,
}

/// Whether the engine that is chosen has made what it needs on this PC. (Each has its own: who plays with one alone never
/// prepares the other.)
fn prepared(base: &Path, config: &Config) -> stats::PrepareState {
    if native_engine::chosen(config) {
        native_engine::state(config)
    } else {
        process::prepare_state_now(base, config, stats::Identity::of)
    }
}

/// Whether the installed leonida.exe has its pipelines made for this card and driver in the configured cache folder,
/// from the launcher's own record and that folder (the game has no read-only query for it). Async: it hashes the exe.
#[tauri::command]
async fn prepare_status(state: State<'_, Launcher>, config: Config) -> Reply<PrepareStatus> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        PrepareStatus { state: prepared(&base, &config) }
    })
    .await
    .map_err(|error| error.to_string())
}

/// The native engine as the window shows it: whether it can be chosen, and what it made on this PC.
#[tauri::command]
async fn native_engine(config: Config) -> Reply<native_engine::NativeEngine> {
    async_runtime::spawn_blocking(move || native_engine::look(&config, dir_size)).await.map_err(|error| error.to_string())
}

/// The textures made ready ahead for the native engine: what there is, and how far it is (`textures.rs`).
#[tauri::command]
async fn textures_ahead(state: State<'_, Launcher>, config: Config) -> Reply<textures::TexturesAhead> {
    let textures = state.textures.clone();
    async_runtime::spawn_blocking(move || textures.look(&config)).await.map_err(|error| error.to_string())
}

/// The textures the card unpacks itself: how large their cache is, and where (`card_textures.rs`).
#[tauri::command]
async fn card_textures(config: Config) -> Reply<card_textures::CardTextures> {
    async_runtime::spawn_blocking(move || card_textures::look(&config)).await.map_err(|error| error.to_string())
}

/// Deletes that cache, and says how many bytes it was.
#[tauri::command]
async fn clear_card_textures(state: State<'_, Launcher>, config: Config) -> Reply<u64> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _operation = state.operations.try_lock().map_err(|_| "Another operation is in progress".to_owned())?;
        reply((|| {
            ensure!(!a_game_runs(&state), "Close the game first");
            card_textures::delete(&config)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Begins to make them, or goes on: `textures-progress` events say how far it is.
#[tauri::command]
async fn start_textures(app: AppHandle, state: State<'_, Launcher>, config: Config, all: bool) -> Reply<()> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let _operation = state.operations.try_lock().map_err(|_| "Another operation is in progress".to_owned())?;
        reply((|| {
            // (A benchmark has moments without a game.)
            ensure!(!a_game_runs(&state) && !state.benchmark.active.load(Ordering::Acquire), "Close the game first");
            let tell = move |now| drop(app.emit("textures-progress", now));
            state.textures.start(config, all, updater::any_game_runs, tell)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn pause_textures(state: State<'_, Launcher>) -> Reply<()> {
    let textures = state.textures.clone();
    async_runtime::spawn_blocking(move || textures.pause()).await.map_err(|error| error.to_string())
}

/// Deletes what was made, and says how many bytes that were.
#[tauri::command]
async fn delete_textures(state: State<'_, Launcher>, config: Config) -> Reply<u64> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _operation = state.operations.try_lock().map_err(|_| "Another operation is in progress".to_owned())?;
        reply((|| {
            ensure!(!a_game_runs(&state), "Close the game first");
            state.textures.delete(&config)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn check_path(key: String, path: PathBuf) -> Reply<()> {
    reply(validate_path(&key, &path))
}

#[tauri::command]
fn save_config(state: State<'_, Launcher>, mut config: Config) -> Reply<()> {
    let _lock = state.settings_io.lock().unwrap();
    if let Some(saved) = Config::saved_in(&state.base) {
        config.keep_folders(&saved);
    }
    let counted = live_count::wanted(&state.base);
    reply(config.save(&state.base))?;
    // Whichever way the window turned it off or on: its notice, or the switch in SETTINGS.
    live_count::chosen(&state.base, counted, config.count_plays);
    Ok(())
}

#[tauri::command]
fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    // With the F1 menu's own options the launcher shows (`settings::with_menu`).
    reply(config::data_dir(&data_dir).and_then(|dir| settings::load(&dir).map(|values| settings::with_menu(&dir, values))))
}

#[tauri::command]
fn save_settings(state: State<'_, Launcher>, data_dir: PathBuf, changes: Values) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    // The F1 menu's options go to its own file (`settings::save_menu`), the rest to settings.ini.
    let (changes, menu) = settings::split_menu(&changes);
    reply(config::data_dir(&data_dir).and_then(|dir| {
        let values = settings::save(&dir, &changes)?;
        settings::save_menu(&dir, &menu)?;
        Ok(settings::with_menu(&dir, values))
    }))
}

/// What the player is asked before `start_process` (start_check.rs).
#[tauri::command]
async fn start_check(config: Config, state: stats::PrepareState) -> Reply<start_check::StartCheck> {
    async_runtime::spawn_blocking(move || start_check::check(&config, state)).await.map_err(|error| error.to_string())
}

/// Asks these programs to quit before the game starts: the names of those that are still there after some seconds (hungry.rs).
#[tauri::command]
async fn quit_apps(pids: Vec<u32>) -> Reply<Vec<String>> {
    async_runtime::spawn_blocking(move || hungry::quit(&pids)).await.map_err(|error| error.to_string())
}

/// Apple's image with D3DMetal in it, once the player's browser has put it among the downloads (mac_parts.rs).
#[tauri::command]
async fn metal_image() -> Reply<Option<PathBuf>> {
    #[cfg(target_os = "macos")]
    return async_runtime::spawn_blocking(mac_parts::image).await.map_err(|error| error.to_string());
    #[cfg(not(target_os = "macos"))]
    Ok(None)
}

/// Fetches Apple's D3DMetal, and sets up what it runs with.
#[tauri::command]
async fn fetch_metal(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    put_metal(&state, config, None).await
}

/// Takes D3DMetal out of Apple's image instead.
#[tauri::command]
async fn take_metal(state: State<'_, Launcher>, config: Config, image: PathBuf) -> Reply<()> {
    put_metal(&state, config, Some(image)).await
}

async fn put_metal(state: &Launcher, config: Config, image: Option<PathBuf>) -> Reply<()> {
    #[cfg(target_os = "macos")]
    {
        let operations = state.operations.clone();
        let work = move || {
            let _guard = operations.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            image.map_or_else(mac_parts::fetch_metal, |image| mac_parts::take_metal(&image))?;
            mac_parts::ensure_ready(&mut |_| ())?;
            mac::first_options(&config);
            Ok(())
        };
        reply(async_runtime::spawn_blocking(work).await.map_err(|error| error.to_string())?)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (state, config, image);
        Err("Only a Mac's Mandy runs on D3DMetal".to_owned())
    }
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
        // An update, runtime packages or a mod: the interface words it (`playView.ts`).
        .map_err(|_| "[installing] Mandy is installing something: start again when it is done".to_owned())?;
    if state.file_check.load(Ordering::SeqCst) {
        return Err("The game files are being checked: wait until the check ends, or cancel it in PC Setup.".to_owned());
    }
    // (Play reads the same store.)
    if kind != process::Kind::Profile {
        state.textures.give_way();
    }
    let _settings = state.settings_io.lock().unwrap();
    reply(state.runner.start(app, &state.base, config, kind, changes, diagnostic.unwrap_or(false)))
}

#[tauri::command]
fn benchmark_history(state: State<'_, Launcher>) -> benchmark::Overview {
    benchmark::overview(&state.base, &state.benchmark)
}

#[tauri::command]
async fn start_benchmark(state: State<'_, Launcher>, config: Config, request: benchmark::Request) -> Reply<()> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _operation = state.operations.try_lock().map_err(|_| "Another operation is in progress".to_owned())?;
        if state.runner.busy() || state.file_check.load(Ordering::SeqCst) {
            return Err("Wait for the game or file check to finish before starting VIrage.".into());
        }
        if prepared(&state.base, &config) != stats::PrepareState::Prepared {
            return Err("Prepare the shaders before starting VIrage.".into());
        }
        state.textures.give_way();
        state.benchmark.cancel.store(false, Ordering::Release);
        state.benchmark.active.store(true, Ordering::Release);
        let result = benchmark::run(&state.base, &config, &request, &state.benchmark);
        state.benchmark.active.store(false, Ordering::Release);
        reply(result)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
fn stop_benchmark(state: State<'_, Launcher>) {
    state.benchmark.cancel.store(true, Ordering::Release);
}

#[tauri::command]
async fn save_benchmark_report(app: AppHandle, png: Vec<u8>) -> Reply<bool> {
    use tauri_plugin_dialog::DialogExt;

    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || png.len() > 16 * 1024 * 1024 {
        return Err("Invalid benchmark report image".into());
    }
    async_runtime::spawn_blocking(move || {
        let Some(file) = app
            .dialog()
            .file()
            .add_filter("PNG", &["png"])
            .set_file_name("mandy-virage-benchmark.png")
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = file.into_path().map_err(|error| error.to_string())?;
        reply(settings::atomic_write(&path, &png))?;
        Ok(true)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A finished benchmark's frame times, in a file of the player's choice, for a test report on PortWatch.
#[tauri::command]
async fn save_benchmark_frames(app: AppHandle, state: State<'_, Launcher>, id: String) -> Reply<bool> {
    use tauri_plugin_dialog::DialogExt;

    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        let (track, log) = reply(benchmark::frame_log(&base, &id))?;
        let Some(file) = app
            .dialog()
            .file()
            .add_filter("CSV", &["csv"])
            .set_file_name(format!("mandy-{track}-portwatch.csv"))
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = file.into_path().map_err(|error| error.to_string())?;
        reply(settings::atomic_write(&path, log.as_bytes()))?;
        Ok(true)
    })
    .await
    .map_err(|error| error.to_string())?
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

/// Makes the bug report the window shows: on the last run's `crash`, or on nothing in particular. Nothing is sent.
#[tauri::command]
async fn prepare_report(state: State<'_, Launcher>, config: Config, diagnostic: bool, crash: bool) -> Reply<report::Report> {
    let (base, kept) = (state.base.clone(), state.report.clone());
    let crash = state.runner.crash().filter(|_| crash);
    async_runtime::spawn_blocking(move || {
        let made = report::prepare(&config, &base, diagnostic, crash.as_ref());
        *kept.lock().unwrap() = Some(made.clone());
        made
    })
    .await
    .map_err(|error| error.to_string())
}

/// The report the window shows, or why there is none to send.
fn shown_report(state: &Launcher) -> Reply<report::Report> {
    state.report.lock().unwrap().clone().ok_or_else(|| "There is no report".to_owned())
}

/// The player pressed Send: the report they see, with what they wrote.
#[tauri::command]
async fn send_report(state: State<'_, Launcher>, said: String) -> Reply<report::Sent> {
    let (report, base) = (shown_report(&state)?, state.base.clone());
    async_runtime::spawn_blocking(move || {
        let sent = report::send(&report, &said, &base);
        if let report::Sent::Sent { number, key } = &sent {
            my_reports::sent(&base, *number, key, &said, &report, stats::now());
        }
        if let report::Sent::Banned { said } = &sent {
            my_reports::block(&base, said, stats::now());
        }
        sent
    })
    .await
    .map_err(|error| error.to_string())
}

/// The reports this player sent; with `ask`, where the team is with them now.
#[tauri::command]
async fn my_reports(state: State<'_, Launcher>, ask: bool) -> Reply<Vec<my_reports::Mine>> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || my_reports::mine(&base, ask)).await.map_err(|error| error.to_string())
}

/// The player pressed Send in their report `number`, with our last `answer` to it; `log`: the report the window shows goes with it.
#[tauri::command]
async fn write_back(state: State<'_, Launcher>, number: u64, answer: String, said: String, log: bool) -> Reply<my_reports::Back> {
    let (base, more) = (state.base.clone(), if log { Some(shown_report(&state)?) } else { None });
    async_runtime::spawn_blocking(move || {
        let back = my_reports::back(&base, number, &answer, &said, more.as_ref());
        if let my_reports::Back::Banned { said } = &back {
            my_reports::block(&base, said, stats::now());
        }
        back
    })
    .await.map_err(|error| error.to_string())
}

/// The team takes no more reports from this player: its words, or none of its own. `null`: as far as is known they may send.
#[tauri::command]
fn reports_blocked(state: State<'_, Launcher>) -> Option<String> {
    my_reports::blocked(&state.base, stats::now())
}

/// The player looked at them.
#[tauri::command]
fn my_reports_seen(state: State<'_, Launcher>) {
    my_reports::seen(&state.base);
}

/// The same report as a text file in the logs folder, then Explorer on it.
#[tauri::command]
async fn save_report(state: State<'_, Launcher>, said: String) -> Reply<PathBuf> {
    let (report, base) = (shown_report(&state)?, state.base.clone());
    async_runtime::spawn_blocking(move || {
        self::reply((|| {
            let path = report::save(&report, &said, &base, stats::now())?;
            diagnostics::reveal(&path)?;
            Ok(path)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The full check of the game's files: every file's SHA-256 against the manifest, in the background, with its
/// progress as `gamefiles-progress` events; the result goes to the logs folder too (Copy my info reads it).
#[tauri::command]
async fn check_game_files(app: AppHandle, state: State<'_, Launcher>, config: Config) -> Reply<diagnostics::FullCheck> {
    {
        let _operation = state.operations.try_lock().map_err(|_| "Another operation is in progress".to_owned())?;
        if state.runner.busy() {
            return Err("Close the game first: the check reads the files it uses.".to_owned());
        }
        if state.file_check.swap(true, Ordering::SeqCst) {
            return Err("The game files are already being checked.".to_owned());
        }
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
        let root = runtimes_root(&leonida_exe).ok();
        runtimes::here(runtimes::list(root.as_deref()), root.as_deref().unwrap_or(Path::new("")))
    })
    .await
    .map_err(|error| error.to_string())
}

/// The folder the packages lie in: that of leonida.exe. On a Mac the program is part of the app, which an update replaces whole: they lie with the player's things.
fn runtimes_root(exe: &Path) -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let _ = exe;
        Ok(mac::home())
    }
    #[cfg(not(target_os = "macos"))]
    process::runtime_dir(exe)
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
    let root = runtimes_root(exe)?;
    action(&root)?;
    Ok(runtimes::here(runtimes::list(Some(&root)), &root))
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
            runtimes::install(&app, root, id.as_deref()).map_err(runtimes::told_offline)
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

/// Removes a runtime package installed only on request (NVIDIA's DLSS 5 DLL, Intel's XeSS): `runtimes::remove`.
#[tauri::command]
async fn remove_runtime(
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
    id: String,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &leonida_exe, |root| runtimes::remove(root, &id)))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The mods folder of this leonida.exe (`mods::mods_dir`).
fn mods_folder(exe: &Path) -> Result<PathBuf> {
    Ok(mods::mods_dir(&process::runtime_dir(exe)?))
}

/// The catalogue's mods and their state in the mods folder of this leonida.exe. Async: it hashes the installed files.
#[tauri::command]
async fn mods_status(state: State<'_, Launcher>, leonida_exe: PathBuf) -> Reply<mods::Report> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || reply(mods_folder(&leonida_exe).and_then(|dir| mods::report(&base, &dir))))
        .await
        .map_err(|error| error.to_string())?
}

#[derive(Clone, Serialize)]
struct ModProgress {
    id: String,
    bytes: u64,
    total: Option<u64>,
}

/// A change in the mods folder: one at a time, never while the game runs, whoever started it (it holds the mods it
/// loaded: an update would stop half way, and one turned off would go on running).
fn mod_operation(state: &Launcher, exe: &Path, action: impl FnOnce(&Path) -> Result<Vec<String>>) -> Result<mods::Outcome> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("An installation is already in progress"))?;
    ensure_mods_free(state)?;
    let dir = mods_folder(exe)?;
    let kept = action(&dir)?;
    Ok(mods::Outcome { report: mods::report(&state.base, &dir)?, kept })
}

/// The window words the code.
fn ensure_mods_free(state: &Launcher) -> Result<()> {
    ensure!(!a_game_runs(state), "[game-running] Close the game first: it holds the mods it loaded.");
    Ok(())
}

/// Downloads every file of a mod, then installs it: a game started meanwhile, which a download leaves the time for, is
/// looked for again before anything of the mods folder changes.
fn install_downloaded(
    state: &Launcher,
    entry: &mods::Mod,
    dir: &Path,
    fetch: &mut dyn FnMut(&mods::Asset) -> Result<fs::File>,
) -> Result<Vec<String>> {
    let mut files = entry.assets.iter().map(fetch).collect::<Result<Vec<_>>>()?.into_iter();
    ensure_mods_free(state)?;
    mods::install(entry, dir, &mut |_| files.next().context("A file of the mod was not downloaded"))
}

/// A mod of the catalogue that can be downloaded.
fn offered(id: &str) -> Result<&'static mods::Mod> {
    let entry = mods::find(id)?;
    ensure!(!entry.withdrawn, "{} is no longer offered by the launcher", entry.name);
    ensure!(!entry.pending(), "{} has no checked SHA-256 yet: the launcher does not download it", entry.name);
    Ok(entry)
}

/// Downloads a file of mod `id` to where nobody finds it; the window is told how far it is.
fn downloads_of(app: &AppHandle, id: &str) -> Result<impl FnMut(&mods::Asset) -> Result<fs::File>> {
    use tauri::Emitter;
    let (client, app, id) = (runtimes::client()?, app.clone(), id.to_owned());
    Ok(move |asset: &mods::Asset| {
        let mut shown = |bytes, total| {
            let _ = app.emit("mod-progress", ModProgress { id: id.clone(), bytes, total });
        };
        runtimes::fetch(&client, &asset.url, &asset.name, tempfile::tempfile()?, &mut shown).map_err(runtimes::told_offline)
    })
}

/// Before an update or a repair: downloads and checks the mod, and says which files of the mods folder change. Nothing is written; the downloads
/// wait for the answer, [`install_mod`] with this digest or [`forget_mod_changes`].
#[tauri::command]
async fn mod_changes(app: AppHandle, state: State<'_, Launcher>, leonida_exe: PathBuf, id: String) -> Reply<mods::Changes> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation =
                state.operations.try_lock().map_err(|_| anyhow::anyhow!("An installation is already in progress"))?;
            ensure_mods_free(&state)?;
            mods::hold(None);
            let (dir, entry) = (mods_folder(&leonida_exe)?, offered(&id)?);
            let files = entry.assets.iter().map(downloads_of(&app, &id)?).collect::<Result<Vec<_>>>()?;
            let mut again = files.iter().map(fs::File::try_clone);
            let changes = mods::changes(entry, &dir, &mut |_| Ok(again.next().context("A file of the mod was not downloaded")??))?;
            mods::hold(Some((id, files)));
            Ok(changes)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The player said no to what [`mod_changes`] showed.
#[tauri::command]
fn forget_mod_changes() {
    mods::hold(None);
}

/// Installs, updates or repairs a mod of the catalogue: its release files downloaded on this click only, or those [`mod_changes`] showed (`digest`),
/// each checked against the catalogue's size and SHA-256 before anything is written (`mods::install`).
#[tauri::command]
async fn install_mod(
    app: AppHandle,
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
    id: String,
    digest: Option<String>,
) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::history::{What, change, of_mod};
            let entry = offered(&id)?;
            let mut kept = match &digest {
                Some(digest) => mods::held_for(entry, dir, digest)?.into_iter(),
                None => Vec::new().into_iter(),
            };
            let mut download = downloads_of(&app, &id)?;
            let mut fetch = |asset: &mods::Asset| match kept.next() {
                Some(file) => Ok(file),
                None => download(asset),
            };
            change(&state.base, dir, What::Install, &entry.name, &of_mod(&id), || install_downloaded(&state, entry, dir, &mut fetch))
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// What a mod the player brings from elsewhere is, before anything of it is written (`mods/import.rs`).
#[tauri::command]
async fn look_at_mod(state: State<'_, Launcher>, leonida_exe: PathBuf, paths: Vec<PathBuf>) -> Reply<mods::import::Answer> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            ensure_mods_free(&state)?;
            let exe_dir = process::runtime_dir(&leonida_exe)?;
            mods::import::look(&paths, &mods::import::Around::new(&mods::mods_dir(&exe_dir), &exe_dir, mods::catalogue()?))
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Puts the mod looked at last in the mods folder, if it is still what was shown (`digest`).
#[tauri::command]
async fn import_mod(state: State<'_, Launcher>, leonida_exe: PathBuf, digest: String) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::{
                history::{Touches, What, change},
                import::{Around, import, looked_at_last},
            };
            let exe_dir = process::runtime_dir(&leonida_exe)?;
            let around = Around::new(dir, &exe_dir, mods::catalogue()?);
            let (name, replaces) = looked_at_last();
            let touches = Touches { ids: replaces.into_iter().collect(), ..Touches::default() };
            change(&state.base, dir, What::Import, &name, &touches, || import(&digest, &around))
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Hands a mod the player put in the folder by hand to the launcher (`mods::import::adopt`).
#[tauri::command]
async fn adopt_mod(state: State<'_, Launcher>, leonida_exe: PathBuf, files: Vec<String>) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::history::{What, change, of_files};
            let adopt = || mods::import::adopt(&files, dir).map(|()| Vec::new());
            change(&state.base, dir, What::Adopt, &named(dir, &files), &of_files(&files), adopt)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Removes what the launcher wrote for a mod (`mods::remove`).
#[tauri::command]
async fn remove_mod(state: State<'_, Launcher>, leonida_exe: PathBuf, id: String) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::history::{What, change, of_mod};
            change(&state.base, dir, What::Remove, &mods::title_of_id(dir, &id), &of_mod(&id), || mods::remove(&id, dir))
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The name of the mod the game loads by `files`, for the page.
fn named(dir: &Path, files: &[String]) -> String {
    files.first().map(|file| mods::title_of(dir, file)).unwrap_or_default()
}

/// Takes the last change of the mods folder back (`mods/history.rs`).
#[tauri::command]
async fn undo_mod_change(state: State<'_, Launcher>, leonida_exe: PathBuf) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || reply(mod_operation(&state, &leonida_exe, |dir| mods::history::undo(&state.base, dir))))
        .await
        .map_err(|error| error.to_string())?
}

/// Puts the version of a mod from before its last update back.
#[tauri::command]
async fn mod_version_back(state: State<'_, Launcher>, leonida_exe: PathBuf, id: String) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::history::{What, change, go_back, of_mod};
            change(&state.base, dir, What::Back, &mods::title_of_id(dir, &id), &of_mod(&id), || go_back(&state.base, dir, &id))
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Empties what is kept of the mods' last changes and earlier versions; the mods stay as they are.
#[tauri::command]
async fn clear_mod_history(state: State<'_, Launcher>, leonida_exe: PathBuf) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |_| mods::history::clear(&state.base).map(|()| Vec::new())))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The connected displays, for the choice of the one the game opens on: none on Linux until Proton is set up.
#[cfg(target_os = "linux")]
#[tauri::command]
async fn game_displays(app: AppHandle, state: State<'_, Launcher>) -> Reply<Vec<displays::Screen>> {
    let monitors = app.available_monitors().unwrap_or_default();
    let monitors: Vec<_> = monitors
        .iter()
        .map(|monitor| displays::Monitor {
            name: monitor.name().cloned().unwrap_or_default(),
            at: (monitor.position().x, monitor.position().y),
            size: (monitor.size().width, monitor.size().height),
        })
        .collect();
    let base = state.base.clone();
    let asked = move || {
        let config = Config::load(&base).ok()?;
        let root = process::runtime_dir(&config.paths.leonida_exe).ok()?;
        Some(displays::of_wine(&process::wines_displays(&config, &root, &base).ok()??, &monitors))
    };
    async_runtime::spawn_blocking(move || asked().unwrap_or_default()).await.map_err(|error| error.to_string())
}

/// The connected displays, for the choice of the one the game opens on.
#[cfg(not(target_os = "linux"))]
#[tauri::command]
async fn game_displays() -> Reply<Vec<displays::Screen>> {
    async_runtime::spawn_blocking(displays::screens).await.map_err(|error| error.to_string())
}

/// How many people are in game now, for the PLAY page (`live_count.rs`).
#[tauri::command]
async fn players_now(state: State<'_, Launcher>) -> Reply<Option<u64>> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || live_count::now(&base)).await.map_err(|error| error.to_string())
}

/// The time played in the games started from here, in seconds (`playtime.rs`): for the window alone.
#[tauri::command]
fn playtime_seconds(state: State<'_, Launcher>) -> Option<u64> {
    playtime::seconds(&state.base)
}

#[tauri::command]
fn reset_playtime(state: State<'_, Launcher>) -> Reply<()> {
    // Held against a start of the game, which takes it too.
    let _operation = state.operations.try_lock().map_err(|_| "Another operation is in progress".to_owned())?;
    reply((|| {
        ensure!(!state.runner.busy(), "An operation is already running");
        playtime::reset(&state.base)
    })())
}

/// Turns the mods `files` of the mods folder on or off, all of them or none (`mods/switch.rs`).
#[tauri::command]
async fn switch_mods(state: State<'_, Launcher>, leonida_exe: PathBuf, files: Vec<String>, on: bool) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::history::{Touches, What, change, of_files};
            let touches = Touches { moves_only: true, ..of_files(&files) };
            let set = || mods::switch::set(dir, &files, on).map(|()| Vec::new());
            change(&state.base, dir, if on { What::On } else { What::Off }, &named(dir, &files), &touches, set)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The sources of mods the player added (`mods/sources`): the list alone, nobody is asked.
#[tauri::command]
fn mod_sources(state: State<'_, Launcher>) -> Reply<Vec<mods::sources::Source>> {
    reply(mods::sources::list(&state.base))
}

/// Adds the source at the address the player typed, once it was read: its address as it is in the list.
#[tauri::command]
async fn add_mod_source(state: State<'_, Launcher>, address: String) -> Reply<String> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || reply(mods::sources::add(&base, &address))).await.map_err(|error| error.to_string())?
}

#[tauri::command]
fn remove_mod_source(state: State<'_, Launcher>, url: String) -> Reply<Vec<mods::sources::Source>> {
    reply(mods::sources::remove(&state.base, &url))
}

/// What a source of the list offers; `again`: asked anew, not as it was read last.
#[tauri::command]
async fn mod_source_offers(state: State<'_, Launcher>, url: String, again: bool) -> Reply<Vec<mods::sources::Offer>> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || reply(mods::sources::offers(&base, &url, again))).await.map_err(|error| error.to_string())?
}

/// Downloads the file of a mod a source offers, for [`look_at_mod`]: nothing of the mods folder changes.
#[tauri::command]
async fn fetch_source_mod(app: AppHandle, state: State<'_, Launcher>, url: String, id: String) -> Reply<PathBuf> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let mut shown = |bytes, total| {
            let _ = app.emit("mod-progress", ModProgress { id: id.clone(), bytes, total });
        };
        reply((|| {
            let _operation = state.operations.try_lock().map_err(|_| anyhow::anyhow!("An installation is already in progress"))?;
            mods::sources::fetch(&state.base, &url, &id, &mut shown)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Takes away the file [`fetch_source_mod`] downloaded.
#[tauri::command]
fn forget_source_mod(state: State<'_, Launcher>) {
    mods::sources::tidy(&state.base);
}

/// Opens the page of a mod a source offers, as the source named it (no other address is accepted).
#[tauri::command]
fn open_source_mod_page(url: String, id: String) -> Reply<()> {
    reply(mods::sources::page(&url, &id).and_then(|page| open_in_browser(&page)))
}

/// Makes `names` the order the game loads the mods folder's files in; `None`: by name again (`mods/order.rs`).
#[tauri::command]
async fn save_mod_order(state: State<'_, Launcher>, leonida_exe: PathBuf, names: Option<Vec<String>>) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| match &names {
            Some(names) => mods::order::save(dir, names).map(|()| Vec::new()),
            None => mods::order::reset(dir).map(|()| Vec::new()),
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Turns on the mods of the last game that ended well, and the others off (`mods/recovery.rs`).
#[tauri::command]
async fn back_to_good_mods(state: State<'_, Launcher>, leonida_exe: PathBuf) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::history::{Touches, What, change, of_files};
            let touches = Touches { moves_only: true, ..of_files(&mods::recovery::touched(&state.base, dir)?) };
            change(&state.base, dir, What::Good, "", &touches, || mods::recovery::back_to_good(&state.base, dir).map(|()| Vec::new()))
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The player answered what is offered after a game that ended with an error while mods were on.
#[tauri::command]
fn mods_failure_seen(state: State<'_, Launcher>, leonida_exe: PathBuf) -> Reply<()> {
    reply(mods_folder(&leonida_exe).and_then(|dir| mods::recovery::answered(&state.base, &dir)))
}

/// The settings of the mod the game loads by `files`, from its own `.ini` files (`mods/options.rs`).
#[tauri::command]
async fn mod_settings(leonida_exe: PathBuf, files: Vec<String>) -> Reply<Vec<mods::options::Sheet>> {
    async_runtime::spawn_blocking(move || reply(mods_folder(&leonida_exe).and_then(|dir| mods::options::read(&dir, &files))))
        .await
        .map_err(|error| error.to_string())?
}

/// Writes the values of `changes` into the settings file `path` of that mod, while it is still the one that was shown (`sha256`).
#[tauri::command]
async fn save_mod_settings(
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
    files: Vec<String>,
    path: String,
    sha256: String,
    changes: Vec<mods::options::Entry>,
) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            use mods::history::{What, change, of_files};
            let save = || mods::options::save(dir, &files, &path, &sha256, &changes).map(|()| Vec::new());
            change(&state.base, dir, What::Settings, &named(dir, &files), &of_files(std::slice::from_ref(&path)), save)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Makes, chooses, renames or deletes a mod profile, or puts back a change that was cut short (`mods/profiles.rs`).
#[tauri::command]
async fn mod_profile(
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
    action: mods::profiles::Action,
    active: String,
) -> Reply<mods::Outcome> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(mod_operation(&state, &leonida_exe, |dir| {
            mods::profiles::edit(&state.base, dir, action, &active)?;
            mods::history::forget_changes(&state.base, dir);
            Ok(Vec::new())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The latest release in a mod's repository, on the player's click on that mod: its tag alone is read
/// (`mods/releases.rs`).
#[tauri::command]
async fn check_mod_release(state: State<'_, Launcher>, leonida_exe: PathBuf, id: String) -> Reply<mods::releases::Release> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let entry = mods::find(&id)?;
            let there = mods::report(&base, &mods_folder(&leonida_exe)?)?.mods.into_iter().find(|status| status.id == id);
            let version = there.and_then(|status| status.installed_version).unwrap_or_else(|| entry.version.clone());
            mods::releases::latest(&entry.repo, &version)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Opens a mod's official repository, as the catalogue names it (no other address is accepted).
#[tauri::command]
fn open_mod_page(id: String) -> Reply<()> {
    reply((|| {
        let entry = mods::find(&id)?;
        ensure!(entry.repo.starts_with("https://github.com/"), "Not a repository address");
        open_in_browser(&entry.repo)
    })())
}

#[tauri::command]
async fn check_update(state: State<'_, Launcher>) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let core_exe = Config::saved_in(&state.base).map(|config| config.paths.leonida_exe).unwrap_or_default();
        let answer = reply(updater::check(&state.base).map(|info| updater::against_installed_runtime(info, &core_exe)));
        if let Err(error) = &answer {
            // The player is shown a sentence in their language; the log keeps what happened.
            updater::log_line(&state.base, &format!("The update check failed: {error}"));
        }
        answer
    })
        .await
        .map_err(|error| error.to_string())?
}

/// The team's message to every player, when there is one to show now (`message.rs`). Its failures are for nobody.
#[tauri::command]
async fn team_message(state: State<'_, Launcher>) -> Reply<Option<message::Message>> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        message::current(&base).unwrap_or_else(|error| {
            updater::log_line(&base, &format!("No message from the team: {error:#}"));
            None
        })
    })
    .await
    .map_err(|error| error.to_string())
}

/// Opens the address of a message's button: checked again, only what a message may open.
#[tauri::command]
fn open_message_link(state: State<'_, Launcher>, url: String) -> Reply<()> {
    reply((|| {
        ensure!(message::may_open(&url, &address_book::last(&state.base)), "Unknown link");
        open_in_browser(&url)
    })())
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    leonida_exe: PathBuf,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let answer = reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop Mandy before installing an update"
            );
            // (Its program is one of the files that are replaced.)
            state.textures.pause();
            updater::install_and_restart(&app, &state.base, &leonida_exe)
        })());
        if let Err(error) = &answer {
            updater::log_line(&state.base, &format!("The update failed: {error}"));
        }
        answer
    })
    .await
    .map_err(|error| error.to_string())?
}

/// What a zip the player gave is: read only, nothing is installed.
#[tauri::command]
async fn look_at_zip(state: State<'_, Launcher>, path: PathBuf) -> Reply<updater::GivenZip> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        let answer = reply(updater::look_at_zip(&base, &path));
        if let Err(error) = &answer {
            updater::log_line(&base, &format!("The zip given by hand is not taken: {error}"));
        }
        answer
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The versions the player can go back to, as far as a site still has them.
#[tauri::command]
async fn older_versions(state: State<'_, Launcher>) -> Reply<Vec<updater::Older>> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        let answer = reply(updater::older_versions(&base));
        if let Err(error) = &answer {
            updater::log_line(&base, &format!("The older versions were not found: {error}"));
        }
        answer
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Downloads one of them and says what it is: nothing is installed.
#[tauri::command]
async fn fetch_older(app: AppHandle, state: State<'_, Launcher>, version: String) -> Reply<updater::GivenZip> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let answer = reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            updater::fetch_older(&app, &state.base, &version)
        })());
        if let Err(error) = &answer {
            updater::log_line(&state.base, &format!("v{version} was not downloaded: {error}"));
        }
        answer
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Installs the zip looked at last, as an update. The launcher starts again; on Linux it goes on, and gets the game's
/// runtime that is there now.
#[tauri::command]
async fn install_zip(
    app: AppHandle,
    state: State<'_, Launcher>,
    path: PathBuf,
    leonida_exe: PathBuf,
) -> Reply<Option<PathBuf>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let answer = reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(!state.runner.busy(), "Stop Mandy before installing an update");
            state.textures.pause();
            updater::install_zip(&app, &state.base, &leonida_exe, &path)
        })());
        if let Err(error) = &answer {
            updater::log_line(&state.base, &format!("The zip given by hand was not installed: {error}"));
        }
        answer
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Community links the launcher may open. Only these fixed URLs are accepted.
const COMMUNITY_LINKS: &[(&str, &str)] = &[
    ("virage", "https://github.com/VIrage-bench/VIrage"),
    // Mandy's Discord server, for help and news (the README's link).
    ("discord", "https://discord.gg/GrandTheftPC"),
    // Where who wants to can give something for the work on Mandy.
    ("coffee", "https://buymeacoffee.com/mandygta"),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
    // The licence Intel's XeSS DLLs (the `xess` and `xess-sr` runtimes) are under.
    // The licence of Microsoft's DirectStorage DLLs (the `dstorage` runtime).
    ("dstorage-license", "https://www.nuget.org/packages/Microsoft.Direct3D.DirectStorage/1.4.0/License"),
    ("xess-license", "https://github.com/intel/xess/blob/v3.0.2/LICENSE.txt"),
    // Where Apple gives out the image a Mac's Mandy takes D3DMetal from (an Apple account is asked for).
    ("d3dmetal", "https://developer.apple.com/games/game-porting-toolkit/"),
    // NVIDIA's RTX Remix 1.6.1 release, where the `dlss-nr` runtime takes nvngx_dlssnr.dll from.
    ("dlssnr-source", "https://github.com/NVIDIAGameWorks/rtx-remix/releases/tag/remix-1.6.1"),
];

/// The folder `leonida.exe` runs from (its runtimes, the MFG ini), or the
/// launcher's own folder when leonida.exe is not chosen yet.
fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.leonida_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
async fn pc_checks(state: State<'_, Launcher>, config: Config, console: String, texture: String) -> Reply<Vec<pcsetup::Check>> {
    let root = runtime_root(&state, &config);
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || pcsetup::run_checks(&config, &root, &base, &console, &texture))
        .await
        .map_err(|error| error.to_string())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
async fn pc_fix(state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    let root = runtime_root(&state, &config);
    let base = state.base.clone();
    let result = async_runtime::spawn_blocking(move || pcsetup::apply(&id, &config, &root, &base))
        .await
        .map_err(|error| error.to_string())?;
    reply(result)
}

/// Setting Proton up downloads up to 600 MB: what it does goes to the window as `pcfix-progress` events, and
/// [`cancel_pc_fix`] ends it.
#[cfg(target_os = "linux")]
#[tauri::command]
async fn pc_fix(app: AppHandle, state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    #[derive(Clone, Serialize)]
    struct Progress<'a> {
        id: &'a str,
        message: String,
        bytes: u64,
        total: Option<u64>,
    }
    fix_waits_for_the_game(&state, &id).map_err(|error| error.to_string())?;
    let (base, cancel) = (state.base.clone(), state.fix_cancel.clone());
    cancel.store(false, Ordering::SeqCst);
    let result = async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let mut say = |step: proton_setup::Step| {
            let _ = app.emit("pcfix-progress", Progress { id: &id, message: step.message, bytes: step.bytes, total: step.total });
        };
        pcsetup::apply(&id, &config, &base, &mut say, &|| cancel.load(Ordering::SeqCst))
    })
    .await
    .map_err(|error| error.to_string())?;
    reply(result)
}

/// The driver of an ASRock BC-250 is not taken from under what draws with it, or prepares to: their next process would find none.
#[cfg(not(windows))]
fn fix_waits_for_the_game(state: &Launcher, id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(id != "bc250_own" || !a_game_runs(state), "[game-running] Close the game first: it uses this driver.");
    Ok(())
}

/// Stop, on a fix that shows its progress. The others end by themselves.
#[tauri::command]
fn cancel_pc_fix(state: State<'_, Launcher>) {
    state.fix_cancel.store(true, Ordering::SeqCst);
}

/// Whether DittoSR's file is there: its choices are offered only then.
#[tauri::command]
async fn ditto_found(state: State<'_, Launcher>, config: Config) -> Reply<bool> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || process::ditto_found(&config, &root, std::env::var_os("LEONIDA_DITTOSR_PATH")))
        .await
        .map_err(|error| error.to_string())
}

/// What the game would find for frame generation with these settings (`leonida.exe fg-tools --json`); null when
/// this leonida.exe cannot say.
#[tauri::command]
async fn fg_tools(state: State<'_, Launcher>, config: Config) -> Reply<Option<serde_json::Value>> {
    let root = runtime_root(&state, &config);
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || process::fg_tools(&config, &root, &base).ok().flatten())
        .await
        .map_err(|error| error.to_string())
}

/// The settings `leonida.exe recommend` proposes for this PC; `action` "apply" or "decline" answers it.
#[tauri::command]
async fn recommend(state: State<'_, Launcher>, config: Config, action: String) -> Reply<Option<serde_json::Value>> {
    let root = runtime_root(&state, &config);
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || process::recommend(&config, &root, &base, &action))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

/// The saves Mandy can import (pcsetup::find_saves): looked for off the main thread, the disk walk takes a moment.
#[tauri::command]
async fn find_saves(
    app: AppHandle,
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    game_dir: Option<PathBuf>,
    extra: Option<PathBuf>,
) -> Reply<Vec<pcsetup::SaveSource>> {
    let base = state.base.clone();
    // Where an installed launcher keeps its config: another place than this one's when this one is portable.
    let installed = app.path().app_config_dir().ok();
    async_runtime::spawn_blocking(move || {
        // The install folder saved after a first install.
        let install_dir =
            Config::saved_in(&base).map(|config| config.install_dir).filter(|dir| !dir.as_os_str().is_empty());
        let here = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_owned));
        let mut search = pcsetup::SaveSearch::of_this_pc(Some(base.clone()), game_dir, install_dir);
        let configs = pcsetup::launcher_configs(&base, installed.as_deref(), here.as_deref(), &search.nearby);
        search.before = pcsetup::folders_before(&configs);
        pcsetup::find_saves(&data_dir, extra.as_deref(), &search)
    })
    .await
        .map_err(|error| error.to_string())
}

/// Mandy's own story save (pcsetup::current_save), read off the main thread.
#[tauri::command]
async fn current_save(data_dir: PathBuf) -> Reply<pcsetup::CurrentSave> {
    async_runtime::spawn_blocking(move || pcsetup::current_save(&data_dir)).await.map_err(|error| error.to_string())
}

/// Not while the game runs, whoever started it, nor while anything else is under way: the game would write its next save
/// over the imported ones, or among those set aside.
fn with_no_game<T>(state: &Launcher, work: impl FnOnce() -> SavesResult<T>) -> SavesResult<T> {
    let _operation = state.operations.lock().unwrap_or_else(|e| e.into_inner());
    if a_game_runs(state) { Err(pcsetup::Refusal::GameRuns) } else { work() }
}

type SavesResult<T> = std::result::Result<T, pcsetup::Refusal>;

/// A game runs, or a run of this launcher's is under way: started from here, by another launcher, or before this one was
/// closed and opened again.
fn a_game_runs(state: &Launcher) -> bool {
    state.runner.busy() || updater::any_game_runs()
}

#[tauri::command]
async fn import_saves(state: State<'_, Launcher>, source: PathBuf, data_dir: PathBuf) -> Reply<pcsetup::SavesAnswer> {
    let state = state.inner().clone();
    // Not under `settings_io`: settings.ini is beside the saves and is not touched, and the window's own thread waits for
    // that lock (`load_settings`), which it must not do for as long as a copy takes or an antivirus looks at it.
    async_runtime::spawn_blocking(move || with_no_game(&state, || pcsetup::import_saves(&source, &data_dir)).into())
        .await
        .map_err(|error| error.to_string())
}

/// "Use this folder": the data folder that holds `saves_dir`, once it is known to be one Mandy can use. The window then
/// changes the setting; nothing else is touched.
#[tauri::command]
async fn usable_save_folder(
    state: State<'_, Launcher>,
    saves_dir: PathBuf,
    data_dir: PathBuf,
) -> Reply<pcsetup::SavesAnswer> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || with_no_game(&state, || pcsetup::usable_folder(&saves_dir, &data_dir)).into())
        .await
        .map_err(|error| error.to_string())
}

/// "Create shortcuts" (the first start's question, and SETTINGS › Game & Paths): `Mandy.lnk` on the Desktop and in the
/// Start menu, to this exe where it is now (one moved since is followed); the same names are replaced. Returns the two
/// shortcut files.
#[tauri::command]
async fn create_shortcuts() -> Reply<Vec<PathBuf>> {
    async_runtime::spawn_blocking(shortcuts::create_for_this_launcher)
        .await
        .map_err(|error| error.to_string())
        .and_then(reply)
}

/// The first start's install decision for this exe. A developer's build (debug) is never offered it.
fn self_install_status(config: &Config) -> selfinstall::Status {
    let skip = || selfinstall::Status {
        state: selfinstall::State::Skip,
        mode: None,
        default_dir: PathBuf::new(),
        current_dir: PathBuf::new(),
        drives: Vec::new(),
        low_space_bytes: selfinstall::LOW_SPACE_BYTES,
        in_place: false,
        older: None,
    };
    // (On a Mac it is an app, which the player puts where they like.)
    if cfg!(any(debug_assertions, target_os = "macos")) {
        return skip();
    }
    selfinstall::Places::of_this_process(&config.install_dir).map(|places| selfinstall::status(&places)).unwrap_or_else(|_| skip())
}

/// Where an install in a chosen place goes (`<place>\Mandy`) and the free space on its drive.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelfInstallTarget {
    dir: PathBuf,
    free_bytes: Option<u64>,
}

/// The folder an install in `dir` (a drive, or a folder the player picked) really goes in, or why it cannot.
#[tauri::command]
fn self_install_target(state: State<'_, Launcher>, dir: PathBuf) -> Reply<SelfInstallTarget> {
    reply((|| {
        // This runs on the window's thread: the card, which a first start's settings go by, is not asked.
        let installed = Config::saved_in(&state.base).map(|config| config.install_dir).unwrap_or_default();
        let places = selfinstall::Places::of_this_process(&installed)?;
        let mode = selfinstall::status(&places).mode.context("Mandy is already installed")?;
        let dir = selfinstall::resolve_target(&dir, &places, mode, &selfinstall::forbidden_of_this_pc())?;
        Ok(SelfInstallTarget { free_bytes: selfinstall::free_bytes(&dir), dir })
    })())
}

/// "Install": copies (or downloads, for the standalone exe) the release into `dir`, checks it, starts the installed
/// launcher with what to clean up, and quits. Progress as `selfinstall-progress` events.
#[tauri::command]
async fn self_install(app: AppHandle, state: State<'_, Launcher>, dir: PathBuf) -> Reply<()> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let answer = reply(run_self_install(&app, &state, &dir).map_err(|error| updater::with_places(&state.base, error)));
        if let Err(error) = &answer {
            updater::log_line(&state.base, &format!("The install failed: {error}"));
        }
        answer
    })
        .await
        .map_err(|error| error.to_string())?
}

fn run_self_install(app: &AppHandle, state: &Launcher, chosen: &Path) -> Result<()> {
    use tauri::Emitter;
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Another installation is in progress"))?;
    let config = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
    let places = selfinstall::Places::of_this_process(&config.install_dir)?;
    let status = selfinstall::status(&places);
    ensure!(status.state == selfinstall::State::Offer, "Mandy is already installed");
    let mode = status.mode.context("Mandy is already installed")?;
    let target = selfinstall::resolve_target(chosen, &places, mode, &selfinstall::forbidden_of_this_pc())?;
    selfinstall::ensure_writable(&target)?;
    // The last progress shown: a line that says where a file comes from keeps it (the bar does not jump back).
    let last = std::cell::Cell::new((0u64, None::<u64>));
    let progress = |stage: &str, message: String, bytes: u64, total: Option<u64>| {
        // Where each file comes from, and a switch of host, also go to launcher.log.
        let (bytes, total) = if stage == updater::SOURCE_STAGE {
            updater::log_line(&state.base, &message);
            last.get()
        } else {
            last.set((bytes, total));
            (bytes, total)
        };
        let _ = app.emit(
            "selfinstall-progress",
            updater::UpdateProgress { stage: stage.to_owned(), message, bytes, total, fallback: None },
        );
    };
    let leftover = match mode {
        // The package manager's files stay where they are, and so does the launcher it installed.
        selfinstall::Mode::Copy if places.package.is_some() => {
            let package = places.package.as_deref().unwrap_or(Path::new(""));
            // The folder may be another one than the settings know, with a program newer than the package's: it stays, and
            // is the one installed from here on.
            if let Some(there) = selfinstall::newer_there(&target, updater::CURRENT_VERSION) {
                let line = format!("{} has a newer version, {there}: it stays", target.display());
                updater::log_line(&state.base, &line);
            } else {
                selfinstall::copy_release(package, &target, &progress)?;
                #[cfg(not(windows))]
                updater::note_runtime_version(&target, updater::CURRENT_VERSION)?;
            }
            None
        }
        // The zip was unpacked in the install folder itself (a folder called Mandy): installed where it is.
        selfinstall::Mode::Copy if selfinstall::same_dir(&target, &status.current_dir) => None,
        selfinstall::Mode::Copy => {
            selfinstall::copy_release(&status.current_dir, &target, &progress)?;
            #[cfg(not(windows))]
            {
                install_native_binary(&places.exe, &target)?;
                let _ = fs::remove_file(target.join(selfinstall::LAUNCHER_EXE));
                // (Its version, for a package that comes later: the program does not say it itself.)
                updater::note_runtime_version(&target, updater::CURRENT_VERSION)?;
            }
            Some(selfinstall::Leftover::Folder(status.current_dir.clone()))
        }
        selfinstall::Mode::Download => {
            #[cfg(windows)]
            let (_, sha256) = selfinstall::file_digest(&places.exe)?;
            // Its own release, or a newer one when that one is not there: the box says so before the download.
            let log = |line: &str| updater::log_line(&state.base, line);
            updater::ensure_places(&state.base)?;
            let book = address_book::current(&state.base, &log);
            let client = updater::http_client(std::time::Duration::from_secs(300))?;
            let fetch = updater::HttpFetch::new(client, &book).with(book.downloads());
            let download = selfinstall::resolve_release(&fetch, updater::CURRENT_VERSION, &book, &log).and_then(|release| {
                if let Some(fallback) = release.fallback() {
                    let message = format!(
                        "Version {} not found: installing the latest version, {}",
                        fallback.wanted, fallback.latest
                    );
                    let _ = app.emit(
                        "selfinstall-progress",
                        updater::UpdateProgress {
                            stage: "fallback".to_owned(),
                            message,
                            bytes: 0,
                            total: None,
                            fallback: Some(fallback),
                        },
                    );
                }
                selfinstall::install_release(&fetch, &release, &target, &progress)?;
                #[cfg(not(windows))]
                updater::note_runtime_version(&target, &release.offer.version)?;
                Ok(())
            });
            download?;
            #[cfg(not(windows))]
            {
                let _ = fs::remove_file(target.join(selfinstall::LAUNCHER_EXE));
                install_native_binary(&places.exe, &target)?;
            }
            #[cfg(windows)]
            {
                // A standalone saved as mandy-launcher.exe in its install folder: the release's has taken its place
                // (`replace` does so while it runs), and nothing is left to clean up.
                (!selfinstall::same_dir(&places.exe, &target.join(selfinstall::LAUNCHER_EXE)))
                    .then(|| selfinstall::Leftover::Standalone { exe: places.exe.clone(), sha256 })
            }
            #[cfg(not(windows))]
            {
                None
            }
        }
    };
    // What was used before gives way to what is installed now: the folder it was copied from, or, for a package, the one
    // of the leonida.exe PLAY started until now.
    let old_dir = match mode {
        _ if places.package.is_some() => selfinstall::left_for_the_package(&config.paths.leonida_exe, &target),
        selfinstall::Mode::Copy => Some(status.current_dir.clone()),
        selfinstall::Mode::Download => None,
    };
    remember_install(&state.base, &target, old_dir.as_deref());
    // An unpacked Mandy's own shortcuts would go on opening its launcher, unless its newer program stays in use.
    #[cfg(target_os = "linux")]
    if places.package.is_some()
        && Config::load(&state.base).is_ok_and(|now| selfinstall::is_within(&now.paths.leonida_exe, &target))
        && let Err(error) = shortcuts::leave_to_the_package(&places.exe)
    {
        updater::log_line(&state.base, &format!("The shortcuts stay as they were: {error:#}"));
    }
    #[cfg(windows)]
    let launcher = target.join(selfinstall::LAUNCHER_EXE);
    #[cfg(not(windows))]
    let launcher =
        if places.package.is_some() { places.exe.clone() } else { target.join(selfinstall::NATIVE_LAUNCHER) };
    progress("restarting", "Starting the installed Mandy…".to_owned(), 0, None);
    #[cfg(any(windows, target_os = "linux"))]
    single_instance::release();
    process::command(&launcher)
        .args(leftover.map(|l| l.args()).unwrap_or_default())
        .current_dir(&target)
        .spawn()
        .with_context(|| format!("Starting {}", launcher.display()))?;
    app.exit(0);
    Ok(())
}

#[cfg(not(windows))]
fn install_native_binary(current_exe: &Path, target: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dest = target.join(selfinstall::NATIVE_LAUNCHER);
    if !selfinstall::same_dir(current_exe, &dest) {
        fs::copy(current_exe, &dest).with_context(|| format!("Copying {} to {}", current_exe.display(), dest.display()))?;
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("Marking {} executable", dest.display()))?;
    }
    Ok(())
}

/// Saves the install folder in launcher-config.json (so the installed launcher knows it is installed), and points a
/// leonida.exe or shader folder the config had in the old folder (`old`, the one used until now) at the installed copy. Nothing
/// else changes: the saves, the cache, the launch options and the game's settings stay as they are. Best effort.
fn remember_install(base: &Path, target: &Path, old: Option<&Path>) {
    let Ok(mut config) = Config::load(base) else { return };
    config.install_dir = target.to_owned();
    let paths = &mut config.paths;
    let installed_exe = target.join("leonida.exe");
    let in_old = |path: &Path| old.is_some_and(|old| selfinstall::is_within(path, old));
    if paths.leonida_exe.as_os_str().is_empty() || !paths.leonida_exe.is_file() || in_old(&paths.leonida_exe) {
        paths.leonida_exe = installed_exe;
    }
    if in_old(&paths.shader_replace)
        && let Some(rel) = old.and_then(|old| paths.shader_replace.strip_prefix(old).ok())
    {
        paths.shader_replace = target.join(rel);
    }
    let _ = config.save(base);
}

/// What the installed launcher's first start says: where it is installed, and the old copy it could not remove.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelfInstallDone {
    installed_dir: PathBuf,
    leftover: Option<PathBuf>,
}

static SELF_INSTALL_FINISHED: AtomicBool = AtomicBool::new(false);

/// After an install: removes what the launcher was installed from (the release files of the old folder, or the
/// standalone exe), as best it can, once. Null when this start is not the one after an install.
#[tauri::command]
async fn finish_self_install() -> Reply<Option<SelfInstallDone>> {
    if SELF_INSTALL_FINISHED.swap(true, Ordering::SeqCst) {
        return Ok(None);
    }
    let Some(leftover) = selfinstall::Leftover::from_args(std::env::args_os()) else { return Ok(None) };
    let installed_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned))
        .ok_or("The launcher's folder could not be found")?;
    async_runtime::spawn_blocking(move || {
        let removed = selfinstall::clean_up(&leftover, &installed_dir, std::time::Duration::from_secs(15));
        Some(SelfInstallDone { leftover: removed.err().map(|_| leftover.path().to_owned()), installed_dir })
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn open_link(state: State<'_, Launcher>, name: String) -> Reply<()> {
    reply(community_link(&name, &address_book::last(&state.base)).and_then(|url| open_in_browser(&url)))
}

/// The address of a link. Mandy's releases (`mandy-releases`) and this version's own page (`release-notes`: everything it
/// changes) are where the last address book says, else where the program's list does.
fn community_link(name: &str, book: &address_book::Known) -> Result<String> {
    if let Some((_, url)) = COMMUNITY_LINKS.iter().find(|(key, _)| *key == name) {
        return Ok((*url).to_owned());
    }
    let page: fn(&str) -> String = match name {
        "mandy-releases" => |repository| format!("{repository}/releases"),
        "release-notes" => |repository| updater::release_page(repository, updater::CURRENT_VERSION),
        _ => anyhow::bail!("Unknown link"),
    };
    book.repositories().first().map(|repository| page(repository)).context("This launcher knows no page of Mandy")
}

fn open_in_browser(url: &str) -> Result<()> {
    #[cfg(not(windows))]
    {
        return host::open_url(url);
    }
    #[cfg(windows)]
    {
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(url)
            .spawn()
            .context("Opening the link in your browser")?;
        Ok(())
    }
}

/// Mandy's "Clear shader cache": what the game made in the cache folder (translated shaders, pipeline blobs,
/// precompile marks, its DLL images and DirectStorage cache) goes, the saves and settings stay. Refused while the game
/// runs, and for a folder that is not a cache ([`folder_to_clear`]). With `native`, only what the native engine made there.
#[tauri::command]
fn clear_shader_cache(state: State<'_, Launcher>, config: config::Config, native: Option<bool>) -> Reply<u64> {
    let _guard = state.operations.lock().unwrap_or_else(|e| e.into_inner());
    reply((|| {
        anyhow::ensure!(!state.runner.busy(), "Close the game first: its cache is in use.");
        // (The textures made ready lie in the native engine's part of it.)
        state.textures.pause();
        // Windows keeps the files of a game started elsewhere from being deleted; Linux and macOS do not.
        #[cfg(not(windows))]
        anyhow::ensure!(!updater::any_game_runs(), "Close the game first: its cache is in use.");
        #[cfg(windows)]
        let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
        #[cfg(not(windows))]
        let profile = std::env::var_os("HOME").map(PathBuf::from);
        let entries: &[&str] = if native == Some(true) { &[native_engine::FOLDER] } else { &CACHE_ENTRIES };
        clear_cache(&config, &state.base, profile.as_deref(), entries)
    })())
}

/// What the game writes in its cache folder (leonida-core `Config::cache_subdir`: the title's DLL images,
/// DirectStorage's cache, the translated shaders, the pipelines): all that Clear deletes there, in this order. The
/// shaders and pipelines go last: they are what makes the folder the game's cache ([`folder_to_clear`]), so a Clear
/// stopped on the way (a file held open) can be done again.
/// (`native`: the same of the native engine, and the game's program it makes.)
const CACHE_ENTRIES: [&str; 5] = [native_engine::FOLDER, "images", "dstorage", "shaders", "pipelines"];

/// Empties the cache folder a run uses ([`folder_to_clear`]) of what the game writes there ([`CACHE_ENTRIES`]),
/// nothing else in it; the bytes freed come back. `base` is the launcher's own folder, `profile` the user folder.
fn clear_cache(config: &config::Config, base: &Path, profile: Option<&Path>, entries: &[&str]) -> anyhow::Result<u64> {
    let Some(cache) = folder_to_clear(config, base, profile)? else { return Ok(0) };
    let mut freed = 0u64;
    for name in entries {
        let path = cache.join(name);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("Reading {}", path.display())),
        };
        freed += dir_size(&path);
        let kind = meta.file_type();
        let removed = if kind.is_dir() {
            fs::remove_dir_all(&path)
        } else if kind.is_symlink() {
            // The link alone, never what it points to.
            fs::remove_dir(&path).or_else(|_| fs::remove_file(&path))
        } else {
            fs::remove_file(&path)
        };
        removed.with_context(|| format!("Deleting {}", path.display()))?;
    }
    Ok(freed)
}

/// Whether a resolved path is on a drive of this PC (`\\?\C:\…`), not on a share (`\\?\UNC\…`, this PC's own admin
/// share and a mapped network drive too): Clear compares the folders it keeps in their drive form, which a share's
/// form never matches.
fn on_a_local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    cfg!(not(windows))
        || matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_)))
}

/// Whether a resolved path is a drive's or a share's root (`\\?\D:\`, `\\?\UNC\server\share\`, `C:\`): nothing above it.
fn is_drive_root(path: &Path) -> bool {
    path.parent().is_none()
}

/// Whether `inner` is `outer` or a folder inside it, both resolved, compared without letter case as Windows does.
fn within(inner: &Path, outer: &Path) -> bool {
    let parts = |path: &Path| -> Vec<String> {
        path.components().map(|part| part.as_os_str().to_string_lossy().to_lowercase()).collect()
    };
    let (inner, outer) = (parts(inner), parts(outer));
    inner.len() >= outer.len() && inner[..outer.len()] == outer[..]
}

/// The folder Clear empties: the cache folder a run uses ([`process::run_cache_dir`]: the configured one, or one typed
/// in Advanced), resolved first (`..`, links, letter case), as the deletion would reach it; None when it does not
/// exist (nothing to clear). A folder that cannot be read for another reason, or a file in its place, is an error:
/// Clear must not say "Cleared" for a Clear it could not do. Refused: no folder, a relative one, one written with `..` (whatever it resolves to), one
/// on a network path ([`on_a_local_drive`]), a drive's root, and a folder that is or holds the game
/// folder, the data folder (the saves), leonida.exe's folder, the launcher's own folder (`base`) or the user folder
/// (`profile`), or that is inside the data folder, or that holds saves (`7952987A`) though it is not the data folder.
/// Each is compared resolved and without letter case. A folder inside
/// the game folder is taken: Mandy unpacked there keeps its cache there. Last, the folder must look like the game's
/// cache: a `shaders` or `pipelines` folder in it (every run makes `shaders`), or the player's own `images` or
/// `dstorage` would go; with none of [`CACHE_ENTRIES`] in it, there is nothing to clear.
fn folder_to_clear(config: &config::Config, base: &Path, profile: Option<&Path>) -> anyhow::Result<Option<PathBuf>> {
    let typed = process::run_cache_dir(config);
    anyhow::ensure!(!typed.as_os_str().is_empty(), "The cache folder is not set: nothing was deleted.");
    anyhow::ensure!(typed.is_absolute(), "The cache folder is not a full path: nothing was deleted.");
    anyhow::ensure!(
        !typed.components().any(|part| part == std::path::Component::ParentDir),
        "The cache folder is written with `..`: nothing was deleted."
    );
    let unread = |error: std::io::Error| anyhow::anyhow!("The cache folder could not be read ({error}): nothing was deleted.");
    let cache = match fs::canonicalize(&typed) {
        Ok(cache) => cache,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unread(error)),
    };
    anyhow::ensure!(on_a_local_drive(&cache), "The cache folder is on a network path: nothing was deleted.");
    anyhow::ensure!(
        fs::metadata(&cache).map_err(unread)?.is_dir(),
        "The cache folder is a file, not a folder: nothing was deleted."
    );
    anyhow::ensure!(!is_drive_root(&cache), "The cache folder is a drive's root: nothing was deleted.");
    let resolved = |path: &Path| -> Option<PathBuf> {
        (!path.as_os_str().is_empty()).then(|| fs::canonicalize(path).ok()).flatten()
    };
    let paths = &config.paths;
    let kept = [Some(paths.game_dir.as_path()), Some(paths.data_dir.as_path()), paths.leonida_exe.parent(), Some(base), profile];
    let holds_kept = kept.into_iter().flatten().filter_map(resolved).any(|kept| within(&kept, &cache));
    let in_data = resolved(&paths.data_dir).is_some_and(|data| within(&cache, &data));
    anyhow::ensure!(
        !holds_kept && !in_data,
        "The cache folder is, holds or is inside a folder Clear must not empty (the saves, the game, Mandy's or the launcher's own files, the user folder): nothing was deleted."
    );
    anyhow::ensure!(
        !cache.join("7952987A").exists(),
        "The cache folder holds the game's saves (a 7952987A folder): nothing was deleted."
    );
    let holds = |name: &str| fs::symlink_metadata(cache.join(name)).is_ok();
    if !CACHE_ENTRIES.into_iter().any(holds) {
        return Ok(None);
    }
    anyhow::ensure!(
        holds("shaders") || holds("pipelines") || cache.join(native_engine::FOLDER).join("program").is_dir(),
        "The cache folder has no shaders or pipelines folder, so it is not the game's cache: nothing was deleted."
    );
    Ok(Some(cache))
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
        #[cfg(not(windows))]
        {
            return host::open_dir(&logs);
        }
        #[cfg(windows)]
        {
            let explorer = std::env::var_os("WINDIR")
                .map(PathBuf::from)
                .context("The Windows folder could not be located")?
                .join("explorer.exe");
            process::command(explorer)
                .arg(logs)
                .spawn()
                .context("Opening the logs folder")?;
            Ok(())
        }
    })())
}

fn main() {
    // Before anything loads a DLL: never one a mod left beside the launcher.
    #[cfg(windows)]
    dll_search::system32_only();
    // Asked by the launcher it takes the place of (`updater/linux_launcher.rs`): here, everything it needs was found.
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).is_some_and(|asked| asked == updater::linux_launcher::STARTS) {
        return;
    }
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).is_some_and(|asked| asked == updater::mac_app::STARTS) {
        return;
    }
    // Before GTK and any thread: it may start the launcher's window in another process.
    #[cfg(target_os = "linux")]
    let drawing = render::choose();
    // On Linux after the drawing is chosen: the process that only watches the window's holds nothing.
    #[cfg(any(windows, target_os = "linux"))]
    if !single_instance::claim() {
        return;
    }
    start_error::watch();
    let ran = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            // The page follows GTK's animation setting (prefers-reduced-motion): a still picture, no video.
            #[cfg(target_os = "linux")]
            if drawing == render::Mode::Still
                && let Some(settings) = gtk::Settings::default()
            {
                gtk::prelude::GtkSettingsExt::set_gtk_enable_animations(&settings, false);
            }
            // Where launchers up to 2.1.4 kept their files on a PC with this folder: used on only by who has them there.
            let earlier = Path::new("F:/UserData/leonida-launcher");
            let portable = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned))
                .filter(|dir| dir.join("launcher-config.json").is_file());
            let base = if let Some(dir) = portable {
                dir
            } else if earlier.join("launcher-config.json").is_file() {
                earlier.to_owned()
            } else {
                app.path().app_config_dir()?
            };
            start_error::speak(&base);
            let core_exe = Config::saved_in(&base).map(|config| config.paths.leonida_exe).unwrap_or_default();
            updater::clean_up_after_update(&core_exe);
            #[cfg(target_os = "macos")]
            if let Some(app) = std::env::current_exe().ok().as_deref().and_then(updater::mac_app::app_of) {
                updater::mac_app::clean_up(&app);
            }
            // Beside the leonida.exe in use, and beside this launcher when it is another folder.
            {
                let exes = [Some(core_exe.clone()), std::env::current_exe().ok()].into_iter().flatten();
                let mut dirs: Vec<PathBuf> = exes.filter_map(|exe| exe.parent().map(Path::to_owned)).collect();
                dirs.retain(|dir| dir.join(selfinstall::GAME_RUNTIME).is_file());
                dirs.dedup_by(|one, other| selfinstall::same_dir(one, other));
                dirs.iter().for_each(|dir| native_engine::settle(dir, &|line| updater::log_line(&base, line)));
            }
            live_count::catch_up(&base);
            mods::sources::tidy(&base);
            #[cfg(target_os = "macos")]
            if let Ok(config) = Config::load(&base) {
                mac::first_options(&config);
                mac::ask_for_the_game(&config);
            }
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            app.manage(Launcher {
                base,
                operations: Arc::default(),
                settings_io: Arc::default(),
                runner: process::Runner::default(),
                benchmark: Arc::default(),
                textures: textures::Control::default(),
                file_check: Arc::default(),
                file_check_cancel: Arc::default(),
                fix_cancel: Arc::default(),
                report: Arc::default(),
            });
            let window = &app.config().app.windows[0];
            let window = tauri::WebviewWindowBuilder::from_config(app, window)?
                .data_directory(webview_data)
                .visible(false);
            // A Mac's window has macOS' own three buttons, over the left end of our bar (`TopBar.svelte`), its corners and its full screen.
            #[cfg(target_os = "macos")]
            let window = window
                .decorations(true)
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true)
                .traffic_light_position(tauri::LogicalPosition::new(20.0, 37.0));
            // A Wayland window has no screen until it is shown: it is made in the size of the main one.
            #[cfg(target_os = "linux")]
            let window = match app
                .primary_monitor()
                .ok()
                .flatten()
                .or_else(|| app.available_monitors().ok().and_then(|mut m| m.drain(..).next()))
            {
                Some(monitor) => {
                    let scale = monitor.scale_factor().max(0.5);
                    let area = monitor.work_area().size;
                    let (width, height) = window_size(f64::from(area.width) / scale, f64::from(area.height) / scale);
                    window.inner_size(width, height)
                }
                None => window,
            };
            let window = window.build()?;
            // Sized to the screen it opens on (a share of its work area, between the configured size and a cap),
            // then centred, before it is shown: no jump on a small laptop or a 4K screen.
            let monitor = window.current_monitor().ok().flatten();
            #[cfg(target_os = "linux")]
            let monitor = monitor.or_else(|| window.primary_monitor().ok().flatten());
            if let Some(monitor) = monitor {
                let scale = monitor.scale_factor().max(0.5);
                let area = monitor.work_area().size;
                let (width, height) = window_size(f64::from(area.width) / scale, f64::from(area.height) / scale);
                let _ = window.set_size(tauri::LogicalSize::new(width, height));
            }
            let _ = window.center();
            let _ = window.show();
            start_error::opened();
            #[cfg(windows)]
            single_instance::listen(move || {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            });
            #[cfg(target_os = "linux")]
            single_instance::listen(move |token| {
                let front = window.clone();
                let _ = window.run_on_main_thread(move || {
                    linux::use_activation_token(&token);
                    let _ = front.unminimize();
                    let _ = front.show();
                    let _ = front.set_focus();
                });
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                // Out of sight at once: a game that finishes its save takes a moment.
                let _ = window.hide();
                window.state::<Launcher>().textures.pause();
                window.state::<Launcher>().runner.stop_and_wait();
                window.state::<Launcher>().benchmark.cancel.store(true, Ordering::Release);
                window.state::<Launcher>().fix_cancel.store(true, Ordering::SeqCst);
                // The launcher ends right after: what sets Proton up (tar, umu-run) is stopped first, not left behind.
                #[cfg(target_os = "linux")]
                proton_setup::wait_for_its_end(std::time::Duration::from_secs(4));
                live_count::closing(&window.state::<Launcher>().base);
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            find_game,
            game_near,
            clear_shader_cache,
            hardware_info,
            launcher_stats,
            prepare_status,
            native_engine,
            textures_ahead,
            card_textures,
            clear_card_textures,
            start_textures,
            pause_textures,
            delete_textures,
            check_path,
            save_config,
            load_settings,
            save_settings,
            start_check,
            quit_apps,
            fetch_metal,
            metal_image,
            take_metal,
            start_process,
            stop_process,
            benchmark_history,
            start_benchmark,
            stop_benchmark,
            save_benchmark_report,
            save_benchmark_frames,
            copy_info,
            save_logs,
            prepare_report,
            send_report,
            save_report,
            my_reports,
            my_reports_seen,
            reports_blocked,
            write_back,
            check_game_files,
            cancel_game_files_check,
            runtime_status,
            install_runtimes,
            import_runtime,
            remove_runtime,
            mods_status,
            install_mod,
            mod_changes,
            forget_mod_changes,
            remove_mod,
            look_at_mod,
            import_mod,
            adopt_mod,
            open_mod_page,
            check_mod_release,
            game_displays,
            players_now,
            playtime_seconds,
            reset_playtime,
            switch_mods,
            mod_sources,
            add_mod_source,
            remove_mod_source,
            mod_source_offers,
            fetch_source_mod,
            forget_source_mod,
            open_source_mod_page,
            save_mod_order,
            back_to_good_mods,
            mods_failure_seen,
            mod_settings,
            save_mod_settings,
            undo_mod_change,
            mod_version_back,
            clear_mod_history,
            mod_profile,
            check_update,
            team_message,
            open_message_link,
            install_update,
            look_at_zip,
            install_zip,
            older_versions,
            fetch_older,
            open_logs,
            open_link,
            create_shortcuts,
            self_install_target,
            self_install,
            finish_self_install,
            pc_checks,
            pc_fix,
            cancel_pc_fix,
            ditto_found,
            fg_tools,
            recommend,
            find_saves,
            current_save,
            import_saves,
            usable_save_folder,
            window_is_foreground,
        ])
        .run(tauri::generate_context!());
    if let Err(error) = ran {
        start_error::show(&error.to_string());
        std::process::exit(1);
    }
}

/// The launcher window's size on a screen whose work area is `screen_w` x `screen_h` logical pixels: about three
/// quarters of it, never under the configured 1040 x 700 (nor over the screen), never over 1600 x 1060.
fn window_size(screen_w: f64, screen_h: f64) -> (f64, f64) {
    let fit = |share: f64, screen: f64, least: f64, most: f64| (screen * share).clamp(least, most).min(screen);
    (fit(0.72, screen_w, 1040.0, 1600.0), fit(0.80, screen_h, 700.0, 1060.0))
}

#[cfg(test)]
mod tests {
    /// A launcher as at its start: it started no game.
    #[cfg(any(windows, target_os = "linux"))]
    fn launcher(base: &std::path::Path) -> super::Launcher {
        use std::sync::Arc;
        super::Launcher {
            base: base.to_owned(),
            operations: Arc::default(),
            settings_io: Arc::default(),
            runner: super::process::Runner::default(),
            benchmark: Arc::default(),
            textures: super::textures::Control::default(),
            file_check: Arc::default(),
            file_check_cancel: Arc::default(),
            fix_cancel: Arc::default(),
            report: Arc::default(),
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn nothing_changes_in_the_mods_folder_while_a_game_runs_whoever_started_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = super::updater::tests::a_game(dir.path());
        let mut touched = false;
        let refused = super::mod_operation(&launcher(dir.path()), &dir.path().join("leonida.exe"), |_| {
            touched = true;
            Ok(Vec::new())
        });
        game.kill().unwrap();
        game.wait().unwrap();
        assert!(!touched, "the mods folder was changed under the game");
        assert!(refused.unwrap_err().to_string().starts_with("[game-running] "));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_driver_of_a_bc_250_is_not_taken_away_while_a_game_runs() {
        let dir = tempfile::tempdir().unwrap();
        let state = launcher(dir.path());
        assert!(super::fix_waits_for_the_game(&state, "bc250_own").is_ok());
        let mut game = super::updater::tests::a_game(dir.path());
        // (An emulated PC takes a moment to show a process under its name.)
        let refused = (0..100).find_map(|_| {
            let refused = super::fix_waits_for_the_game(&state, "bc250_own").err();
            if refused.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            refused
        });
        let others = super::fix_waits_for_the_game(&state, "bc250");
        game.kill().unwrap();
        game.wait().unwrap();
        assert!(refused.unwrap().to_string().starts_with("[game-running] "));
        assert!(others.is_ok());
    }

    /// A download takes its time: a game started meanwhile is seen before a file of the mods folder is touched.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_game_started_during_the_download_of_a_mod_holds_its_install() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods");
        let entry = super::mods::find("x3gps").unwrap();
        let mut game = None;
        let refused = super::install_downloaded(&launcher(dir.path()), entry, &mods, &mut |_| {
            game = Some(super::updater::tests::a_game(dir.path()));
            Ok(tempfile::tempfile()?)
        });
        let mut game = game.expect("its file is downloaded");
        game.kill().unwrap();
        game.wait().unwrap();
        let refused = refused.unwrap_err().to_string();
        assert!(refused.starts_with("[game-running] "), "{refused}");
        assert!(!mods.exists(), "nothing was written");
    }

    #[test]
    fn the_window_grows_with_the_screen_within_bounds() {
        // 1366 x 728 laptop work area: the configured size, capped by the screen.
        assert_eq!(super::window_size(1366.0, 728.0), (1040.0, 700.0));
        // 1920 x 1032 (1080p with a taskbar): about three quarters.
        let (w, h) = super::window_size(1920.0, 1032.0);
        assert!((w - 1382.4).abs() < 0.01 && (h - 825.6).abs() < 0.01, "{w} x {h}");
        // 2560 x 1392 and a 4K screen at 100 %: capped.
        assert_eq!(super::window_size(2560.0, 1392.0), (1600.0, 1060.0));
        assert_eq!(super::window_size(3840.0, 2112.0), (1600.0, 1060.0));
        // A screen smaller than the configured size: never larger than the screen.
        assert_eq!(super::window_size(1000.0, 650.0), (1000.0, 650.0));
    }

    use super::*;

    /// Mandy's pages: where the last book says, else where the list does, on a host that is still its own.
    #[test]
    fn a_link_to_mandy_follows_the_address_book() {
        use address_book::tests::{known, known_without};
        let version = updater::CURRENT_VERSION;
        let of = |name: &str, book: &address_book::Known| community_link(name, book).unwrap();
        let none = address_book::Known::default();
        assert_eq!(of("mandy-releases", &none), "https://git.forge.example/Mandy/Mandy/releases");
        assert_eq!(of("release-notes", &none), format!("https://git.forge.example/Mandy/Mandy/releases/tag/v{version}"));
        let zip = "https://code.new.example/team/mandy/releases/download/v2.3.0/mandy-win64.zip";
        assert_eq!(of("mandy-releases", &known("2.3.0", "", &[zip], true)), "https://code.new.example/team/mandy/releases");
        let (plain, forge) = (&["https://new.example/a.zip"][..], &["forge.example"][..]);
        assert_eq!(of("mandy-releases", &known_without(forge, "2.3.0", "", plain, true)), "https://github.com/sample-team/mandy/releases");
        assert!(community_link("release-notes", &known_without(&["forge.example", "github.com"], "2.3.0", "", plain, true)).is_err());
        assert!(community_link("virage", &known_without(&["github.com"], "2.3.0", "", plain, true)).is_ok());
        assert!(community_link("else", &none).is_err());
    }

    /// Clear shader cache empties the cache folder the run uses (a LEONIDA_CACHE_DIR typed in Advanced wins), never the
    /// configured one PLAY does not use then.
    #[test]
    fn clear_empties_the_cache_folder_the_run_uses() {
        let temp = tempfile::tempdir().unwrap();
        let configured = temp.path().join("configured");
        let typed = temp.path().join("typed");
        for dir in [&configured, &typed] {
            fs::create_dir_all(dir.join("shaders")).unwrap();
            fs::write(dir.join("shaders").join("a.bin"), b"1234").unwrap();
        }
        let mut config = Config::default();
        config.paths.cache_dir = configured.clone();
        config.launch.advanced = format!("LEONIDA_CACHE_DIR={}", typed.display());
        assert_eq!(clear_cache(&config, Path::new(""), None, &CACHE_ENTRIES).unwrap(), 4);
        assert!(fs::read_dir(&typed).unwrap().next().is_none(), "the typed folder is emptied");
        assert!(configured.join("shaders").join("a.bin").is_file(), "the configured folder is left as it is");
    }

    /// Clear's refusal for a folder that is, holds or is inside one it keeps.
    const KEPT: &str = "The cache folder is, holds or is inside a folder Clear must not empty (the saves, the game, Mandy's or the launcher's own files, the user folder): nothing was deleted.";

    /// A launcher's folders in `root`, as a player has them: the game folder, Mandy's package (its `bin` with
    /// leonida.exe, its `data` with the saves' folder, its `cache` with what the game writes there and two entries
    /// it does not), the launcher's own folder and a user folder.
    struct Layout {
        root: tempfile::TempDir,
        config: Config,
    }

    impl Layout {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let at = |rel: &str| root.path().join(rel);
            for dir in ["Games/TheGame", "Mandy/bin", "Mandy/data/7952987A", "Launcher", "Profile"] {
                fs::create_dir_all(at(dir)).unwrap();
            }
            for entry in ["shaders", "pipelines", "images", "dstorage", "keep"] {
                fs::create_dir_all(at("Mandy/cache").join(entry)).unwrap();
                fs::write(at("Mandy/cache").join(entry).join("a.bin"), b"1234").unwrap();
            }
            fs::write(at("Mandy/cache/notes.txt"), b"12").unwrap();
            fs::write(at("Games/TheGame").join(config::GAME_EXE), b"exe").unwrap();
            fs::write(at("Mandy/bin/leonida.exe"), b"exe").unwrap();
            let mut config = Config::default();
            config.paths.game_dir = at("Games/TheGame");
            config.paths.leonida_exe = at("Mandy/bin/leonida.exe");
            config.paths.data_dir = at("Mandy/data");
            config.paths.cache_dir = at("Mandy/cache");
            Self { root, config }
        }

        fn at(&self, rel: &str) -> PathBuf {
            self.root.path().join(rel)
        }

        /// The folder Clear would empty with `typed` as the cache folder in Advanced ("" types none). Deletes nothing.
        fn clear(&self, typed: &str) -> anyhow::Result<Option<PathBuf>> {
            let mut config = self.config.clone();
            if !typed.is_empty() {
                config.launch.advanced = format!("LEONIDA_CACHE_DIR={typed}");
            }
            folder_to_clear(&config, &self.at("Launcher"), Some(&self.at("Profile")))
        }

        /// The refusal Clear gives with `typed`; panics when it would clear something.
        fn refused(&self, typed: &str) -> String {
            match self.clear(typed) {
                Err(error) => error.to_string(),
                Ok(folder) => panic!("{typed}: Clear would empty {folder:?}"),
            }
        }
    }

    /// Clear refuses a folder written with `..`, wherever it resolves: above the game and the saves, a drive's root,
    /// or even the cache folder itself.
    #[test]
    fn clear_refuses_a_folder_written_with_parent_steps() {
        let layout = Layout::new();
        let drive: PathBuf = layout.at("Mandy").components().take(2).collect();
        for up in [
            layout.at("Games/TheGame").join("..").join(".."),
            layout.at("x").join(".."),
            drive.join(".."),
            layout.at("Mandy/bin").join("..").join("cache"),
        ] {
            let refused = layout.refused(&up.to_string_lossy());
            assert_eq!(refused, "The cache folder is written with `..`: nothing was deleted.", "{}", up.display());
        }
    }

    /// Run whole on a folder that holds the game and the saves (`<root>\x\..`), Clear deletes nothing.
    #[test]
    fn clear_run_on_a_folder_above_the_game_and_the_saves_deletes_nothing() {
        let layout = Layout::new();
        fs::write(layout.at("Mandy/data/7952987A/save.dat"), b"save").unwrap();
        fs::create_dir_all(layout.at("shaders")).unwrap();
        let mut config = layout.config.clone();
        config.launch.advanced = format!("LEONIDA_CACHE_DIR={}", layout.at("x").join("..").display());
        assert!(clear_cache(&config, &layout.at("Launcher"), Some(&layout.at("Profile")), &CACHE_ENTRIES).is_err());
        assert!(layout.at("Games/TheGame").join(config::GAME_EXE).is_file());
        assert!(layout.at("Mandy/data/7952987A/save.dat").is_file());
        assert!(layout.at("shaders").is_dir());
    }

    /// Windows paths ignore letter case: a parent of the saves typed in other letters is still their parent.
    #[cfg(windows)]
    #[test]
    fn clear_refuses_a_parent_of_the_saves_typed_in_other_letters() {
        let layout = Layout::new();
        let lower = layout.at("Mandy").to_string_lossy().to_lowercase();
        assert_eq!(layout.refused(&lower), KEPT);
        let upper = layout.at("Mandy").to_string_lossy().to_uppercase();
        assert_eq!(layout.refused(&upper), KEPT);
    }

    /// `path`, on a drive, reached through that drive's admin share on this PC: `host` is `\\localhost`,
    /// `\\127.0.0.1` or `\\?\UNC\localhost`.
    #[cfg(windows)]
    fn through_the_share(path: &Path, host: &str) -> String {
        let text = path.to_string_lossy().replace('/', "\\");
        let (drive, rest) = text.split_once(":\\").expect("a path on a drive");
        format!("{host}\\{drive}$\\{rest}")
    }

    /// A folder reached through a share (this PC's own admin share too: `\\localhost\C$\…`) is refused: its
    /// resolved form never matches the drive form of the folders Clear keeps. Asked of the game folder, the saves'
    /// folder, Mandy's, the launcher's and the cache itself; a form the PC does not resolve (no admin share) is skipped.
    #[cfg(windows)]
    #[test]
    fn clear_refuses_a_folder_reached_through_a_network_path() {
        let layout = Layout::new();
        let mut asked = 0;
        for host in [r"\\localhost", r"\\127.0.0.1", r"\\?\UNC\localhost"] {
            for rel in ["Games/TheGame", "Mandy/data/7952987A", "Mandy", "Launcher", "Mandy/cache"] {
                let typed = through_the_share(&layout.at(rel), host);
                if fs::metadata(&typed).is_err() {
                    eprintln!("skipped, not reachable here: {typed}");
                    continue;
                }
                asked += 1;
                assert_eq!(layout.refused(&typed), "The cache folder is on a network path: nothing was deleted.", "{typed}");
            }
        }
        eprintln!("network paths asked: {asked} of 15");
    }

    /// A drive's root is never a cache folder, refused as a root before any other rule (the root holds the kept
    /// folders too). The guard is only asked: it deletes nothing.
    #[test]
    fn clear_refuses_a_drive_root() {
        let layout = Layout::new();
        let take = if cfg!(windows) { 2 } else { 1 };
        let root: PathBuf = layout.at("Mandy").components().take(take).collect();
        let refused = layout.refused(&root.to_string_lossy());
        assert_eq!(refused, "The cache folder is a drive's root: nothing was deleted.", "{}", root.display());
    }

    /// A root is a path with nothing above it: a drive's, verbatim or not, and a share's (Windows paths).
    #[cfg(windows)]
    #[test]
    fn a_drive_root_is_a_path_with_nothing_above_it() {
        for root in [r"\\?\D:\", r"\\?\UNC\server\share\", r"C:\", r"\\server\share\"] {
            assert!(is_drive_root(Path::new(root)), "{root}");
        }
        for folder in [r"\\?\D:\cache", r"\\?\UNC\server\share\cache", r"C:\cache"] {
            assert!(!is_drive_root(Path::new(folder)), "{folder}");
        }
    }

    /// The saves kept apart from Mandy (`Saves\data`, the configured data folder): a cache-looking folder holding it
    /// is refused by the data-folder rule alone (no other kept folder is in it, and no `7952987A` beside it).
    #[test]
    fn clear_refuses_a_folder_holding_a_data_folder_kept_apart() {
        let layout = Layout::new();
        fs::create_dir_all(layout.at("Saves/data/7952987A")).unwrap();
        fs::create_dir_all(layout.at("Saves/shaders")).unwrap();
        let mut config = layout.config.clone();
        config.paths.data_dir = layout.at("Saves/data");
        config.launch.advanced = format!("LEONIDA_CACHE_DIR={}", layout.at("Saves").display());
        let error = folder_to_clear(&config, &layout.at("Launcher"), Some(&layout.at("Profile"))).unwrap_err();
        assert_eq!(error.to_string(), KEPT);
    }

    /// A cache-looking folder that holds the game's saves (`7952987A`) but is not the configured data folder (saves
    /// copied aside, an older data folder) is refused by that rule alone.
    #[test]
    fn clear_refuses_a_folder_holding_saves_that_is_not_the_data_folder() {
        let layout = Layout::new();
        fs::create_dir_all(layout.at("OldSaves/7952987A")).unwrap();
        fs::create_dir_all(layout.at("OldSaves/shaders")).unwrap();
        let refused = layout.refused(&layout.at("OldSaves").to_string_lossy());
        assert_eq!(refused, "The cache folder holds the game's saves (a 7952987A folder): nothing was deleted.");
    }

    /// Clear refuses the game folder, the data folder, the saves' folder, leonida.exe's folder, the launcher's own
    /// folder and the user folder, and any folder holding one of them.
    #[test]
    fn clear_refuses_the_folders_it_must_not_empty_and_their_parents() {
        let layout = Layout::new();
        for rel in ["Games/TheGame", "Games", "Mandy/data", "Mandy/data/7952987A", "Mandy", "Mandy/bin", "Launcher", "Profile"]
        {
            assert_eq!(layout.refused(&layout.at(rel).to_string_lossy()), KEPT, "{rel}");
        }
    }

    /// A folder inside the data folder holds the game's files beside the saves: refused too.
    #[test]
    fn clear_refuses_a_folder_inside_the_data_folder() {
        let layout = Layout::new();
        fs::create_dir_all(layout.at("Mandy/data/cache")).unwrap();
        assert_eq!(layout.refused(&layout.at("Mandy/data/cache").to_string_lossy()), KEPT);
    }

    /// A relative cache folder is refused as not a full path; no folder at all, as not set.
    #[test]
    fn clear_refuses_a_relative_or_empty_cache_folder() {
        let layout = Layout::new();
        assert_eq!(layout.refused("cache"), "The cache folder is not a full path: nothing was deleted.");
        let mut none = layout.config.clone();
        none.paths.cache_dir = PathBuf::new();
        let error = folder_to_clear(&none, &layout.at("Launcher"), Some(&layout.at("Profile"))).unwrap_err();
        assert_eq!(error.to_string(), "The cache folder is not set: nothing was deleted.");
    }

    /// After a package's install PLAY starts its program, not the one used before, with that one's shader folder left too.
    #[test]
    fn play_starts_what_the_package_installed() {
        let root = tempfile::tempdir().unwrap();
        let (base, old, home) = (root.path().join("base"), root.path().join("unpacked"), root.path().join("Mandy"));
        for dir in [&base, &old.join("shader-replace"), &home] {
            fs::create_dir_all(dir).unwrap();
        }
        for dir in [&old, &home] {
            fs::write(dir.join("leonida.exe"), b"a game").unwrap();
        }
        let mut config = Config::initial(&base);
        config.paths.leonida_exe = old.join("leonida.exe");
        config.paths.shader_replace = old.join("shader-replace");
        config.save(&base).unwrap();
        let left = selfinstall::left_for_the_package(&config.paths.leonida_exe, &home);
        remember_install(&base, &home, left.as_deref());
        let now = Config::load(&base).unwrap();
        assert_eq!(now.install_dir, home);
        assert_eq!(now.paths.leonida_exe, home.join("leonida.exe"));
        assert_eq!(now.paths.shader_replace, home.join("shader-replace"));
    }

    /// The configured cache folder and one typed in Advanced (in other letters) are cleared, resolved; the package's
    /// cache inside the game folder too (Mandy unpacked there); a folder that does not exist leaves nothing to clear.
    #[test]
    fn clear_takes_a_cache_folder_and_resolves_it() {
        let layout = Layout::new();
        let cache = fs::canonicalize(layout.at("Mandy/cache")).unwrap();
        assert_eq!(layout.clear("").unwrap(), Some(cache.clone()));
        #[cfg(windows)]
        {
            let typed = layout.at("Mandy/cache").to_string_lossy().to_uppercase();
            assert_eq!(layout.clear(&typed).unwrap(), Some(cache));
        }
        #[cfg(not(windows))]
        let _ = cache;
        fs::create_dir_all(layout.at("Games/TheGame/cache/shaders")).unwrap();
        assert!(layout.clear(&layout.at("Games/TheGame/cache").to_string_lossy()).unwrap().is_some());
        assert_eq!(layout.clear(&layout.at("Nowhere").to_string_lossy()).unwrap(), None);
    }

    /// Clear takes only a folder that looks like the game's cache: a `shaders` or `pipelines` folder in it (every run
    /// makes `shaders`). A folder of the player's with an `images` or `dstorage` folder of its own is refused and keeps
    /// them; a folder with none of the game's four is left alone (nothing to clear, as after a first Clear).
    #[test]
    fn clear_takes_only_a_folder_that_looks_like_the_games_cache() {
        let layout = Layout::new();
        for entry in ["images", "dstorage"] {
            fs::create_dir_all(layout.at("Photos").join(entry)).unwrap();
            fs::write(layout.at("Photos").join(entry).join("cat.jpg"), b"cat").unwrap();
        }
        let mut config = layout.config.clone();
        config.launch.advanced = format!("LEONIDA_CACHE_DIR={}", layout.at("Photos").display());
        let error = clear_cache(&config, &layout.at("Launcher"), Some(&layout.at("Profile")), &CACHE_ENTRIES).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The cache folder has no shaders or pipelines folder, so it is not the game's cache: nothing was deleted."
        );
        assert!(layout.at("Photos/images/cat.jpg").is_file() && layout.at("Photos/dstorage/cat.jpg").is_file());
        fs::create_dir_all(layout.at("Empty/keep")).unwrap();
        assert_eq!(layout.clear(&layout.at("Empty").to_string_lossy()).unwrap(), None);
        for entry in ["shaders", "pipelines"] {
            fs::create_dir_all(layout.at("Only").join(entry)).unwrap();
            assert!(layout.clear(&layout.at("Only").to_string_lossy()).unwrap().is_some(), "{entry}");
            fs::remove_dir(layout.at("Only").join(entry)).unwrap();
        }
    }

    /// A junction in the cache (`pipelines` linked to a folder elsewhere; no admin right needed) is removed as a link:
    /// what it points to stays, and its bytes are not counted as freed.
    #[cfg(windows)]
    #[test]
    fn clear_removes_a_junction_in_the_cache_not_what_it_points_to() {
        let layout = Layout::new();
        let link = layout.at("Mandy/cache/pipelines");
        fs::remove_dir_all(&link).unwrap();
        fs::create_dir_all(layout.at("Outside")).unwrap();
        fs::write(layout.at("Outside/keep.dat"), b"keep-me").unwrap();
        let windows = |path: PathBuf| path.to_string_lossy().replace('/', "\\");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &windows(link.clone()), &windows(layout.at("Outside"))])
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        assert!(layout.at("Mandy/cache/pipelines/keep.dat").is_file(), "the junction leads to the file");
        let freed = clear_cache(&layout.config, &layout.at("Launcher"), Some(&layout.at("Profile")), &CACHE_ENTRIES).unwrap();
        assert!(fs::symlink_metadata(&link).is_err(), "the junction is gone");
        assert!(layout.at("Outside/keep.dat").is_file(), "what it pointed to stays");
        assert_eq!(freed, 12, "shaders, images and dstorage, 4 bytes each; nothing behind the junction");
    }

    /// A Clear that cannot be done says why, never "Cleared" with nothing freed: a folder that cannot be read (any
    /// reason but its absence; here a name Windows refuses), a file where the folder should be, and an entry that
    /// cannot be deleted (a file another program holds open), which stays.
    #[cfg(windows)]
    #[test]
    fn a_clear_that_fails_says_why() {
        use std::os::windows::fs::OpenOptionsExt;
        let layout = Layout::new();
        let clear = |typed: &Path| {
            let mut config = layout.config.clone();
            config.launch.advanced = format!("LEONIDA_CACHE_DIR={}", typed.display());
            clear_cache(&config, &layout.at("Launcher"), Some(&layout.at("Profile")), &CACHE_ENTRIES)
        };
        let error = clear(&layout.at("bad<name")).unwrap_err().to_string();
        assert!(error.starts_with("The cache folder could not be read ("), "{error}");
        assert!(error.ends_with("): nothing was deleted."), "{error}");
        fs::write(layout.at("AFile"), b"x").unwrap();
        let error = clear(&layout.at("AFile")).unwrap_err().to_string();
        assert_eq!(error, "The cache folder is a file, not a folder: nothing was deleted.");
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(layout.at("Mandy/cache/shaders/a.bin")).unwrap();
        let error = clear(&layout.at("Mandy/cache")).unwrap_err().to_string();
        drop(held);
        assert!(error.starts_with("Deleting "), "{error}");
        assert!(layout.at("Mandy/cache/shaders/a.bin").is_file());
    }

    /// A Clear stopped by a file held open in `images` leaves the folder still looking like the game's cache: once the
    /// file is let go, the next Clear does it all (`shaders` and `pipelines` go last).
    #[cfg(windows)]
    #[test]
    fn a_clear_stopped_by_a_held_file_can_be_done_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let layout = Layout::new();
        let clear = || clear_cache(&layout.config, &layout.at("Launcher"), Some(&layout.at("Profile")), &CACHE_ENTRIES);
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(layout.at("Mandy/cache/images/a.bin")).unwrap();
        let error = clear().unwrap_err().to_string();
        drop(held);
        assert!(error.starts_with("Deleting "), "{error}");
        assert_eq!(clear().unwrap(), 16, "shaders, pipelines, images and dstorage, 4 bytes each");
        for entry in CACHE_ENTRIES {
            assert!(fs::symlink_metadata(layout.at("Mandy/cache").join(entry)).is_err(), "{entry}");
        }
    }

    /// Clear deletes what the game writes in its cache folder (shaders, pipelines, images, dstorage), nothing else
    /// that is there.
    #[test]
    fn clear_deletes_only_what_the_game_writes_in_its_cache() {
        let layout = Layout::new();
        let freed = clear_cache(&layout.config, &layout.at("Launcher"), Some(&layout.at("Profile")), &CACHE_ENTRIES).unwrap();
        assert_eq!(freed, 16);
        let left: Vec<String> = fs::read_dir(layout.at("Mandy/cache"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(layout.at("Mandy/cache/keep/a.bin").is_file());
        assert!(layout.at("Mandy/cache/notes.txt").is_file());
    }

    /// The native engine's part goes alone when asked, and with the rest otherwise. A folder only it wrote in is a cache too.
    #[test]
    fn what_the_native_engine_made_is_cleared_alone_or_with_the_rest() {
        let layout = Layout::new();
        let made = layout.at("Mandy/cache/native/program");
        let make = || {
            fs::create_dir_all(&made).unwrap();
            fs::write(made.join("render.pack"), b"12345").unwrap();
        };
        let clear = |entries: &[&str]| clear_cache(&layout.config, &layout.at("Launcher"), Some(&layout.at("Profile")), entries).unwrap();
        make();
        assert_eq!(clear(&[native_engine::FOLDER]), 5);
        assert!(!layout.at("Mandy/cache/native").exists() && layout.at("Mandy/cache/shaders/a.bin").is_file());
        make();
        assert_eq!(clear(&CACHE_ENTRIES), 16 + 5);
        make();
        assert_eq!(clear(&CACHE_ENTRIES), 5);
    }

    /// The commands that ask whether the game is prepared, the page's and the benchmark's own, ask it in one place
    /// ([`prepared`]). A Tauri command cannot be called without the app around it, so their bodies are read here.
    #[test]
    fn the_commands_ask_in_one_place_whether_the_game_is_prepared() {
        let source = include_str!("main.rs");
        for (command, asks) in [("prepare_status(", "prepared(&base, &config)"), ("start_benchmark(", "prepared(&state.base, &config)")] {
            let start = source.find(&format!("async fn {command}")).expect(command);
            let body = &source[start..];
            let body = &body[..body.find("\n}").expect("the command's end")];
            assert!(body.contains(asks), "{body}");
            assert!(!body.contains("prepare_state") && !body.contains("cache_dir") && !body.contains("Identity::of"), "{body}");
        }
    }

    /// Who plays with the native engine alone has never prepared the usual one, and is asked for the native one's.
    #[test]
    fn the_engine_that_is_chosen_says_whether_it_is_prepared() {
        let base = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.cache_dir = base.path().join("cache");
        let native = config.paths.cache_dir.join("native");
        std::fs::create_dir_all(native.join("program")).unwrap();
        std::fs::create_dir_all(native.join("pipelines/pc")).unwrap();
        for file in ["program/render.pack", "program/render.pack.from", "pipelines/pc/ready-1.bin"] {
            std::fs::write(native.join(file), "x").unwrap();
        }
        let is = |config: &Config| prepared(base.path(), config) == stats::PrepareState::Prepared;
        // (A Mac has the native engine alone.)
        assert!(cfg!(target_os = "macos") || !is(&config), "the usual engine, which made nothing here");
        config.launch.engine = "native".into();
        assert!(is(&config), "the native engine, which made all of it");
        std::fs::remove_file(native.join("pipelines/pc/ready-1.bin")).unwrap();
        assert!(!is(&config), "its pipelines are missing");
    }
}
