//! Run the published VIrage package and retain its local results.

use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    Config,
    config::{self,
    diagnostics,
    GAME_EXE},
    native_engine,
    process,
    runtimes,
    settings::{self,
    stats::PrepareState,
    Values},
};

const VERSION: &str = "0.7.2";
const PACKAGE: &str = "virage-v0.7.2-win-x64";
const URL: &str =
    "https://github.com/VIrage-bench/VIrage/releases/download/v0.7.2/virage-v0.7.2-win-x64.zip";
const SHA256: &str = "f460b2c2f6192d60245040e6ea99ec708b5ce478471a0e466d0d54da227108f5";
const TRACKS: &[&str] = &[
    "virage-reference",
    "atlantic",
    "atlantic-day-night",
    "abismo-key-road",
    "vice-city-downtown-1",
    "atlantic-coast",
    "port-gellhorn-road",
    "jason-house",
    "fast-drive",
    "emerald-spring",
];

#[derive(Default)]
pub struct Control {
    pub active: AtomicBool,
    pub cancel: AtomicBool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    track: String,
    repeats: u8,
    warmup: bool,
    uncapped: bool,
    note: String,
    variants: Vec<Variant>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Variant {
    resolution: String,
    profile: String,
    upscaler: String,
    upscaler_mode: String,
    texture_detail: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    batch: String,
    variant: usize,
    repeat: u8,
    warmup: bool,
    warmed: bool,
    started: u64,
    duration: Option<u64>,
    track: String,
    note: String,
    status: String,
    message: Option<String>,
    settings: Values,
    mandy: String,
    virage: String,
    adapter: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Summary {
    fps_mean: f64,
    frametime_p95_ms: f64,
    frametime_p99_ms: f64,
}

#[derive(Deserialize, Serialize)]
struct Pass {
    name: String,
    summary: Option<Summary>,
}

#[derive(Deserialize)]
struct Track {
    sha256: String,
}

#[derive(Deserialize)]
struct Report {
    status: String,
    reason: Option<String>,
    track: Track,
    summary: Option<Summary>,
    #[serde(default)]
    passes: Vec<Pass>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    id: String,
    #[serde(flatten)]
    meta: Metadata,
    track_hash: Option<String>,
    summary: Option<Summary>,
    passes: Vec<Pass>,
}

#[derive(Serialize)]
pub struct Overview {
    active: bool,
    runs: Vec<Entry>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn directories(path: &Path) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|ty| ty.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write_metadata(dir: &Path, meta: &Metadata) -> Result<()> {
    let mut json = serde_json::to_vec_pretty(meta)?;
    json.push(b'\n');
    settings::atomic_write(&dir.join("mandy.json"), &json)
}

fn report(dir: &Path) -> Option<(PathBuf, Report)> {
    directories(dir).into_iter().find_map(|path| {
        let report = read_json(&path.join("run.json"))?;
        Some((path, report))
    })
}

pub fn overview(base: &Path, control: &Control) -> Overview {
    let active = control.active.load(Ordering::Acquire);
    let mut runs: Vec<_> = directories(&base.join("benchmarks"))
        .into_iter()
        .filter_map(|path| {
            let mut meta: Metadata = read_json(&path.join("mandy.json"))?;
            let saved = report(&path).map(|(_, report)| report);
            if !active && meta.status == "running" {
                meta.status = "interrupted".to_owned();
            }
            let id = path.file_name()?.to_str()?.to_owned();
            let (track_hash, summary, passes) = saved.map_or((None, None, Vec::new()), |report| {
                (Some(report.track.sha256), report.summary, report.passes)
            });
            Some(Entry {
                id,
                meta,
                track_hash,
                summary,
                passes,
            })
        })
        .collect();
    runs.sort_by(|a, b| (&b.meta.started, &b.id).cmp(&(&a.meta.started, &a.id)));
    Overview { active, runs }
}

fn install(base: &Path) -> Result<PathBuf> {
    let tools = base.join("benchmark-tools");
    let installed = tools.join(PACKAGE);
    if installed.join("virage.exe").is_file()
        && installed.join("tools/virage.dll").is_file()
        && installed.join("manifest.json").is_file()
    {
        return Ok(installed);
    }
    ensure!(
        !installed.exists(),
        "The VIrage installation is incomplete. Remove {} and try again.",
        installed.display()
    );
    fs::create_dir_all(&tools)?;
    let staging = tempfile::tempdir_in(&tools)?;
    let mut archive = runtimes::fetch(
        &runtimes::client()?,
        URL,
        PACKAGE,
        tempfile::tempfile()?,
        &mut |_, _| {},
    )?;
    runtimes::verify(&runtimes::hash(&mut archive)?, SHA256, PACKAGE)?;
    archive.seek(SeekFrom::Start(0))?;
    zip::ZipArchive::new(archive)?.extract(staging.path())?;
    let unpacked = staging.path().join(PACKAGE);
    ensure!(
        unpacked.join("virage.exe").is_file()
            && unpacked.join("tools/virage.dll").is_file()
            && unpacked.join("manifest.json").is_file(),
        "The VIrage archive is incomplete"
    );
    fs::rename(unpacked, &installed)?;
    Ok(installed)
}

fn variant_config(
    base: &Config,
    variant: Option<&Variant>,
    uncapped: bool,
) -> Result<(Config, Values)> {
    let mut config = base.clone();
    let mut changes = Values::from([("frame_generation".to_owned(), "off".to_owned())]);
    if uncapped {
        changes.insert("frame_rate".into(), "unlimited".into());
    }
    if let Some(variant) = variant {
        if variant.resolution != "current" {
            config.launch.resolution = variant.resolution.clone();
        }
        match variant.profile.as_str() {
            "current" => (),
            "series-s" | "series-x" | "ps5-pro" => {
                let ps5 = variant.profile == "ps5-pro";
                config.launch.console = if ps5 {
                    "series-x".to_owned()
                } else {
                    variant.profile.clone()
                };
                changes.insert(
                    "picture_preset".into(),
                    if ps5 { "ps5-pro" } else { "default" }.into(),
                );
            }
            _ => anyhow::bail!("Unknown benchmark profile"),
        }
        for (key, value) in [
            ("upscaler", &variant.upscaler),
            ("upscaler_mode", &variant.upscaler_mode),
            ("texture_detail", &variant.texture_detail),
        ] {
            if value != "current" {
                changes.insert(key.to_owned(), value.clone());
            }
        }
    }
    config.validate()?;
    Ok((config, changes))
}

fn settings_for_run(
    command: &mut Command,
    env: &Command,
    config: &Config,
    values: &Values,
    overrides: &Values,
) -> Values {
    for (name, value) in env.get_envs() {
        if let Some(value) = value {
            command.env(name, value);
        } else {
            command.env_remove(name);
        }
    }
    let mut snapshot = Values::from([("profile".into(), config.launch.console.clone())]);
    for key in [
        "resolution",
        "picture_preset",
        "upscaler",
        "upscaler_mode",
        "texture_detail",
        "frame_generation",
        "frame_rate",
        "reflex",
        "frame_generator",
    ] {
        let env_name = settings::SETTINGS
            .iter()
            .find(|setting| setting.key == key)
            .and_then(|setting| setting.env);
        let prior = env_name
            .and_then(|name| {
                env.get_envs()
                    .find(|(var, _)| var.eq_ignore_ascii_case(name))
            })
            .and_then(|(_, value)| value)
            .and_then(|value| value.to_str());
        let mut effective = prior
            .or_else(|| values.get(key).map(String::as_str))
            .unwrap_or("default");
        if let Some(value) = overrides.get(key) {
            effective = value;
            if let Some(name) = env_name {
                command.env_remove(name);
                if value != "default" {
                    // The engine accepts the numeric cap in the environment and the label in settings.ini.
                    let env_value = if key == "frame_rate" && value == "unlimited" {
                        "1000"
                    } else {
                        value
                    };
                    command.env(name, env_value);
                }
            }
        }
        snapshot.insert(key.to_owned(), effective.to_owned());
    }
    // A benchmark holds frame generation off for the whole run: the MFG Unlocker has nothing to do in it, and on an RTX
    // 20/30 it can keep DLSS upscaling from starting (the game would find it in `mfg\` by itself, so off is said).
    if overrides.get("frame_generation").is_some_and(|value| value == "off") {
        command.env("LEONIDA_MFG_UNLOCKER", "0");
    }
    if snapshot
        .get("picture_preset")
        .is_some_and(|value| value == "ps5-pro")
        && config.launch.console == "series-x"
    {
        snapshot.insert("profile".into(), "ps5-pro".into());
    }
    let hdr = values.get("hdr").cloned().unwrap_or_else(|| "off".to_owned());
    for (key, name, fallback) in [
        ("hdr", "LEONIDA_HDR", &hdr),
        (
            "dlss_preset",
            "LEONIDA_DLSS_PRESET",
            &config.launch.dlss_preset,
        ),
    ] {
        let value = env
            .get_envs()
            .find(|(var, _)| var.eq_ignore_ascii_case(name))
            .and_then(|(_, value)| value)
            .and_then(|value| value.to_str())
            .unwrap_or(fallback);
        snapshot.insert(key.into(), value.into());
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncapped_benchmark_uses_the_numeric_environment_value() {
        let config = Config::default();
        let (config, overrides) = variant_config(&config, None, true).unwrap();
        let mut runner = Command::new("virage.exe");
        let snapshot = settings_for_run(
            &mut runner,
            &Command::new("leonida.exe"),
            &config,
            &Values::new(),
            &overrides,
        );
        assert_eq!(snapshot["frame_rate"], "unlimited");
        assert_eq!(
            runner
                .get_envs()
                .find(|(name, _)| *name == "LEONIDA_FRAME_RATE")
                .and_then(|(_, value)| value),
            Some(std::ffi::OsStr::new("1000"))
        );
    }

    #[test]
    fn a_benchmark_runs_without_the_mfg_unlocker() {
        let (config, overrides) = variant_config(&Config::default(), None, false).unwrap();
        let mut env = Command::new("leonida.exe");
        env.env("LEONIDA_MFG_UNLOCKER", r"C:\Example\mfg\MFGUnlocker.dll");
        let mut runner = Command::new("virage.exe");
        settings_for_run(&mut runner, &env, &config, &Values::new(), &overrides);
        let said = |name: &str| {
            runner.get_envs().find(|(key, _)| *key == name).and_then(|(_, value)| value).map(|v| v.to_owned())
        };
        assert_eq!(said("LEONIDA_FRAME_GENERATION").unwrap(), "off");
        assert_eq!(said("LEONIDA_MFG_UNLOCKER").unwrap(), "0");
    }

    #[test]
    fn the_native_engine_is_measured_once_it_has_prepared_itself() {
        assert!(ensure_native_ready(true, PrepareState::Prepared).is_ok());
        for (there, state) in [(false, PrepareState::Prepared), (true, PrepareState::NotPrepared), (true, PrepareState::Unknown)] {
            assert!(ensure_native_ready(there, state).is_err(), "{there} {state:?}");
        }
    }

    #[test]
    fn the_card_is_read_from_either_engines_log() {
        let temp = tempfile::tempdir().unwrap();
        let card = |text: &str| {
            let path = temp.path().join("victory.log");
            fs::write(&path, text).unwrap();
            selected_adapter(&path)
        };
        assert_eq!(card("gpu            A card (vendor 0x10de)\n").as_deref(), Some("A card (vendor 0x10de)"));
        assert_eq!(card("native engine  asked for (LEONIDA_NATIVE=1)\nnative: A card, programs for nvidia-32\n").as_deref(), Some("A card"));
        assert_eq!(card("native: the game begins\n"), None);
    }
}

/// The native engine is measured only once it has made what it needs on this PC: VIrage waits a minute and a half for the
/// game, and what is made takes longer.
fn ensure_native_ready(there: bool, state: PrepareState) -> Result<()> {
    ensure!(there, "The native engine's files are not beside leonida.exe. Choose the Classic engine in Settings, or update Mandy");
    ensure!(
        state == PrepareState::Prepared,
        "The native engine has not prepared itself on this PC yet. Start the game with it once, then run the benchmark"
    );
    Ok(())
}

fn selected_adapter(path: &Path) -> Option<String> {
    BufReader::new(File::open(path).ok()?)
        .lines()
        .map_while(std::result::Result::ok)
        .find_map(|line| {
            line.strip_prefix("gpu            ")
                .filter(|gpu| gpu.contains("(vendor "))
                .map(str::to_owned)
                // (The native engine's own line.)
                .or_else(|| Some(line.strip_prefix("native: ")?.split_once(", programs for ")?.0.to_owned()))
        })
}

#[cfg(windows)]
fn supervise(mut command: Command, control: &Control) -> Result<()> {
    use std::{
        mem::size_of_val,
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
    };
    use windows::Win32::{
        Foundation::HANDLE,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            Threading::{
                CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
            },
        },
    };
    // Keep the entire process tree together, including the port and VIrage's Windows collectors.
    let handle = unsafe { CreateJobObjectW(None, windows::core::PCWSTR::null()) }?;
    let job = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
    }
    // The packaged runner starts a second process. Assign the initial process before it can create children.
    command.creation_flags(CREATE_NO_WINDOW.0 | CREATE_SUSPENDED.0);
    let mut child = command.spawn().context("Starting VIrage")?;
    if let Err(error) = unsafe { AssignProcessToJobObject(handle, HANDLE(child.as_raw_handle())) } {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).context("Supervising the VIrage process tree");
    }
    let threads = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }?;
    let _threads = unsafe { OwnedHandle::from_raw_handle(threads.0) };
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    unsafe { Thread32First(threads, &mut entry) }?;
    while entry.th32OwnerProcessID != child.id() {
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        unsafe { Thread32Next(threads, &mut entry) }.context("Finding VIrage's initial thread")?;
    }
    let initial = unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }?;
    let _initial = unsafe { OwnedHandle::from_raw_handle(initial.0) };
    let resumed = unsafe { ResumeThread(initial) };
    ensure!(
        resumed != u32::MAX,
        "Resuming VIrage: {}",
        std::io::Error::last_os_error()
    );
    loop {
        if control.cancel.load(Ordering::Acquire) {
            drop(job);
            child.wait()?;
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(150));
    }
}

#[cfg(not(windows))]
fn supervise(_command: Command, _control: &Control) -> Result<()> {
    anyhow::bail!("VIrage requires Windows");
}

pub fn run(base: &Path, config: &Config, request: &Request, control: &Control) -> Result<()> {
    ensure!(
        TRACKS.contains(&request.track.as_str()),
        "Unknown VIrage track"
    );
    ensure!(
        matches!(request.repeats, 1 | 3 | 5) && request.variants.len() <= 3,
        "Invalid benchmark series"
    );
    ensure!(
        request.note.chars().count() <= 500,
        "The benchmark note is too long"
    );
    config.validate()?;
    diagnostics::play_gate(&config.paths.game_dir, &config.launch.advanced)?;
    let variants: Vec<_> = std::iter::once(None)
        .chain(request.variants.iter().map(Some))
        .map(|variant| variant_config(config, variant, request.uncapped))
        .collect::<Result<_>>()?;
    // Keep ordinary Win32 paths. Canonicalizing here adds the verbatim prefix,
    // which reaches the game's virtual drive when VIrage launches the title.
    let core = std::path::absolute(&config.paths.leonida_exe)?;
    let game = std::path::absolute(config.paths.game_dir.join(GAME_EXE))?;
    let root = process::runtime_dir(&core)?;
    let data = config::data_dir(&config.paths.data_dir)?;
    let title_settings = settings::read_optional(&settings::path(&data))?;
    let native = native_engine::chosen(config);
    if native {
        ensure_native_ready(native_engine::is_there(&core), native_engine::state(config))?;
    }
    let package = install(base)?;
    let track = if matches!(
        request.track.as_str(),
        "virage-reference" | "atlantic" | "atlantic-day-night"
    ) {
        package.join("tracks")
    } else {
        package.join("tracks/zones")
    }
    .join(format!("{}.toml", request.track));
    ensure!(
        track.is_file(),
        "VIrage track is missing: {}",
        track.display()
    );
    let history = base.join("benchmarks");
    fs::create_dir_all(&history)?;
    let scratch = tempfile::tempdir_in(base)?;
    let batch = scratch
        .path()
        .file_name()
        .context("Invalid benchmark series directory")?
        .to_string_lossy()
        .into_owned();
    for (variant, (config, overrides)) in variants.into_iter().enumerate() {
        if control.cancel.load(Ordering::Acquire) {
            break;
        }
        let isolated_data = scratch.path().join(variant.to_string());
        let ini = settings::path(&isolated_data);
        settings::atomic_write(&ini, title_settings.as_bytes())?;
        let values = settings::save(&isolated_data, &overrides)?;
        let env = process::question_env(&config, &root)?;
        let cache = root.join(process::run_cache_dir(&config));
        let mut warmed = false;
        for repeat in u8::from(!request.warmup)..=request.repeats {
            if control.cancel.load(Ordering::Acquire) {
                break;
            }
            let dir = tempfile::Builder::new()
                .prefix("run-")
                .tempdir_in(&history)?
                .keep();
            let mut runner = process::command(package.join("virage.exe"));
            let mut effective_overrides = overrides.clone();
            if config.launch.resolution != "default" && config.launch.resolution != "current" {
                effective_overrides.insert("resolution".into(), config.launch.resolution.clone());
            }
            let mut snapshot =
                settings_for_run(&mut runner, &env, &config, &values, &effective_overrides);
            runner
                .current_dir(&package)
                .stdin(Stdio::null())
                .stdout(File::create(dir.join("runner.log"))?)
                .stderr(File::create(dir.join("runner-errors.log"))?)
                .env("LEONIDA_LUA", "0")
                .env("LEONIDA_NO_MODS", "1")
                .envs(native.then_some((native_engine::SWITCH, "1")))
                .env_remove("LEONIDA_BENCHMARK_DLL")
                .env_remove("BENCHMARK_BOOT_FALLBACK")
                .env_remove("VIRAGE_SCOUT");
            runner
                .arg("--track")
                .arg(&track)
                .arg("--executable")
                .arg(&core)
                .arg("--game")
                .arg(&game)
                .arg("--title-settings")
                .arg(ini.parent().context("Missing settings directory")?)
                .arg("--runs")
                .arg(&dir)
                .arg("--cache")
                .arg(&cache)
                .args([
                    "--no-inject",
                    "--load-dlls-env",
                    "LEONIDA_BENCHMARK_DLL",
                    "--env-prefix",
                    "LEONIDA_",
                    "--startup-timeout",
                    "900",
                    "--arg=--console",
                ])
                .arg(format!("--arg={}", config.launch.console));
            if cfg!(debug_assertions) && std::env::var_os("MANDY_TEST_VIRAGE_LOAD").is_some() {
                runner.args(["--max-background-cpu", "100", "--max-background-gpu", "100"]);
            }
            for (flag, value) in [
                ("--stream-budget", config.launch.stream_budget),
                ("--card-budget", config.launch.card_budget),
            ] {
                if let Some(value) = value {
                    runner
                        .arg(format!("--arg={flag}"))
                        .arg(format!("--arg={value}"));
                }
            }
            snapshot.insert("engine".into(), if native { native_engine::NATIVE } else { "usual" }.into());
            let mut meta = Metadata {
                batch: batch.clone(),
                variant,
                repeat,
                warmup: repeat == 0,
                warmed,
                started: now(),
                duration: None,
                track: request.track.clone(),
                note: request.note.clone(),
                status: "running".into(),
                message: None,
                settings: snapshot,
                mandy: crate::updater::CURRENT_VERSION.to_owned(),
                virage: VERSION.to_owned(),
                adapter: None,
            };
            write_metadata(&dir, &meta)?;
            let result = supervise(runner, control);
            let saved = report(&dir);
            meta.duration = Some(now().saturating_sub(meta.started));
            if let Some((path, _)) = &saved {
                meta.adapter = selected_adapter(&path.join("victory.log"));
            }
            if control.cancel.load(Ordering::Acquire) {
                meta.status = "cancelled".into();
            } else if let Err(error) = &result {
                meta.status = "failed".into();
                meta.message = Some(format!("{error:#}"));
            } else if let Some((_, report)) = saved {
                meta.status = match report.status.as_str() {
                    "complete" | "contaminated" | "cancelled" => report.status,
                    _ => "failed".into(),
                };
                meta.message = report.reason;
            } else {
                meta.status = "failed".into();
                meta.message =
                    Some("VIrage produced no report. See the run's runner-errors.log.".into());
            }
            if meta.warmup {
                warmed = meta.status == "complete";
            }
            write_metadata(&dir, &meta)?;
            result?;
        }
    }
    Ok(())
}
