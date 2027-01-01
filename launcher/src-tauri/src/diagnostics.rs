//! Mandy's player diagnostics: "Copy my info" (the PC, the launcher and the options PLAY passes, as plain text for a
//! help request), "Save logs for a bug report" (`leonida.exe zip-logs` plus the launcher's own files), and the game
//! files against the package's manifest (`game/xbox-1.0.2.1.json`: names, sizes and SHA-256 only), a size check before
//! every PLAY and the full SHA-256 check on demand.
//!
//! Nothing here names a folder in what the player shares: the info text has no paths, and the launcher's log is put
//! in the zip with the user's profile folder replaced by `<user>`.

use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    config::{self, Config, GAME_EXE},
    process::{self, command},
    settings::{self, DEFAULT, Values},
};

// ---------------------------------------------------------------------------
// The manifest
// ---------------------------------------------------------------------------

/// The package's manifest, embedded at build time: names, sizes and SHA-256, no game content.
const MANIFEST: &str = include_str!("../game/xbox-1.0.2.1.json");

/// Starts without the size check (another packaging on purpose), from the advanced options or the launcher's
/// environment, as in Mandy.
pub const SKIP_FILE_CHECK: &str = "LEONIDA_SKIP_FILE_CHECK";

/// How many files a message names before "and N more".
const SHOWN: usize = 10;

/// The full check's result, in the launcher's logs folder (read back by Copy my info, put in the zip).
pub const FULL_CHECK_FILE: &str = "game-files-check.txt";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestFile {
    /// Relative to the game folder, with `/`.
    pub name: String,
    pub size: u64,
    /// Lower-case hex.
    pub sha256: String,
}

#[derive(Deserialize)]
struct Entry {
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct ManifestDoc {
    files: std::collections::BTreeMap<String, Entry>,
    expected_exe: Option<String>,
    expected_exe_size: Option<u64>,
    expected_exe_sha256: Option<String>,
}

/// The manifest's files (`files`, then the executable it names), names with `/`.
pub fn parse_manifest(text: &str) -> Result<Vec<ManifestFile>> {
    let doc: ManifestDoc = serde_json::from_str(text).context("Reading the game files manifest")?;
    let mut files: Vec<ManifestFile> = doc
        .files
        .into_iter()
        .map(|(name, entry)| ManifestFile { name: name.replace('\\', "/"), size: entry.size, sha256: entry.sha256.to_ascii_lowercase() })
        .collect();
    if let (Some(name), Some(size), Some(sha256)) = (doc.expected_exe, doc.expected_exe_size, doc.expected_exe_sha256)
        && !files.iter().any(|f| f.name == name)
    {
        files.push(ManifestFile { name, size, sha256: sha256.to_ascii_lowercase() });
    }
    for file in &files {
        if file.sha256.len() != 64 || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("The game files manifest has a bad SHA-256 for {}", file.name);
        }
        if file.name.split('/').any(|part| part.is_empty() || part == "..") {
            bail!("The game files manifest has a bad name: {}", file.name);
        }
    }
    Ok(files)
}

pub fn manifest() -> &'static [ManifestFile] {
    static FILES: OnceLock<Vec<ManifestFile>> = OnceLock::new();
    FILES.get_or_init(|| parse_manifest(MANIFEST).expect("the embedded manifest is valid"))
}

/// A file that is the game's own content; the others of the package are the console's.
pub fn is_archive(name: &str) -> bool {
    name.ends_with(".rpf") || name.ends_with(".ttpf")
}

/// How many of them the package has.
pub fn archives() -> usize {
    manifest().iter().filter(|file| is_archive(&file.name)).count()
}

/// The archives that are not in the folder.
pub fn missing_archives(problems: &[FileProblem]) -> impl Iterator<Item = &str> {
    problems.iter().filter(|file| file.kind == "missing" && is_archive(&file.name)).map(|file| file.name.as_str())
}

/// Whether a folder with these problems holds no game to start: `appdata0.rpf`, the first archive the game opens, is not
/// there, or most of the archives are not (the exe copied alone, a copy that has just begun).
pub fn not_the_game(problems: &[FileProblem]) -> bool {
    missing_archives(problems).any(|name| name == "appdata0.rpf") || missing_archives(problems).count() * 2 > archives()
}

fn path_of(game_dir: &Path, name: &str) -> PathBuf {
    name.split('/').fold(game_dir.to_owned(), |path, part| path.join(part))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProblem {
    pub name: String,
    /// "missing", "size" (another size), "changed" (another SHA-256), "unreadable".
    pub kind: &'static str,
    /// The size found, for "size".
    pub found: Option<u64>,
    pub expected: u64,
}

impl FileProblem {
    fn describe(&self) -> String {
        match (self.kind, self.found) {
            ("size", Some(found)) => format!("{found} bytes, expected {}", self.expected),
            (kind, _) => kind.to_owned(),
        }
    }
}

/// The manifest's files the folder lacks or holds with another size: one stat each, nothing opened.
pub fn size_problems(game_dir: &Path, files: &[ManifestFile]) -> Vec<FileProblem> {
    files
        .iter()
        .filter_map(|file| {
            let problem = |kind, found| Some(FileProblem { name: file.name.clone(), kind, found, expected: file.size });
            match fs::metadata(path_of(game_dir, &file.name)) {
                Ok(meta) if meta.is_file() && meta.len() == file.size => None,
                Ok(meta) if meta.is_file() => problem("size", Some(meta.len())),
                _ => problem("missing", None),
            }
        })
        .collect()
}

/// The game's file whose copy most likely did not finish, with its size and the one it should have: `levels.rpf (20.6 of
/// 76.2 GB)`. Other packagings of the same game have files of slightly other sizes, so only one that lacks a twentieth and
/// more is named, the one that lacks most, and only an archive: the small files beside them differ by more. Nothing where
/// the player has turned the size check off.
pub fn cut_short(game_dir: &Path, advanced: &str) -> Option<String> {
    most_cut_short(&size_summary(game_dir, advanced).1)
}

fn most_cut_short(problems: &[FileProblem]) -> Option<String> {
    let lacks = |p: &FileProblem| p.expected.saturating_sub(p.found.unwrap_or(p.expected));
    let worst = problems.iter().filter(|p| is_archive(&p.name) && lacks(p) > 0 && lacks(p) >= p.expected / 20).max_by_key(|p| lacks(p))?;
    let gb = |bytes: u64| bytes as f64 / 1e9;
    Some(match worst.expected {
        1_000_000_000.. => format!("{} ({:.1} / {:.1} GB)", worst.name, gb(worst.found?), gb(worst.expected)),
        _ => format!("{} ({:.1} / {:.1} MB)", worst.name, gb(worst.found?) * 1e3, gb(worst.expected) * 1e3),
    })
}

/// The files as lines (`  data/x.rpf (missing)`): the first `limit`, then `  and N more`.
pub fn problem_lines(problems: &[FileProblem], limit: Option<usize>) -> Vec<String> {
    let shown = limit.map_or(problems.len(), |n| n.min(problems.len()));
    let mut lines: Vec<String> = problems[..shown].iter().map(|p| format!("  {} ({})", p.name, p.describe())).collect();
    if problems.len() > shown {
        lines.push(format!("  and {} more", problems.len() - shown));
    }
    lines
}

/// Whether the size check is turned off (`LEONIDA_SKIP_FILE_CHECK` other than empty or 0).
pub fn file_check_skipped(advanced: &str, env: Option<&str>) -> bool {
    let set = |v: &str| !matches!(v.trim(), "" | "0");
    process::parse_advanced(advanced).0.iter().any(|(name, value)| name == SKIP_FILE_CHECK && set(value))
        || env.is_some_and(set)
}

/// The size check's summary line, for the launcher's log and Copy my info.
pub fn size_summary(game_dir: &Path, advanced: &str) -> (String, Vec<FileProblem>) {
    if file_check_skipped(advanced, std::env::var(SKIP_FILE_CHECK).ok().as_deref()) {
        return (format!("Game files: not checked ({SKIP_FILE_CHECK} is set)"), Vec::new());
    }
    if game_dir.as_os_str().is_empty() || !game_dir.join(GAME_EXE).is_file() {
        return ("Game files: not checked (no game folder)".to_owned(), Vec::new());
    }
    let files = manifest();
    let problems = size_problems(game_dir, files);
    if problems.is_empty() {
        (format!("Game files: all {} there with the expected sizes", files.len()), problems)
    } else {
        (format!("Game files: {} of {} missing or of another size", problems.len(), files.len()), problems)
    }
}

/// PLAY's note on the game files: the summary line, and when a file is missing or has another size, the files
/// named. The same game works under other packagings whose files differ, so a size that differs, or a few files that are
/// not there, are told, in the launcher's log and Copy my info, and the start goes on. A folder without the game in it is
/// refused ([`not_the_game`]): the shaders would be prepared for a minute, and the game then stop on its first archive.
pub fn play_gate(game_dir: &Path, advanced: &str) -> Result<String> {
    let (note, problems) = size_summary(game_dir, advanced);
    if problems.is_empty() {
        return Ok(note);
    }
    if not_the_game(&problems) {
        bail!(
            "{} of the game's {} data files are not in {}: choose the folder with the whole game in Settings → Game & Paths",
            missing_archives(&problems).count(),
            archives(),
            game_dir.display()
        );
    }
    let mut lines = vec![format!(
        "{note}; starting anyway. If the game stops while loading, copy the whole game again from your own Xbox:"
    )];
    lines.extend(problem_lines(&problems, Some(SHOWN)));
    Ok(lines.join("\n"))
}

// ---------------------------------------------------------------------------
// The full check (SHA-256 of every file)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckProgress {
    pub done_files: usize,
    pub total_files: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// The file being read.
    pub file: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullCheck {
    /// "ok", "bad", "cancelled", "noFolder".
    pub state: &'static str,
    pub total: usize,
    pub problems: Vec<FileProblem>,
    pub bytes: u64,
    pub seconds: f64,
    /// When it ended, seconds since 1970.
    pub checked_at: u64,
}

pub(crate) fn sha256_file(path: &Path, cancel: &AtomicBool, mut read: impl FnMut(u64)) -> std::io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 4 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        read(n as u64);
    }
    Ok(Some(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

/// Every file of `files` against its size and SHA-256, one after another (the disk is the limit). `progress` is
/// called often (every chunk read); the caller throttles what it shows. Stops early when `cancel` is set.
pub fn full_check(game_dir: &Path, files: &[ManifestFile], cancel: &AtomicBool, mut progress: impl FnMut(&CheckProgress)) -> FullCheck {
    let started = Instant::now();
    let mut result = FullCheck { state: "ok", total: files.len(), problems: Vec::new(), bytes: 0, seconds: 0.0, checked_at: 0 };
    if game_dir.as_os_str().is_empty() || !game_dir.is_dir() {
        result.state = "noFolder";
        return result;
    }
    let mut state = CheckProgress { total_files: files.len(), total_bytes: files.iter().map(|f| f.size).sum(), ..Default::default() };
    for file in files {
        if cancel.load(Ordering::Relaxed) {
            result.state = "cancelled";
            break;
        }
        state.file = file.name.clone();
        let path = path_of(game_dir, &file.name);
        let problem = |kind, found| FileProblem { name: file.name.clone(), kind, found, expected: file.size };
        match fs::metadata(&path) {
            Ok(meta) if meta.is_file() && meta.len() == file.size => {
                let base = state.done_bytes;
                let hashed = sha256_file(&path, cancel, |n| {
                    state.done_bytes += n;
                    progress(&state);
                });
                state.done_bytes = base + file.size;
                match hashed {
                    Ok(Some(hash)) if hash == file.sha256 => {}
                    Ok(Some(_)) => result.problems.push(problem("changed", None)),
                    Ok(None) => {
                        result.state = "cancelled";
                        break;
                    }
                    Err(_) => result.problems.push(problem("unreadable", None)),
                }
            }
            Ok(meta) if meta.is_file() => {
                state.done_bytes += file.size;
                result.problems.push(problem("size", Some(meta.len())));
            }
            _ => {
                state.done_bytes += file.size;
                result.problems.push(problem("missing", None));
            }
        }
        state.done_files += 1;
        progress(&state);
    }
    result.bytes = state.done_bytes;
    if result.state == "ok" && !result.problems.is_empty() {
        result.state = "bad";
    }
    result.seconds = started.elapsed().as_secs_f64();
    result.checked_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    result
}

fn full_check_summary(result: &FullCheck) -> String {
    match result.state {
        "ok" => format!("all {} files match", result.total),
        "bad" => format!("{} of {} files differ", result.problems.len(), result.total),
        "cancelled" => "cancelled".to_owned(),
        _ => "no game folder".to_owned(),
    }
}

/// The result file: when, the summary, every file that differs. Names relative to the game folder, no folder path.
pub fn full_check_text(result: &FullCheck) -> String {
    let mut lines = vec![
        "Full game file check (SHA-256 of every file against xbox-1.0.2.1.json)".to_owned(),
        format!("Checked: {}", utc_stamp(result.checked_at)),
        format!("Result: {}", full_check_summary(result)),
        format!("Read: {:.1} GiB in {:.0} s", result.bytes as f64 / (1u64 << 30) as f64, result.seconds),
    ];
    if !result.problems.is_empty() {
        lines.push("Files that differ:".into());
        lines.extend(problem_lines(&result.problems, None));
    }
    lines.join("\n") + "\n"
}

/// Copy my info's lines on the last full check (the result file): its time and result, then the first files that
/// differ. Empty without one.
pub fn full_check_info_lines(text: &str, limit: usize) -> Vec<String> {
    let mut checked = "";
    let mut result = "";
    let mut files = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Checked: ") {
            checked = rest;
        } else if let Some(rest) = line.strip_prefix("Result: ") {
            result = rest;
        } else if line.starts_with("  ") && !result.is_empty() && !line.trim_start().starts_with("and ") {
            files.push(line.trim().to_owned());
        }
    }
    if result.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!("Full game file check ({checked}): {result}")];
    lines.extend(files.iter().take(limit).map(|f| format!("  {f}")));
    if files.len() > limit {
        lines.push(format!("  and {} more", files.len() - limit));
    }
    lines
}

/// `YYYY-MM-DD HH:MM UTC` from Unix seconds (no time zone database here).
pub fn utc_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", rem / 3600, rem % 3600 / 60)
}

// ---------------------------------------------------------------------------
// Copy my info
// ---------------------------------------------------------------------------

/// What Copy my info reads on the PC.
#[derive(Debug, Default)]
pub struct PcFacts {
    pub os: String,
    pub gpu: String,
    pub vram_gb: f64,
    pub driver: Option<String>,
    pub ram_gb: f64,
    pub memory: Vec<crate::memory::MemoryModule>,
}

#[cfg(windows)]
pub fn pc_facts() -> PcFacts {
    let facts = crate::pcsetup::facts();
    let hardware = crate::hardware::detect();
    let display = crate::pcsetup::reg_value(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "DisplayVersion");
    let ubr = crate::pcsetup::reg_value(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "UBR")
        .and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok());
    let mut os = hardware.os().to_owned();
    if let Some(ubr) = ubr {
        os.push_str(&format!(".{ubr}"));
    }
    if let Some(display) = display.filter(|d| !d.is_empty()) {
        os.push_str(&format!(" ({display})"));
    }
    PcFacts {
        os,
        gpu: facts.gpu.clone(),
        vram_gb: facts.vram_gb,
        driver: hardware.driver().map(str::to_owned),
        ram_gb: facts.ram_gb,
        memory: crate::memory::detect().to_vec(),
    }
}

#[cfg(target_os = "linux")]
pub fn pc_facts() -> PcFacts {
    let facts = crate::pcsetup::facts();
    let hardware = crate::hardware::detect();
    PcFacts {
        os: hardware.os().to_owned(),
        gpu: facts.gpu,
        vram_gb: facts.vram_gb,
        driver: hardware.driver().map(str::to_owned),
        ram_gb: facts.ram_gb,
        memory: crate::memory::detect().to_vec(),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn pc_facts() -> PcFacts {
    PcFacts { os: std::env::consts::OS.to_owned(), ..Default::default() }
}

fn console_label(console: &str) -> &str {
    match console {
        "series-s" => "Series S",
        "series-x" => "Series X",
        other => other,
    }
}

fn setting<'a>(values: &'a Values, key: &str) -> &'a str {
    values.get(key).map_or(DEFAULT, String::as_str)
}

/// The memory modules after the RAM's size: how many, their kind and speed, and their channels.
fn memory_text(modules: &[crate::memory::MemoryModule]) -> String {
    let Some(first) = modules.first() else { return String::new() };
    let same = |of: fn(&crate::memory::MemoryModule) -> u32| modules.iter().all(|module| of(module) == of(first));
    let count = modules.len();
    let mut text = format!(", {count} module{}", if count == 1 { "" } else { "s" });
    if same(|module| module.memory_type.into()) {
        text.push_str(&format!(", {}", crate::memory::memory_type_name(first.memory_type)));
    }
    if first.speed_mts > 0 && same(|module| module.speed_mts) {
        text.push_str(&format!(" at {} MT/s", first.speed_mts));
    }
    text + ", " + &crate::memory::layout_label(&crate::memory::layout(modules))
}

/// The RAM's line for the PC this runs on.
#[cfg(test)]
#[test]
#[ignore = "reads this PC"]
fn the_memory_of_this_pc() {
    println!("RAM: .. GB{}", memory_text(crate::memory::detect()));
}

/// What Copy my info puts on the clipboard (English, for whoever helps): the launcher, the PC, the options PLAY
/// passes, the game folder's state. No folder names: they can carry the user's name.
pub fn info_text(version: &str, pc: &PcFacts, config: &Config, values: &Values, files: &[String], diagnostic: bool) -> String {
    let launch = &config.launch;
    let mut lines = vec!["Mandy launcher info".to_owned(), format!("Launcher: {version}"), format!("System: {}", pc.os)];
    let gpu = if pc.gpu.is_empty() { "unknown".to_owned() } else { pc.gpu.clone() };
    let mut card = format!("GPU: {gpu}");
    if pc.vram_gb > 0.0 {
        card.push_str(&format!(", {:.0} GB VRAM", pc.vram_gb));
    }
    if let Some(driver) = &pc.driver {
        card.push_str(&format!(", driver {driver}"));
    }
    lines.push(card);
    if pc.ram_gb > 0.0 {
        lines.push(format!("RAM: {:.0} GB{}", pc.ram_gb, memory_text(&pc.memory)));
    }
    // PS5 Pro: the Series X with the game's picture preset on (the window's `graphicsPreset`).
    let ps5_pro = launch.console == "series-x" && setting(values, "picture_preset") == "ps5-pro";
    lines.push(format!("Profile: {}", if ps5_pro { "PS5 Pro (Series X)" } else { console_label(&launch.console) }));
    let upscaler = setting(values, "upscaler");
    let mode = setting(values, "upscaler_mode");
    lines.push(if mode == DEFAULT { format!("Upscaler: {upscaler}") } else { format!("Upscaler: {upscaler} ({mode})") });
    lines.push(format!("Frame generation: {}", setting(values, "frame_generation")));
    let resolution = if launch.resolution != DEFAULT { launch.resolution.as_str() } else { setting(values, "resolution") };
    lines.push(format!("Resolution: {resolution}"));
    lines.push(format!("Texture detail: {}", setting(values, "texture_detail")));
    if launch.dlss_preset != DEFAULT {
        lines.push(format!("DLSS preset: {}", launch.dlss_preset));
    }
    if launch.use_mfg_unlocker {
        lines.push("MFG Unlocker: on".to_owned());
    }
    if setting(values, settings::NEURAL_RENDERING) == "on" {
        lines.push("DLSS 5 (Neural Rendering): on".to_owned());
    }
    let (advanced, _) = process::parse_advanced(&launch.advanced);
    if !advanced.is_empty() {
        let pairs: Vec<String> = advanced.iter().map(|(k, v)| format!("{k}={}", redact_user_paths(v))).collect();
        lines.push(format!("Advanced options: {}", pairs.join("; ")));
    }
    if diagnostic {
        lines.push("Diagnostic mode: on for the next PLAY".to_owned());
    }
    let game = &config.paths.game_dir;
    let found = !game.as_os_str().is_empty() && game.join(GAME_EXE).is_file();
    lines.push(format!("Game folder found: {}", if found { "yes" } else { "no" }));
    if let Some(kind) = found.then(|| crate::drive::kind(game)).flatten() {
        use crate::drive::Kind;
        let kind = match kind {
            Kind::Ssd => "SSD",
            Kind::HardDisk => "hard disk",
            Kind::Usb => "USB",
        };
        lines.push(format!("Game drive: {kind}"));
    }
    lines.push(format!("leonida.exe found: {}", if config.paths.leonida_exe.is_file() { "yes" } else { "no" }));
    lines.extend(files.iter().cloned());
    lines.join("\n") + "\n"
}

/// The game files' lines of Copy my info: the size check now, then the last full check's.
pub fn file_info_lines(config: &Config, logs: &Path) -> Vec<String> {
    let (note, problems) = size_summary(&config.paths.game_dir, &config.launch.advanced);
    let mut lines = vec![note + if problems.is_empty() { "" } else { ":" }];
    lines.extend(problem_lines(&problems, Some(SHOWN)));
    if let Ok(text) = fs::read_to_string(logs.join(FULL_CHECK_FILE)) {
        lines.extend(full_check_info_lines(&text, SHOWN));
    }
    lines
}

/// Copy my info, from the launcher's config and the settings it reads.
pub fn collect_info(config: &Config, base: &Path, diagnostic: bool) -> String {
    let values = config::data_dir(&config.paths.data_dir).and_then(|dir| settings::load(&dir)).unwrap_or_default();
    let files = file_info_lines(config, &base.join("logs"));
    info_text(crate::updater::CURRENT_VERSION, &pc_facts(), config, &values, &files, diagnostic)
}

// ---------------------------------------------------------------------------
// The user's name out of paths
// ---------------------------------------------------------------------------

/// `text` with the folder after every `\Users\` (or `/Users/`, `/home/`) of an absolute path replaced by `<user>`,
/// as `leonida zip-logs` does: `C:\Users\Name\AppData` → `C:\Users\<user>\AppData`. Relative folders that happen to
/// be called users (`data/users/x`) stay.
pub fn redact_user_paths(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        let sep = bytes[i];
        if sep == b'\\' || sep == b'/' {
            let root = if lower[i + 1..].starts_with("users") {
                Some(5)
            } else if lower[i + 1..].starts_with("home") {
                Some(4)
            } else {
                None
            };
            // An absolute path: a drive (`C:`), a leading bar (`\Users\`, `\\server\share\Users\`), the start of the
            // text, or a space, quote, `=` or bracket before it. A path written as code has each bar twice
            // (`C:\\Users\\Name`).
            let bar = |at: usize| matches!(bytes.get(at), Some(b'\\' | b'/'));
            let before = if i > 0 && bar(i - 1) { i - 1 } else { i };
            let start = text[..before]
                .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | '(' | '[' | ';'))
                .map_or(0, |at| at + 1);
            let absolute = before == 0
                || bytes[before - 1] == b':'
                || bar(before - 1)
                || bar(start)
                || matches!(bytes[before - 1], b' ' | b'"' | b'\'' | b'=' | b'(' | b'[' | b'\t' | b'\n');
            if let Some(len) = root.filter(|_| absolute) {
                let after = i + 1 + len;
                if bar(after) {
                    let start = if bar(after + 1) { after + 2 } else { after + 1 };
                    let end = text[start..]
                        .find(['\\', '/', '"', '\'', '\r', '\n', '\t', ';'])
                        .map_or(text.len(), |n| start + n);
                    let name = &text[start..end];
                    if !name.is_empty() && name != "<user>" && !matches!(name, "Public" | "Default" | "All Users") {
                        out.push_str(&text[copied..start]);
                        out.push_str("<user>");
                        copied = end;
                        i = end;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

// ---------------------------------------------------------------------------
// Save logs for a bug report
// ---------------------------------------------------------------------------

/// The path `leonida zip-logs` prints last: `Logs zipped (12 KB): <path>`.
pub fn parse_zip_path(stdout: &str) -> Option<PathBuf> {
    stdout.lines().rev().find_map(|line| {
        let rest = line.trim().strip_prefix("Logs zipped (")?;
        let (_, path) = rest.split_once("): ")?;
        let path = path.trim();
        (!path.is_empty()).then(|| PathBuf::from(path))
    })
}

/// The last `max` bytes of a file, as text (a long launcher.log keeps its end, where the last run is).
pub(crate) fn read_tail(path: &Path, max: u64) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > max {
        file.seek(SeekFrom::Start(len - max)).ok()?;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    // Start at a whole line when it was cut.
    Some(if len > max { text.split_once('\n').map_or(text.clone(), |(_, rest)| rest.to_owned()) } else { text })
}

/// The launcher's own files for the report: its log (the game's output of the last runs), the full check's result,
/// its record of the runs, and Copy my info as `info.txt`. Paths redacted.
pub fn launcher_entries(base: &Path, info: &str) -> Vec<(String, Vec<u8>)> {
    let logs = base.join("logs");
    let mut entries = vec![("launcher/info.txt".to_owned(), info.as_bytes().to_vec())];
    if let Some(text) = read_tail(&logs.join("launcher.log"), 8 << 20) {
        entries.push(("launcher/launcher.log".into(), redact_user_paths(&text).into_bytes()));
    }
    for (name, path) in [(FULL_CHECK_FILE, logs.join(FULL_CHECK_FILE)), (crate::stats::FILE, crate::stats::path(base))] {
        if let Ok(text) = fs::read_to_string(&path) {
            entries.push((format!("launcher/{name}"), redact_user_paths(&text).into_bytes()));
        }
    }
    entries
}

fn add_entries<W: Write + std::io::Seek>(zip: &mut zip::ZipWriter<W>, entries: &[(String, Vec<u8>)]) -> Result<()> {
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zip.start_file(name.as_str(), options)?;
        zip.write_all(data)?;
    }
    Ok(())
}

/// Adds `entries` to the zip at `path` (made by `leonida zip-logs`).
pub fn append_to_zip(path: &Path, entries: &[(String, Vec<u8>)]) -> Result<()> {
    let file = fs::OpenOptions::new().read(true).write(true).open(path).with_context(|| format!("Opening {}", path.display()))?;
    let mut zip = zip::ZipWriter::new_append(file).context("Reading the logs zip")?;
    add_entries(&mut zip, entries)?;
    zip.finish()?;
    Ok(())
}

/// A zip of `entries` alone in `dir`, when leonida.exe could not make one.
pub fn write_zip(dir: &Path, entries: &[(String, Vec<u8>)]) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let path = dir.join(format!("leonida-logs-{stamp}-launcher.zip"));
    let mut zip = zip::ZipWriter::new(File::create(&path)?);
    add_entries(&mut zip, entries)?;
    zip.finish()?;
    Ok(path)
}

/// `leonida.exe zip-logs` (the game's logs, settings and crash notes, redacted), with the data and cache folders
/// PLAY passes; the zip's path, or why there is none.
fn run_zip_logs(config: &Config, base: &Path) -> Result<PathBuf> {
    #[cfg(not(target_os = "linux"))]
    let _ = base;
    let root = process::runtime_dir(&config.paths.leonida_exe)?;
    let mut child = command(&config.paths.leonida_exe);
    child.current_dir(&root);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().to_ascii_uppercase().starts_with("LEONIDA_") {
            child.env_remove(key);
        }
    }
    child.env("NO_COLOR", "1");
    zip_logs_folders(&mut child, config);
    #[cfg(target_os = "linux")]
    let mut child = {
        let envs: Vec<(String, std::ffi::OsString)> = child
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_string_lossy().into_owned(), v?.to_os_string())))
            .collect();
        crate::linux::wrap_windows_command(
            config,
            base,
            &config.paths.leonida_exe,
            &root,
            &["--lang".into(), "en".into(), "zip-logs".into()],
            &envs,
            false,
        )?
    };
    #[cfg(not(target_os = "linux"))]
    child.arg("zip-logs");
    let out = child.stdin(std::process::Stdio::null()).output().context("Starting leonida.exe zip-logs")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed = parse_zip_path(&stdout);
    #[cfg(target_os = "linux")]
    let parsed = parsed.map(|p| {
        let prefix = crate::linux::effective_wine_prefix(config, base);
        let resolved = crate::linux::from_wine_path_in_prefix(&prefix, &p.to_string_lossy());
        if resolved.is_relative() { root.join(resolved) } else { resolved }
    });
    match parsed {
        Some(path) if out.status.success() && path.is_file() => Ok(path),
        Some(path) if out.status.success() => {
            bail!("leonida.exe zip-logs wrote to {} which could not be read", path.display())
        }
        _ => bail!("leonida.exe zip-logs made no zip ({})", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("no message")),
    }
}

/// The data and cache folders PLAY passes, for `leonida.exe zip-logs` (`child`): the cache folder is the one a run
/// uses ([`process::run_cache_dir`]).
fn zip_logs_folders(child: &mut std::process::Command, config: &Config) {
    if let Ok(data) = config::data_dir(&config.paths.data_dir) {
        child.env("LEONIDA_DATA_DIR", data);
    }
    let cache = &process::run_cache_dir(config);
    if !cache.as_os_str().is_empty() {
        child.env("LEONIDA_CACHE_DIR", cache);
    }
}

#[cfg(target_os = "linux")]
fn linux_logs_dir(config: &Config, base: &Path) -> PathBuf {
    config
        .paths
        .leonida_exe
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| base.join("logs"), |p| p.join("logs"))
}

#[cfg(target_os = "linux")]
fn move_zip_to_logs_dir(src: &Path, logs_dir: &Path) -> PathBuf {
    if src.parent() == Some(logs_dir) {
        return src.to_path_buf();
    }
    let Some(file_name) = src.file_name() else {
        return src.to_path_buf();
    };
    if fs::create_dir_all(logs_dir).is_err() {
        return src.to_path_buf();
    }
    let dest = logs_dir.join(file_name);
    if fs::rename(src, &dest).is_err() && fs::copy(src, &dest).is_ok() {
        let _ = fs::remove_file(src);
    }
    if dest.is_file() { dest } else { src.to_path_buf() }
}

/// Save logs for a bug report: the game's zip with the launcher's files added, or a zip of the launcher's files
/// alone in its logs folder when leonida.exe could not make one. Returns the zip and, when leonida.exe failed, why.
pub fn save_logs(config: &Config, base: &Path, diagnostic: bool) -> Result<(PathBuf, Option<String>)> {
    let info = collect_info(config, base, diagnostic);
    let entries = launcher_entries(base, &info);
    match run_zip_logs(config, base) {
        Ok(path) => {
            append_to_zip(&path, &entries)?;
            #[cfg(target_os = "linux")]
            let path = move_zip_to_logs_dir(&path, &linux_logs_dir(config, base));
            Ok((path, None))
        }
        Err(error) => {
            #[cfg(target_os = "linux")]
            let logs_dir = linux_logs_dir(config, base);
            #[cfg(not(target_os = "linux"))]
            let logs_dir = base.join("logs");
            Ok((write_zip(&logs_dir, &entries)?, Some(format!("{error:#}"))))
        }
    }
}

/// Explorer (or XDG file manager on Linux) on `path`: the file selected, or the folder opened.
pub fn reveal(path: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        return crate::linux::reveal_path(path);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        let mut child = command(explorer);
        if path.is_file() {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                child.raw_arg(format!("/select,\"{}\"", path.display()));
            }
            #[cfg(not(windows))]
            child.arg(path);
        } else {
            child.arg(path);
        }
        child.spawn().context("Opening Explorer")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As in a player's report: a quarter of the largest archive was there, and the game ended while it loaded.
    #[test]
    fn a_file_whose_copy_did_not_finish_is_named_and_another_packaging_is_not() {
        let of = |name: &str, found, expected| FileProblem { name: name.into(), kind: "size", found, expected };
        let levels = of("levels.rpf", Some(20_574_757_998), 76_155_065_056);
        assert_eq!(most_cut_short(&[of("a.rpf", Some(0), 5_000_000), levels.clone()]).as_deref(), Some("levels.rpf (20.6 / 76.2 GB)"));
        assert_eq!(most_cut_short(&[of("a.rpf", Some(0), 5_000_000)]).as_deref(), Some("a.rpf (0.0 / 5.0 MB)"));
        assert_eq!(most_cut_short(&[of("a.rpf", Some(98), 100), of("b.rpf", Some(300), 100), of("c.rpf", None, 100)]), None);
        assert_eq!(most_cut_short(&[of("logo.png", Some(0), 50_000)]), None, "no archive");
        assert_eq!(most_cut_short(&[]), None);
    }

    #[test]
    fn no_file_is_named_where_the_size_check_is_off() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join(GAME_EXE), b"x").unwrap();
        let archive = manifest().iter().find(|file| is_archive(&file.name)).unwrap();
        let path = path_of(temp.path(), &archive.name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
        assert!(cut_short(temp.path(), "").is_some());
        assert_eq!(cut_short(temp.path(), &format!("{SKIP_FILE_CHECK}=1")), None);
    }

    /// The log zip reads the cache folder the run uses: a LEONIDA_CACHE_DIR typed in Advanced wins.
    #[test]
    fn the_log_zip_reads_the_cache_folder_the_run_uses() {
        let mut config = Config::default();
        config.paths.cache_dir = PathBuf::from(r"C:\configured");
        config.launch.advanced = r"LEONIDA_CACHE_DIR=D:\typed".to_owned();
        let mut child = std::process::Command::new("leonida.exe");
        zip_logs_folders(&mut child, &config);
        let cache = child
            .get_envs()
            .find(|(key, _)| key.to_str() == Some("LEONIDA_CACHE_DIR"))
            .and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()));
        assert_eq!(cache.as_deref(), Some(r"D:\typed"));
    }

    fn file(name: &str, data: &[u8]) -> ManifestFile {
        ManifestFile { name: name.into(), size: data.len() as u64, sha256: Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect() }
    }

    #[test]
    fn the_embedded_manifest_lists_the_package() {
        let files = manifest();
        assert_eq!(files.len(), 109);
        assert!(files.iter().any(|f| f.name == GAME_EXE));
        assert!(files.iter().any(|f| f.name == "appdata0.rpf"));
        assert!(files.iter().any(|f| f.name == "data/ttdb/graphics/ttdb_graphics.ttpf"));
    }

    #[test]
    fn a_manifest_with_a_bad_entry_is_refused() {
        let sha = "a".repeat(64);
        let good = format!(r#"{{"files":{{"a\\b.bin":{{"size":3,"sha256":"{sha}"}}}},"expected_exe":"x.exe","expected_exe_size":1,"expected_exe_sha256":"{sha}"}}"#);
        let files = parse_manifest(&good).unwrap();
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a/b.bin", "x.exe"]);
        assert!(parse_manifest(r#"{"files":{"a":{"size":3,"sha256":"zz"}}}"#).is_err());
        assert!(parse_manifest(&format!(r#"{{"files":{{"../a":{{"size":3,"sha256":"{sha}"}}}}}}"#)).is_err());
    }

    #[test]
    fn sizes_are_checked_without_reading() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(dir.path().join("data").join("a.bin"), b"abc").unwrap();
        fs::write(dir.path().join("b.bin"), b"ab").unwrap();
        let files = [file("data/a.bin", b"abc"), file("b.bin", b"abc"), file("c.bin", b"x")];
        let problems = size_problems(dir.path(), &files);
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[0], FileProblem { name: "b.bin".into(), kind: "size", found: Some(2), expected: 3 });
        assert_eq!(problems[1].kind, "missing");
        assert_eq!(problem_lines(&problems, Some(1)), ["  b.bin (2 bytes, expected 3)", "  and 1 more"]);
    }

    #[test]
    fn the_full_check_reads_every_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.bin"), b"abc").unwrap();
        fs::write(dir.path().join("b.bin"), b"abd").unwrap();
        let files = [file("a.bin", b"abc"), file("b.bin", b"abc"), file("c.bin", b"x")];
        let cancel = AtomicBool::new(false);
        let mut last = CheckProgress::default();
        let result = full_check(dir.path(), &files, &cancel, |p| last = p.clone());
        assert_eq!(result.state, "bad");
        let kinds: Vec<_> = result.problems.iter().map(|p| (p.name.as_str(), p.kind)).collect();
        assert_eq!(kinds, [("b.bin", "changed"), ("c.bin", "missing")]);
        assert_eq!((last.done_files, last.done_bytes, last.total_bytes), (3, 7, 7));
        let ok = full_check(dir.path(), &files[..1], &cancel, |_| {});
        assert_eq!(ok.state, "ok");
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(full_check(dir.path(), &files, &cancel, |_| {}).state, "cancelled");
        assert_eq!(full_check(Path::new(""), &files, &AtomicBool::new(false), |_| {}).state, "noFolder");
    }

    #[test]
    fn the_full_check_file_is_read_back_for_copy_my_info() {
        let result = FullCheck {
            state: "bad",
            total: 109,
            problems: (0..12).map(|i| FileProblem { name: format!("f{i}.rpf"), kind: "changed", found: None, expected: 1 }).collect(),
            bytes: 3 << 30,
            seconds: 61.0,
            checked_at: 1_765_324_800,
        };
        let text = full_check_text(&result);
        assert!(text.contains("Checked: 2025-12-10 00:00 UTC"), "{text}");
        assert!(text.contains("Result: 12 of 109 files differ"));
        let lines = full_check_info_lines(&text, 10);
        assert_eq!(lines[0], "Full game file check (2025-12-10 00:00 UTC): 12 of 109 files differ");
        assert_eq!(lines[1], "  f0.rpf (changed)");
        assert_eq!(lines.last().unwrap(), "  and 2 more");
        assert!(full_check_info_lines("nothing", 10).is_empty());
    }

    #[test]
    fn utc_stamps_are_civil_dates() {
        assert_eq!(utc_stamp(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_stamp(951_782_400 + 3_661), "2000-02-29 01:01 UTC");
        assert_eq!(utc_stamp(1_798_675_200), "2026-12-31 00:00 UTC");
    }

    #[test]
    fn the_skip_switch_comes_from_the_advanced_options_or_the_environment() {
        assert!(file_check_skipped("LEONIDA_SKIP_FILE_CHECK=1", None));
        assert!(!file_check_skipped("LEONIDA_SKIP_FILE_CHECK=0", None));
        assert!(!file_check_skipped("LEONIDA_OTHER=1", Some("")));
        assert!(file_check_skipped("", Some("yes")));
    }

    #[test]
    fn play_starts_with_the_files_named() {
        // Every file is there, each of another size: another packaging of the same game.
        let dir = tempfile::tempdir().unwrap();
        for file in manifest() {
            let path = path_of(dir.path(), &file.name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"xyz").unwrap();
        }
        let note = play_gate(dir.path(), "").unwrap();
        assert!(note.contains("109 of 109 missing or of another size; starting anyway"), "{note}");
        assert!(note.contains("  and 99 more"), "{note}");
        assert!(play_gate(dir.path(), "LEONIDA_SKIP_FILE_CHECK=1").unwrap().contains("not checked"));
        assert!(play_gate(Path::new(""), "").unwrap().contains("no game folder"));
    }

    #[test]
    fn user_names_are_taken_out_of_paths() {
        assert_eq!(redact_user_paths(r"C:\Users\Jane Doe\AppData\x.log"), r"C:\Users\<user>\AppData\x.log");
        assert_eq!(redact_user_paths(r"[launcher] Play • c:/users/jd/leonida.exe"), r"[launcher] Play • c:/users/<user>/leonida.exe");
        assert_eq!(redact_user_paths("LEONIDA_X=C:\\Users\\a;LEONIDA_Y=/home/b/c"), "LEONIDA_X=C:\\Users\\<user>;LEONIDA_Y=/home/<user>/c");
        assert_eq!(redact_user_paths(r"data\users\x and C:\Users\Public\y"), r"data\users\x and C:\Users\Public\y");
        assert_eq!(redact_user_paths(r#"path="C:\\Users\\Jane\\x""#), r#"path="C:\\Users\\<user>\\x""#);
        assert_eq!(redact_user_paths(r"C:\Users\"), r"C:\Users\");
        assert_eq!(redact_user_paths(r"\Device\HarddiskVolume3\Users\Alice\secret.ini"), r"\Device\HarddiskVolume3\Users\<user>\secret.ini");
        assert_eq!(redact_user_paths("no path here"), "no path here");
    }

    #[test]
    fn copy_my_info_says_what_support_asks_for() {
        let mut config = Config::default();
        config.launch.advanced = r"LEONIDA_X=C:\Users\Jane\x".into();
        let pc = PcFacts { os: "Windows 11 · 10.0.26100.1 (24H2)".into(), gpu: "NVIDIA GeForce RTX 4070".into(), vram_gb: 11.7, driver: Some("591.44".into()), ram_gb: 31.8, memory: Vec::new() };
        let values: Values = [("upscaler", "dlss"), ("upscaler_mode", "quality"), ("frame_generation", "2x")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let text = info_text("1.9.0", &pc, &config, &values, &["Game files: not checked (no game folder)".into()], true);
        for line in [
            "Launcher: 1.9.0",
            "System: Windows 11 · 10.0.26100.1 (24H2)",
            "GPU: NVIDIA GeForce RTX 4070, 12 GB VRAM, driver 591.44",
            "RAM: 32 GB",
            "Profile: Series S",
            "Upscaler: dlss (quality)",
            "Frame generation: 2x",
            "Resolution: default",
            r"Advanced options: LEONIDA_X=C:\Users\<user>\x",
            "Diagnostic mode: on for the next PLAY",
            "Game folder found: no",
            "Game files: not checked (no game folder)",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} not in:\n{text}");
        }
        assert!(!text.contains("Jane"));
    }

    #[test]
    fn the_zip_path_is_read_from_zip_logs() {
        let out = "in the zip: logs/play.log\nLogs zipped (12 KB): C:\\Mandy\\logs\\leonida-logs-1.zip\nReview the ZIP before sharing.\n";
        assert_eq!(parse_zip_path(out), Some(PathBuf::from(r"C:\Mandy\logs\leonida-logs-1.zip")));
        assert_eq!(parse_zip_path("No log files found yet."), None);
    }

    #[test]
    fn launcher_files_go_into_the_zip() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("launcher.log"), "[launcher] Play • C:\\Users\\Jane\\m\\leonida.exe\n").unwrap();
        let entries = launcher_entries(dir.path(), "info\n");
        let names: Vec<_> = entries.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["launcher/info.txt", "launcher/launcher.log"]);
        assert!(String::from_utf8_lossy(&entries[1].1).contains(r"C:\Users\<user>\m"));

        let zip_path = write_zip(&logs, &entries[..1]).unwrap();
        append_to_zip(&zip_path, &entries[1..]).unwrap();
        let mut archive = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let mut text = String::new();
        archive.by_name("launcher/launcher.log").unwrap().read_to_string(&mut text).unwrap();
        assert!(text.contains("<user>"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_zip_logs_are_moved_into_install_logs_folder() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let install = dir.path().join("Mandy");
        let base = dir.path().join("config");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&install).unwrap();

        let src = home.join("leonida-logs-123.zip");
        fs::write(&src, b"zip-bytes").unwrap();

        let mut config = Config::default();
        config.paths.leonida_exe = install.join("leonida.exe");
        let logs_dir = linux_logs_dir(&config, &base);
        assert_eq!(logs_dir, install.join("logs"));

        let moved = move_zip_to_logs_dir(&src, &logs_dir);
        assert_eq!(moved, install.join("logs/leonida-logs-123.zip"));
        assert!(!src.exists());
        assert_eq!(fs::read(&moved).unwrap(), b"zip-bytes");
    }
}
