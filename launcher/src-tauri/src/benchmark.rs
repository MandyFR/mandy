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
    config::{self, Config, GAME_EXE},
    diagnostics, native_engine, process, runtimes,
    settings::{self, Values},
    stats::PrepareState,
};

const VERSION: &str = "1.1.2";
const PACKAGE: &str = "virage-v1.1.2-win-x64";
const URL: &str =
    "https://github.com/VIrage-bench/VIrage/releases/download/v1.1.2/virage-v1.1.2-win-x64.zip";
const SHA256: &str = "387703bc62c8e44c2cbf9a6fe3af3fd9f782b0f5963d8e18be1a2893b0bc84b7";
/// The same release without its own runner: the library alone, which has the presets of PortWatch and flies its track in one game ([`portwatch`]).
const HEADLESS: &str = "virage-v1.1.2-headless-win-x64";
const HEADLESS_URL: &str =
    "https://github.com/VIrage-bench/VIrage/releases/download/v1.1.2/virage-v1.1.2-headless-win-x64.zip";
const HEADLESS_SHA256: &str = "ad61aef92d75afbdf7e4d49d50f48e9afc232d759b5cf028362a84e3d6b9a0d3";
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
    /// Only the downtown pass of PortWatch's track ([`SHORT`]).
    #[serde(default)]
    short: bool,
    /// The board of PortWatch the track is for, `series-x` or `series-s`: its preset, and nothing else of the request.
    #[serde(default)]
    portwatch: Option<String>,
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
    /// The 95th and 99th percentile frame times of the whole run, which VIrage gives for each pass alone since 1.0.
    #[serde(default)]
    percentiles: Option<[f64; 2]>,
}

/// VIrage's figures: of a pass under the names of 1.0 or of 0.7, and of a run, which has no percentiles since 1.0.
#[derive(Deserialize, Serialize)]
struct Summary {
    #[serde(alias = "avg_fps")]
    fps_mean: f64,
    #[serde(alias = "p95_ms")]
    frametime_p95_ms: Option<f64>,
    #[serde(alias = "p99_ms")]
    frametime_p99_ms: Option<f64>,
    /// How long was measured.
    duration_s: Option<f64>,
}

#[derive(Deserialize, Serialize)]
struct Pass {
    name: String,
    #[serde(default, deserialize_with = "figures")]
    summary: Option<Summary>,
    /// The pass's own document, from the run's folder. Its frame times lie beside it.
    #[serde(default, skip_serializing)]
    document: Option<PathBuf>,
}

/// A run that stopped has figures with holes: it is shown without them, with its reason.
fn figures<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Summary>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).ok())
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
    #[serde(default, deserialize_with = "figures")]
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

/// The times of every frame of the run's passes, in milliseconds and in their order: the engine's own frames, none of them generated.
/// None unless each pass has its frames.
fn frames(run: &Path, passes: &[Pass]) -> Option<Vec<f64>> {
    let mut frames = Vec::new();
    for pass in passes {
        let text = fs::read_to_string(run.join(pass.document.as_ref()?).with_extension("csv")).ok()?;
        let mut rows = text.lines().filter(|line| !line.starts_with('#'));
        let column = rows.next()?.split(',').position(|name| name == "dt_ms")?;
        for row in rows {
            frames.push(row.split(',').nth(column)?.parse::<f64>().ok().filter(|ms| ms.is_finite())?);
        }
    }
    (!frames.is_empty()).then_some(frames)
}

/// The 95th and 99th percentiles of a run's frames, by VIrage's own rule (the nearest rank).
fn percentiles(run: &Path, passes: &[Pass]) -> Option<[f64; 2]> {
    let mut frames = frames(run, passes)?;
    frames.sort_by(f64::total_cmp);
    let last = (frames.len() - 1) as f64;
    Some([0.95, 0.99].map(|share| frames[(last * share).round() as usize]))
}

/// A finished run's frames as a table that PortWatch's test report reads: the program, and a FrameTime for each frame.
/// Gives the track too, for the file's name.
pub fn frame_log(base: &Path, id: &str) -> Result<(String, String)> {
    // (One of the history's own folders, and no path to elsewhere.)
    let dir = directories(&base.join("benchmarks"))
        .into_iter()
        .find(|path| path.file_name().is_some_and(|name| name == id))
        .context("This benchmark is no longer in the history")?;
    let meta: Metadata = read_json(&dir.join("mandy.json")).context("This benchmark's record cannot be read")?;
    // (Every frame of a run with other programs at work beside it was measured all the same.)
    ensure!(matches!(meta.status.as_str(), "complete" | "contaminated") && !meta.warmup, "Only a finished benchmark has a log to share");
    let (path, report) = report(&dir).context("This benchmark has no report")?;
    let frames = frames(&path, &report.passes).context("This benchmark kept no frame times: run it again with this version")?;
    // (The program the frames are of: the native engine's game is one of its own.)
    let native = meta.settings.get("engine").is_some_and(|engine| engine == native_engine::NATIVE);
    let program = if native { native_engine::GAME } else { "leonida.exe" };
    let mut log = String::from("Application,FrameTime\n");
    for ms in frames {
        log.push_str(&format!("{program},{ms:.4}\n"));
    }
    Ok((meta.track, log))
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
            let (track_hash, mut summary, passes) = saved.map_or((None, None, Vec::new()), |report| {
                (Some(report.track.sha256), report.summary, report.passes)
            });
            if let (Some(summary), Some([p95, p99])) = (&mut summary, meta.percentiles) {
                summary.frametime_p95_ms.get_or_insert(p95);
                summary.frametime_p99_ms.get_or_insert(p99);
            }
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
    install_package(base, PACKAGE, URL, SHA256, &["virage.exe", "tools/virage.dll", "manifest.json"])
}

fn install_package(base: &Path, package: &str, url: &str, sha256: &str, files: &[&str]) -> Result<PathBuf> {
    let whole = |dir: &Path| files.iter().all(|file| dir.join(file).is_file());
    let tools = base.join("benchmark-tools");
    let installed = tools.join(package);
    if whole(&installed) {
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
        url,
        package,
        tempfile::tempfile()?,
        &mut |_, _| {},
    )?;
    runtimes::verify(&runtimes::hash(&mut archive)?, sha256, package)?;
    archive.seek(SeekFrom::Start(0))?;
    zip::ZipArchive::new(archive)?.extract(staging.path())?;
    let unpacked = staging.path().join(package);
    ensure!(whole(&unpacked), "The VIrage archive is incomplete");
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
    fn the_reports_of_both_versions_are_read() {
        let old: Report = serde_json::from_str(
            r#"{"status":"complete","track":{"sha256":"a"},
                "summary":{"fps_mean":60.0,"frametime_p95_ms":20.0,"frametime_p99_ms":25.0},
                "passes":[{"name":"one","summary":{"fps_mean":60.0,"frametime_p95_ms":20.0,"frametime_p99_ms":25.0}}]}"#,
        )
        .unwrap();
        assert_eq!(old.summary.unwrap().frametime_p95_ms, Some(20.0));
        assert_eq!(old.passes[0].summary.as_ref().unwrap().fps_mean, 60.0);
        let new: Report = serde_json::from_str(
            r#"{"schema":3,"status":"complete","track":{"name":"t","sha256":"b"},
                "summary":{"frames":120,"duration_s":2.0,"fps_mean":60.0,"fps_mean_of_passes":61.0},
                "passes":[{"index":1,"name":"one","document":"virage/run_01.json","status":"complete",
                           "summary":{"frames":120,"avg_fps":61.0,"p95_ms":18.0,"p99_ms":22.0}},
                          {"index":2,"name":"two","status":"not_run"}]}"#,
        )
        .unwrap();
        let summary = new.summary.unwrap();
        assert_eq!((summary.fps_mean, summary.frametime_p95_ms, summary.duration_s), (60.0, None, Some(2.0)));
        let pass = new.passes[0].summary.as_ref().unwrap();
        assert_eq!((pass.fps_mean, pass.frametime_p95_ms, pass.frametime_p99_ms), (61.0, Some(18.0), Some(22.0)));
        assert!(new.passes[1].summary.is_none());
        // Stopped before any frame: the reason is still read.
        let stopped: Report = serde_json::from_str(
            r#"{"status":"failed","reason":"the PC is busy","track":{"sha256":"b"},"summary":{"frames":0,"duration_s":0},"passes":[]}"#,
        )
        .unwrap();
        assert!(stopped.summary.is_none());
        assert_eq!(stopped.reason.as_deref(), Some("the PC is busy"));
    }

    #[test]
    fn a_finished_run_gives_a_frame_log_and_nothing_else_does() {
        let temp = tempfile::tempdir().unwrap();
        let run = |id: &str, status: &str, warmup: bool| {
            let dir = temp.path().join("benchmarks").join(id);
            fs::create_dir_all(dir.join("r/virage")).unwrap();
            let meta = serde_json::json!({
                "batch": "b", "variant": 0, "repeat": 1, "warmup": warmup, "warmed": false, "started": 1, "duration": 60,
                "track": "jason-house", "note": "", "status": status, "message": null, "settings": {}, "mandy": "2.2.5",
                "virage": VERSION, "adapter": null,
            });
            fs::write(dir.join("mandy.json"), meta.to_string()).unwrap();
            let report = r#"{"status":"complete","track":{"sha256":"a"},"summary":{"fps_mean":60.0},
                "passes":[{"name":"one","document":"virage/run_01.json","summary":{"avg_fps":60.0}}]}"#;
            fs::write(dir.join("r/run.json"), report).unwrap();
            fs::write(dir.join("r/virage/run_01.csv"), "# seal: x\nframe_idx,elapsed_ms,dt_ms\n0,16.667,16.667\n1,50,33.3333\n").unwrap();
        };
        run("run-1", "complete", false);
        run("run-2", "failed", false);
        run("run-3", "complete", true);
        run("run-5", "contaminated", false);
        assert!(frame_log(temp.path(), "run-5").is_ok());
        let (track, log) = frame_log(temp.path(), "run-1").unwrap();
        assert_eq!(track, "jason-house");
        assert_eq!(log, "Application,FrameTime\nleonida.exe,16.6670\nleonida.exe,33.3333\n");
        for id in ["run-2", "run-3", "run-4", "", "..", "../benchmarks/run-1"] {
            assert!(frame_log(temp.path(), id).is_err(), "{id}");
        }
        // The native engine's game is a program of its own, and the log says so.
        let meta = temp.path().join("benchmarks/run-1/mandy.json");
        let native = fs::read_to_string(&meta).unwrap().replace(r#""settings":{}"#, r#""settings":{"engine":"native"}"#);
        fs::write(&meta, native).unwrap();
        assert!(frame_log(temp.path(), "run-1").unwrap().1.contains("\nleonida-native-game.exe,33.3333\n"));
    }

    #[test]
    fn a_board_of_portwatch_has_its_own_settings() {
        let config = Config::default();
        let of = |values: &[(&str, &str)], board: &Board| {
            let values = values.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            board_config(&config, &values, board).unwrap()
        };
        let (x, set) = of(&[("upscaler", "dlss")], &BOARDS[0]);
        assert_eq!((x.launch.console.as_str(), x.launch.resolution.as_str()), ("series-x", "3840x2160"));
        assert_eq!((set["upscaler"].as_str(), set["upscaler_mode"].as_str()), ("dlss", "quality"));
        assert_eq!((set["rt_directional_shadows"].as_str(), set["rt_local_shadows"].as_str()), ("low", "low"));
        assert_eq!((set["motion_blur"].as_str(), set["frame_generation"].as_str()), ("off", "off"));
        let (s, set) = of(&[("upscaler", "off")], &BOARDS[1]);
        assert_eq!((s.launch.console.as_str(), s.launch.resolution.as_str()), ("series-s", "1920x1080"));
        assert_eq!((set["upscaler"].as_str(), set["rt_local_shadows"].as_str()), ("fsr", "low"));
        // The game's settings take every one of them.
        let temp = tempfile::tempdir().unwrap();
        let kept = settings::save(temp.path(), &set).unwrap();
        assert_eq!((kept["rt_local_shadows"].as_str(), kept["motion_blur"].as_str()), ("low", "off"));
    }

    #[test]
    fn a_track_is_good_without_its_last_pass_and_not_without_another() {
        let of = |bad: &[(usize, &str)], passes: usize| {
            let temp = tempfile::tempdir().unwrap();
            for n in 1..=passes {
                let dir = temp.path().join(format!("pass_{n:02}_zone"));
                fs::create_dir_all(&dir).unwrap();
                let why = bad.iter().find(|(pass, _)| *pass == n).map(|(_, why)| *why);
                let flight = serde_json::json!({ "valid": why != Some(""), "settings": { "compliance": {
                    "rated": why.is_none(), "reasons": why.filter(|why| !why.is_empty()).into_iter().collect::<Vec<_>>() } } });
                fs::write(dir.join("run_01.json"), flight.to_string()).unwrap();
            }
            track_outcome(temp.path(), if passes == 1 { &SHORT } else { &FULL })
        };
        assert_eq!(of(&[], 7), (true, "7 of 7 passes are good for PortWatch.".into()));
        assert_eq!(of(&[(7, "")], 7), (true, "6 of 7 passes are good for PortWatch. pass 7: not valid".into()));
        let low = "RT local shadows Ultra, expected Low";
        assert_eq!(of(&[(2, low)], 7), (false, format!("6 of 7 passes are good for PortWatch. pass 2: {low}")));
        assert!(!of(&[], 6).0 && !of(&[], 0).0);
        // The short one has no pass that may fail.
        assert_eq!(of(&[], 1), (true, "The pass is good for PortWatch.".into()));
        assert_eq!(of(&[(1, low)], 1), (false, format!("The pass is not good for PortWatch. pass 1: {low}")));
        assert_eq!(of(&[(1, "")], 1), (false, "The pass is not good for PortWatch. pass 1: not valid".into()));
    }

    /// VIrage 1.1.2 puts the one pass of the short track into the series' own folder.
    #[test]
    fn a_log_with_a_lost_card_is_told_from_another() {
        let temp = tempfile::tempdir().unwrap();
        let log = temp.path().join("victory.log");
        assert!(!card_stopped(&log), "no log");
        fs::write(&log, "host GPU device removed: a present (0x887A0005)").unwrap();
        assert!(card_stopped(&log));
        fs::write(&log, "the game ended (0xC0000005)").unwrap();
        assert!(!card_stopped(&log));
    }

    #[test]
    fn the_short_tracks_pass_is_found_where_it_lies() {
        let temp = tempfile::tempdir().unwrap();
        assert!(!track_outcome(temp.path(), &SHORT).0 && figures_of(temp.path()).is_none(), "nothing was flown");
        let good = serde_json::json!({ "valid": true, "settings": { "compliance": { "rated": true, "reasons": [] } } });
        fs::write(temp.path().join("run_01.json"), good.to_string()).unwrap();
        fs::create_dir(temp.path().join("metrics")).unwrap();
        assert_eq!(track_outcome(temp.path(), &SHORT), (true, "The pass is good for PortWatch.".into()));
        assert!(!track_outcome(temp.path(), &FULL).0);
    }

    #[test]
    fn the_figures_are_those_of_all_passes_together() {
        let temp = tempfile::tempdir().unwrap();
        for (pass, ms, frames) in [("pass_01_a", 20.0, 150), ("pass_02_b", 40.0, 48), ("pass_03_c", 100.0, 2)] {
            let dir = temp.path().join(pass);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("run_01.json"), "{}").unwrap();
            fs::write(dir.join("run_01.csv"), "# seal: x\nframe_idx,elapsed_ms,dt_ms\n".to_owned() + &format!("0,0,{ms}\n").repeat(frames)).unwrap();
        }
        let [mean, median, low] = figures_of(temp.path()).unwrap();
        assert!((mean - 1000.0 * 200.0 / 5120.0).abs() < 1e-9 && median == 50.0 && low == 10.0, "{mean} {median} {low}");
    }

    #[test]
    fn a_whole_runs_percentiles_come_from_the_frames_of_all_its_passes() {
        let temp = tempfile::tempdir().unwrap();
        let mut passes = Vec::new();
        for (name, first) in [("one", 1), ("two", 51)] {
            let folder = temp.path().join("virage").join(name);
            fs::create_dir_all(&folder).unwrap();
            let mut csv = String::from("# seal: x\nframe_idx,elapsed_ms,dt_ms,inst_fps\n");
            for ms in first..first + 50 {
                csv.push_str(&format!("0,0.000,{ms}.0000,1\n"));
            }
            fs::write(folder.join("run_01.csv"), csv).unwrap();
            passes.push(Pass { name: name.into(), summary: None, document: Some(format!("virage/{name}/run_01.json").into()) });
        }
        assert_eq!(percentiles(temp.path(), &passes), Some([95.0, 99.0]));
        assert_eq!(frames(temp.path(), &passes).unwrap()[49..51], [50.0, 51.0], "in the passes' order");
        fs::remove_file(temp.path().join("virage/two/run_01.csv")).unwrap();
        assert_eq!(percentiles(temp.path(), &passes), None);
        assert_eq!(percentiles(temp.path(), &[]), None);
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
    ensure!(there, "The native engine's files are not beside leonida.exe. Choose the Stable engine in Settings, or update Mandy");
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

/// The code the process ended with; none where the player stopped it.
#[cfg(windows)]
fn supervise(mut command: Command, control: &Control) -> Result<Option<i32>> {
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
            return Ok(None);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status.code());
        }
        thread::sleep(Duration::from_millis(150));
    }
}

/// (mandy.sh, Wine and the game are ended together, as by the launcher's own button.)
#[cfg(target_os = "macos")]
fn supervise(mut command: Command, control: &Control) -> Result<Option<i32>> {
    let mut child = command.spawn().context("Starting VIrage")?;
    crate::mac::hand_over();
    loop {
        if control.cancel.load(Ordering::Acquire) {
            crate::mac::end_game(&mut child);
            child.wait()?;
            return Ok(None);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status.code());
        }
        thread::sleep(Duration::from_millis(150));
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn supervise(_command: Command, _control: &Control) -> Result<Option<i32>> {
    anyhow::bail!("VIrage requires Windows");
}

/// A board of PortWatch: VIrage reads these from the game, and refuses its seal where one is another.
struct Board {
    console: &'static str,
    resolution: &'static str,
}

const BOARDS: [Board; 2] = [Board { console: "series-x", resolution: "3840x2160" }, Board { console: "series-s", resolution: "1920x1080" }];

/// A track the presets of PortWatch fly.
struct Course {
    /// What stands before the board in the preset's name.
    preset: &'static str,
    file: &'static str,
    passes: usize,
    /// How many of them, from the first, have to be good. (The full track's last pass, at 220 km/h, may fail: PortWatch counts the others.)
    needed: usize,
}

const FULL: Course = Course { preset: "portwatch-", file: "virage-reference", passes: 7, needed: 6 };
/// The full one's downtown pass alone, some four minutes: on a board of its own.
const SHORT: Course = Course { preset: "portwatch-short-", file: "portwatch-short", passes: 1, needed: 1 };

/// What a run for `board` changes in the player's own settings, the rest of which stays: two thirds of the output's lines are drawn, by the upscaler
/// that is chosen or FSR, which every card has. (XeSS has other steps.)
fn board_config(base: &Config, values: &Values, board: &Board) -> Result<(Config, Values)> {
    let mut config = base.clone();
    config.launch.console = board.console.to_owned();
    config.launch.resolution = board.resolution.to_owned();
    config.validate()?;
    let upscaler = values.get("upscaler").map_or("default", String::as_str);
    let changes = [
        ("picture_preset", "default"),
        ("frame_generation", "off"),
        ("frame_rate", "unlimited"),
        ("motion_blur", "off"),
        ("upscaler", if upscaler == "dlss" { "dlss" } else { "fsr" }),
        ("upscaler_mode", "quality"),
        // (As on both consoles.)
        ("rt_directional_shadows", "low"),
        ("rt_local_shadows", "low"),
    ];
    Ok((config, changes.map(|(key, value)| (key.to_owned(), value.to_owned())).into()))
}

/// What VIrage wrote of one flight, as far as the launcher says it.
#[derive(Deserialize)]
struct Flight {
    valid: bool,
    settings: FlightSettings,
}

#[derive(Deserialize)]
struct FlightSettings {
    compliance: Compliance,
}

#[derive(Deserialize)]
struct Compliance {
    rated: bool,
    #[serde(default)]
    reasons: Vec<String>,
}

/// Where the passes of a series lie, in their order: each in a folder of its own, but one alone (the short track's) in the series' own.
fn pass_folders(series: &Path) -> Vec<PathBuf> {
    let mut passes = directories(series);
    passes.retain(|dir| dir.file_name().is_some_and(|name| name.to_string_lossy().starts_with("pass_")));
    passes.sort();
    if passes.is_empty() && series.join("run_01.json").is_file() {
        passes.push(series.to_owned());
    }
    passes
}

/// Whether the game's log says that the graphics card was lost: DXGI's numbers for it, as either engine writes them.
fn card_stopped(log: &Path) -> bool {
    let Ok(said) = fs::read(log) else { return false };
    let said = String::from_utf8_lossy(&said).to_ascii_lowercase();
    ["0x887a0005", "0x887a0006", "0x887a0007", "0x887a0020"].iter().any(|number| said.contains(number))
}

/// How `track` ended, for the history: whether PortWatch can take it, and why not.
fn track_outcome(series: &Path, track: &Course) -> (bool, String) {
    let passes = pass_folders(series);
    let (mut good, mut wrong) = (Vec::new(), Vec::new());
    for (n, dir) in passes.iter().enumerate() {
        let flight: Option<Flight> = read_json(&dir.join("run_01.json"));
        match flight {
            Some(flight) if flight.valid && flight.settings.compliance.rated => good.push(n + 1),
            Some(flight) if !flight.settings.compliance.reasons.is_empty() => {
                wrong.push(format!("pass {}: {}", n + 1, flight.settings.compliance.reasons.join(", ")));
            }
            _ => wrong.push(format!("pass {}: not valid", n + 1)),
        }
    }
    let enough = passes.len() == track.passes && (1..=track.needed).all(|pass| good.contains(&pass));
    let mut says = match (track.passes, good.len()) {
        (1, 1) => "The pass is good for PortWatch.".to_owned(),
        (1, _) => "The pass is not good for PortWatch.".to_owned(),
        (all, good) => format!("{good} of {all} passes are good for PortWatch."),
    };
    if !wrong.is_empty() {
        says += &format!(" {}", wrong.join("; "));
    }
    (enough, says)
}

/// `track` with a preset of PortWatch, in one game: each pass once to warm up and once measured, some 25 minutes for the full one. The folder
/// of its files is shown at the end; the player sends it.
fn portwatch(base: &Path, config: &Config, board: &Board, track: &Course, control: &Control) -> Result<()> {
    diagnostics::play_gate(&config.paths.game_dir, &config.launch.advanced)?;
    let core = std::path::absolute(&config.paths.leonida_exe)?;
    let game = std::path::absolute(config.paths.game_dir.join(GAME_EXE))?;
    let root = process::runtime_dir(&core)?;
    let own = config::data_dir(&config.paths.data_dir)?;
    let native = native_engine::chosen(config);
    if native {
        ensure_native_ready(native_engine::is_there(&core), native_engine::state(config))?;
    }
    let title_settings = settings::read_bytes(&settings::path(&own))?;
    let (config, overrides) = board_config(config, &settings::load(&own)?, board)?;
    let package = install_package(base, HEADLESS, HEADLESS_URL, HEADLESS_SHA256, &["mods/VIrage.asi", "mods/VIrage.ini", "VIrage-App.exe"])?;
    let history = base.join("benchmarks");
    fs::create_dir_all(&history)?;
    let dir = std::path::absolute(tempfile::Builder::new().prefix("portwatch-").tempdir_in(&history)?.keep())?;
    let data = dir.join("data");
    settings::atomic_write(&settings::path(&data), &title_settings)?;
    let values = settings::save(&data, &overrides)?;
    // (The library looks for its tracks beside itself.)
    copy_folder(&package.join("mods"), &dir)?;
    let library = dir.join("virage.dll");
    fs::rename(dir.join("VIrage.asi"), &library)?;
    let series = dir.join("portwatch");
    let engine = if native { native_engine::NATIVE } else { "usual" };
    let env = process::question_env(&config, &root)?;
    let mut effective = overrides.clone();
    effective.insert("resolution".into(), config.launch.resolution.clone());
    let mut command = Command::new(&core);
    let mut snapshot = settings_for_run(&mut command, &env, &config, &values, &effective);
    snapshot.insert("engine".into(), engine.into());
    let manifest = dir.join("port.json");
    let said = serde_json::json!({ "schema_version": 1, "port": "mandy", "version": crate::updater::CURRENT_VERSION, "settings": snapshot });
    settings::atomic_write(&manifest, &serde_json::to_vec_pretty(&said)?)?;
    let mut meta = Metadata {
        batch: dir.file_name().context("Invalid benchmark folder")?.to_string_lossy().into_owned(),
        variant: 0,
        repeat: 1,
        warmup: false,
        warmed: true,
        started: now(),
        duration: None,
        track: track.file.into(),
        note: String::new(),
        status: "running".into(),
        message: None,
        settings: snapshot,
        mandy: crate::updater::CURRENT_VERSION.to_owned(),
        virage: VERSION.to_owned(),
        adapter: None,
        percentiles: None,
    };
    write_metadata(&dir, &meta)?;
    command
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(File::create(dir.join("victory.log"))?)
        .stderr(File::create(dir.join("game-errors.log"))?)
        .env("LEONIDA_LUA", "0")
        .env("LEONIDA_NO_MODS", "1")
        .env("LEONIDA_DATA_DIR", &data)
        .env("LEONIDA_CACHE_DIR", root.join(process::run_cache_dir(&config)))
        .env("LEONIDA_BENCHMARK_DLL", &library)
        .env("BENCHMARK_RUN_DIR", &dir)
        .env("BENCHMARK_GAME_EXE", &game)
        .env("BENCHMARK_PORT_MANIFEST", &manifest)
        .env("VIRAGE_AUTO", "1")
        .env("VIRAGE_EXIT", "1")
        .env("VIRAGE_OVERLAY", "off")
        .env("VIRAGE_PRESET", format!("{}{}", track.preset, board.console))
        .env("VIRAGE_ROUTE", format!("tracks/{}.toml", track.file))
        .env("VIRAGE_RUNS", "1")
        .env("VIRAGE_WARMUP_RUNS", "1")
        .env("VIRAGE_SERIES_DIR", &series)
        .envs(native.then_some((native_engine::SWITCH, "1")))
        .arg("run")
        .arg(&game)
        .args(["--execute", "--console", &config.launch.console]);
    for (flag, value) in [("--stream-budget", config.launch.stream_budget), ("--card-budget", config.launch.card_budget)] {
        if let Some(value) = value {
            command.arg(flag).arg(value.to_string());
        }
    }
    #[cfg(target_os = "macos")]
    let command = under_wine(&command, &config, base, &root, &dir)?;
    let ended = supervise(command, control);
    meta.duration = Some(now().saturating_sub(meta.started));
    meta.adapter = selected_adapter(&dir.join("victory.log"));
    if control.cancel.load(Ordering::Acquire) {
        meta.status = "cancelled".into();
        return write_metadata(&dir, &meta);
    }
    let (mut good, mut says) = track_outcome(&series, track);
    match &ended {
        Ok(code) if !series.is_dir() => says = format!("VIrage flew nothing: the game ended with code {}. See victory.log.", code.unwrap_or(-1)),
        Ok(_) => {
            let checked = verify(&package.join("VIrage-App.exe"), &series, &config)?.output()?;
            fs::write(dir.join("verify.txt"), [&checked.stdout[..], &checked.stderr[..]].concat())?;
            // (It answers 1 for a last pass that failed as well: what each pass says of itself has been read.)
            if checked.status.code().is_none_or(|code| code > 1) {
                (good, says) = (false, "VIrage could not check its own files. See verify.txt.".into());
            }
        }
        Err(error) => says = format!("{error:#}"),
    }
    if !good && card_stopped(&dir.join("victory.log")) {
        says = format!("The graphics card stopped during the run, so the game closed. A lighter board or lower settings may get through. {says}");
    }
    if let Some([mean, median, low]) = figures_of(&series) {
        says += if says.ends_with('.') { "" } else { "." };
        says += &format!(" {mean:.1} fps on average, {median:.1} the median, {low:.1} in the slowest hundredth.");
    }
    meta.status = if good { "complete" } else { "failed" }.into();
    meta.message = Some(says);
    write_metadata(&dir, &meta)?;
    ended?;
    if good {
        diagnostics::reveal(&series)?;
    }
    Ok(())
}

/// The game's command as mandy.sh runs it, which leaves what it is told of files out: that is said here again.
#[cfg(target_os = "macos")]
fn under_wine(command: &Command, config: &Config, base: &Path, root: &Path, dir: &Path) -> Result<Command> {
    let mut wrapped = process::wrap_prepared(command, config, base, root, &[], false)?;
    wrapped.stdin(Stdio::null()).stdout(File::create(dir.join("victory.log"))?).stderr(File::create(dir.join("game-errors.log"))?);
    Ok(wrapped)
}

/// VIrage's own check of the files in `series`.
fn verify(app: &Path, series: &Path, config: &Config) -> Result<Command> {
    #[cfg(target_os = "macos")]
    return crate::mac::in_wine(config, app, &["verify".into(), crate::wine::to_wine_path(series).into()]);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = config;
        let mut checks = process::command(app);
        checks.arg("verify").arg(series);
        Ok(checks)
    }
}

/// The frames a second of all passes together: on average, the median, and those of the slowest hundredth of the frames. None while no pass has its frames.
fn figures_of(series: &Path) -> Option<[f64; 3]> {
    let passes: Vec<Pass> = pass_folders(series)
        .into_iter()
        .filter(|dir| dir.join("run_01.csv").is_file())
        .map(|dir| Pass { name: String::new(), summary: None, document: Some(dir.join("run_01.json")) })
        .collect();
    let mut frames = frames(series, &passes)?;
    frames.sort_by(f64::total_cmp);
    let slowest = &frames[frames.len() - (frames.len() / 100).max(1)..];
    let mean = |some: &[f64]| 1000.0 * some.len() as f64 / some.iter().sum::<f64>();
    Some([mean(&frames), 1000.0 / frames[frames.len() / 2], mean(slowest)])
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

pub fn run(base: &Path, config: &Config, request: &Request, control: &Control) -> Result<()> {
    if let Some(board) = &request.portwatch {
        let board = BOARDS.iter().find(|one| one.console == board).context("Unknown PortWatch board")?;
        return portwatch(base, config, board, if request.short { &SHORT } else { &FULL }, control);
    }
    // (VIrage's own runner watches over the game with what Windows has for that.)
    ensure!(cfg!(windows), "Only PortWatch's track can be flown here");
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
    let title_settings = settings::read_bytes(&settings::path(&data))?;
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
        settings::atomic_write(&ini, &title_settings)?;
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
                percentiles: None,
            };
            write_metadata(&dir, &meta)?;
            let result = supervise(runner, control);
            let saved = report(&dir);
            meta.duration = Some(now().saturating_sub(meta.started));
            if let Some((path, report)) = &saved {
                meta.adapter = selected_adapter(&path.join("victory.log"));
                meta.percentiles = percentiles(path, &report.passes);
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
