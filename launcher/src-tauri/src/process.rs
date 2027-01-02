use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::{
    closing,
    config::{self, Config, GAME_EXE},
    device_removed, displays,
    live_count, native_engine, playtime,
    report::{Crash, Ending},
    settings::{self, DEFAULT, SETTINGS, Values},
    stats, video_memory,
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Play,
    Shaders,
    Profile,
}

impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Shaders => "Prepare Shaders",
            Self::Profile => "NVIDIA Shader Profile",
        }
    }
}

/// Every kind of run, as the log says where one starts (`<label> • <exe>`).
pub(crate) const RUNS: [Kind; 3] = [Kind::Play, Kind::Shaders, Kind::Profile];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    kind: Kind,
    active: bool,
    message: String,
    done: Option<u64>,
    total: Option<u64>,
    /// How much of the step's time is over, in thousandths, where that is told ([`precompile_share`]).
    share: Option<u64>,
    failed: bool,
    /// PLAY in diagnostic mode (device-removed data on; the logs folder opens at the end).
    diagnostic: bool,
    /// Why a failed run (not the NVIDIA profile step) ended, for the interface to word; `None` otherwise.
    reason: Option<CrashReason>,
    /// PLAY only, set at every end: seconds from the end of the precompile (or from the start when there was none).
    played_secs: Option<u64>,
    /// PLAY only, set when it failed: the mods the game had loaded, for the interface to say to try without them.
    mods: Vec<String>,
    /// PLAY only, set when it crashed: the mod whose code is among the calls it stopped in ([`mod_at_fault`]).
    mod_at_fault: Option<String>,
    /// PLAY only, set when it crashed: the game's file whose copy did not finish (`diagnostics::cut_short`).
    short_file: Option<String>,
    /// PLAY only, set when it failed: the game's file the native engine found damaged on the drive ([`by_damaged_file`]).
    damaged_file: Option<String>,
    /// It ended on something the team can look into ([`Runner::crash`]): the interface offers to send a report.
    reportable: bool,
    /// What the game itself gave up with ([`last_words`]), for the interface to show before any general sentence.
    said: Option<String>,
    /// Why the shaders were not prepared, in the game's words ([`unmade_why`]).
    unmade_why: Option<String>,
    /// Why the graphics card was lost, as DXGI names it (`device_removed.rs`).
    removed: Option<String>,
    /// By how much the clocks of the card that was lost were raised: "+250 / +1000 MHz", core and memory.
    raised_clocks: Option<String>,
    /// It crashed in the shader compiler of NVIDIA's driver.
    nvidia_compiler: bool,
    /// It crashed in NVIDIA's driver with its Smooth Motion at work.
    smooth_motion: bool,
    /// The part of the graphics card's driver it crashed in: `nvgpucomp64.dll`.
    driver: Option<String>,
    /// PLAY only: DLSS's frame generation was on and made no picture in all this game ([`generated_none`]).
    generated_none: bool,
    /// PLAY only: the native engine plays, or played.
    native: bool,
    /// PLAY only: why the usual engine plays although the native one was asked for, in leonida.exe's words.
    native_unused: Option<String>,
}

/// The cause of a failed run, as a code the interface words itself (the English message stays in `message`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CrashReason {
    AccessViolation,
    DeviceLost,
    CppException,
    /// 0xC0000409: the process ended itself at once (a fail-fast: `__fastfail`, a stack buffer check, `abort`, a panic
    /// that cannot unwind). Running out of video or virtual memory and the integrated GPU are common causes, not the
    /// only ones: the code says no more.
    FailFast,
    /// One of the game's pools was full because Windows gave no memory for it.
    NoMemory,
    /// What was read of the game's files was damaged in the PC's memory during the run, and fine on the drive.
    DamagedMemory,
    UnsupportedGpu,
    /// 0xC000001D on a processor without what leonida.exe is built for ([`processor_lacks`]).
    OldProcessor,
    InternalError,
    /// 0xCFFFFFFF: Windows had it closed as a window that did not respond (its cross, or the Task Manager).
    NotResponding,
    Other,
}

/// The exit code Windows gives a program it closed for not responding.
const NOT_RESPONDING: u32 = 0xCFFF_FFFF;
/// What is said of it after a game of the native engine (`native.not_responding` in the interface).
const NATIVE_NOT_RESPONDING: &str = "Windows closed the game because it had stopped responding (0xCFFFFFFF). The native engine is still being tried out: send the report, and go back to Classic to play meanwhile.";

/// An instruction the processor does not know.
const ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;

/// The first of what leonida.exe and the game are built for (x86-64-v3) that this processor does not have. Such a PC ends every
/// start with 0xC000001D, before leonida.exe can say a word; the launcher is built for any processor.
fn processor_lacks() -> Option<&'static str> {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::is_x86_feature_detected as has;
        let all = [("AVX2", has!("avx2")), ("BMI2", has!("bmi2")), ("FMA", has!("fma")), ("F16C", has!("f16c")), ("LZCNT", has!("lzcnt"))];
        all.into_iter().find(|(_, there)| !there).map(|(name, _)| name)
    }
    #[cfg(not(target_arch = "x86_64"))]
    None
}

/// What 0xC000001D is a sign of, on a processor that `lacks` this.
fn illegal_instruction(lacks: Option<&str>) -> CrashReason {
    if lacks.is_some() { CrashReason::OldProcessor } else { CrashReason::Other }
}

/// Sorts an exit code into a [`CrashReason`], the same way `diagnose_exit_code` words it; a Rust panic wins.
pub(crate) fn crash_reason(code: Option<i32>, panicked: bool) -> CrashReason {
    if panicked {
        return CrashReason::InternalError;
    }
    match code.map(|raw| raw as u32) {
        Some(0xC000_0005) => CrashReason::AccessViolation,
        Some(0x887A_0005 | 0x887A_0006) => CrashReason::DeviceLost,
        Some(0xE06D_7363) => CrashReason::CppException,
        Some(0xC000_0409) => CrashReason::FailFast,
        Some(78) => CrashReason::UnsupportedGpu,
        Some(ILLEGAL_INSTRUCTION) => illegal_instruction(processor_lacks()),
        Some(NOT_RESPONDING) => CrashReason::NotResponding,
        _ => CrashReason::Other,
    }
}

#[derive(Serialize, Clone)]
pub struct Line {
    pub source: &'static str,
    pub text: String,
}

#[derive(Default)]
struct Active {
    kind: Option<Kind>,
    child: Option<Child>,
    cancelled: bool,
    /// The game was asked to close ([`closing::ask`]): it ends by itself, or is ended once that took too long.
    asked: Option<Asked>,
    /// With the native engine, whose game is a program below leonida.exe.
    family: Option<closing::Family>,
    /// Linux: what asks the game to close ([`closing::askers`]), until it is used.
    #[cfg(not(windows))]
    askers: Vec<Command>,
    /// Linux: the native engine is asked for, which takes longer.
    #[cfg(not(windows))]
    asks_native: bool,
    /// Linux: it reached no window of the game, which has to be ended.
    #[cfg(not(windows))]
    nobody: Arc<std::sync::atomic::AtomicBool>,
}

/// A game that was asked to close.
#[derive(Clone, Copy)]
struct Asked {
    at: Instant,
    /// How long it may take.
    within: Duration,
}

impl Active {
    /// Ends the game that was asked to close and did not in time: the time it had, when it did so. (On Linux also one that
    /// could not be asked, of which nothing is told.)
    fn end_if_late(&mut self, now: Instant) -> Result<Option<Duration>> {
        #[cfg(not(windows))]
        let nobody = self.nobody.load(std::sync::atomic::Ordering::Acquire);
        #[cfg(windows)]
        let nobody = false;
        let Some(asked) = self.asked.filter(|asked| nobody || now.saturating_duration_since(asked.at) >= asked.within) else {
            return Ok(None);
        };
        self.asked = None;
        if let Some(child) = self.child.as_mut()
            && child.try_wait()?.is_none()
        {
            if let Some(family) = &self.family {
                family.end();
            }
            end_child(child)?;
            // (One that nobody could ask had no time to use.)
            return Ok((!nobody).then_some(asked.within));
        }
        Ok(None)
    }
}

#[derive(Clone, Default)]
pub struct Runner {
    active: Arc<Mutex<Active>>,
    /// How the last run crashed, for a report on it (`report.rs`); none once another starts.
    crash: Arc<Mutex<Option<Crash>>>,
}

pub fn command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

/// A single-quoted PowerShell text. U+2018 to U+201B end it as the apostrophe does: each is doubled like it.
fn ps_single_quote(text: &str) -> String {
    let mut quoted = String::from('\'');
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

/// leonida.exe's command for NVIDIA's shader heap (Mandy's `nv-profile`): `--check` answers 0 when the heap is
/// raised for the game, 1 when it is the driver's 512 MiB, 2 without an NVIDIA driver (or on a leonida.exe that
/// does not know the command); `--mb N` writes Mandy's own driver profile, as administrator.
const NV_PROFILE: &str = "nv-profile";

/// Mandy's sizes: 1 GiB on cards of 8 GB or less (it comes out of the textures' memory), 2 GiB above.
pub(crate) fn nv_heap_mb_for(vram_bytes: Option<usize>) -> u32 {
    match vram_bytes {
        Some(bytes) if bytes as u64 > 8 << 30 => 2048,
        _ => 1024,
    }
}

pub(crate) fn nv_heap_mb() -> u32 {
    nv_heap_mb_for(crate::hardware::detect().vram())
}

/// `%LOCALAPPDATA%\Leonida\<name>`: Mandy's marks (nv-heap-declined.txt: the prompt was declined, not asked again
/// until it is deleted; nv-profile-set.txt: the size written).
pub(crate) fn nv_mark(name: &str) -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("Leonida").join(name))
}

/// `leonida.exe nv-profile --check`'s exit code.
pub(crate) fn nv_heap_check(exe: &Path, root: &Path) -> Option<i32> {
    command(exe).current_dir(root).args([NV_PROFILE, "--check"]).stdout(Stdio::null()).stderr(Stdio::null()).status().ok()?.code()
}

/// `leonida.exe nv-profile --mb <mb>` as administrator: its exit code, or None when Windows' prompt was declined.
#[cfg(windows)]
pub(crate) fn run_nvprofile_elevated(exe: &Path, root: &Path, mb: u32) -> Option<i32> {
    let script = format!(
        "try {{ $p = Start-Process -FilePath {} -ArgumentList '{NV_PROFILE}','--mb','{mb}' -WorkingDirectory {} -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ErrorAction Stop; exit $p.ExitCode }} catch {{ exit 1223 }}",
        ps_single_quote(&exe.to_string_lossy()),
        ps_single_quote(&root.to_string_lossy()),
    );
    let code = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .status()
        .ok()?
        .code()?;
    (code != 1223).then_some(code)
}

#[cfg(not(windows))]
pub(crate) fn run_nvprofile_elevated(_exe: &Path, _root: &Path, _mb: u32) -> Option<i32> {
    None
}

/// Before PLAY, as Mandy's play script did: on an NVIDIA card whose heap is not raised yet, Windows' administrator
/// prompt asks to raise it (1 GiB, 2 GiB above 8 GB). The game starts whatever the answer; a declined prompt is not
/// asked again until nv-heap-declined.txt is deleted (Prepare the PC's button asks again). LEONIDA_NV_PROFILE=0:
/// never asked.
fn ensure_nvprofile(exe: &Path, root: &Path, output: &mut Output) {
    if std::env::var("LEONIDA_NV_PROFILE").is_ok_and(|v| v == "0") || !exe.is_file() {
        return;
    }
    if nv_mark("nv-heap-declined.txt").is_some_and(|mark| mark.is_file()) {
        return;
    }
    if nv_heap_check(exe, root) != Some(1) {
        return;
    }
    let mb = nv_heap_mb();
    output.message(format!("Raising NVIDIA's shader heap to {mb} MiB (Windows asks)…"));
    output.note(format!("NVIDIA's shader heap is 512 MiB, and the game fills it (device lost, 0x887A0005). Windows asks to raise it to {mb} MiB."));
    match run_nvprofile_elevated(exe, root, mb) {
        Some(0) => {
            if let Some(mark) = nv_mark("nv-profile-set.txt") {
                let _ = mark.parent().map(fs::create_dir_all);
                let _ = fs::write(&mark, format!("{mb}"));
            }
            output.note(format!("NVIDIA's shader heap is {mb} MiB for this game from now on."));
        }
        declined => {
            if declined.is_none()
                && let Some(mark) = nv_mark("nv-heap-declined.txt")
            {
                let _ = mark.parent().map(fs::create_dir_all);
                let _ = fs::write(&mark, "declined");
            }
            output.note("Not raised (declined or refused): a lost device (0x887A0005) is to be expected, above all with ray tracing. Prepare the PC asks again.");
        }
    }
}

pub fn runtime_dir(exe: &Path) -> Result<PathBuf> {
    config::validate_path("leonidaExe", exe)?;
    Ok(exe
        .parent()
        .context("The LEONIDA executable needs a parent directory")?
        .to_owned())
}

pub(crate) fn resolve_runtime_dir(root: &Path, game_dir: &Path, subdir: &str, marker: &str) -> Option<PathBuf> {
    [root.join(subdir), game_dir.join("bin").join(subdir)]
        .into_iter()
        .find(|dir| dir.join(marker).is_file())
}

/// The folder of Intel's XeSS DLLs: the one with its frame generation, which looks nowhere else, or with its upscaler
/// alone, which the game also finds in the `xess` folder beside leonida.exe.
fn xess_dir(root: &Path, game_dir: &Path) -> Option<PathBuf> {
    ["libxess_fg.dll", "libxess.dll"].into_iter().find_map(|dll| resolve_runtime_dir(root, game_dir, "xess", dll))
}

/// What PLAY says to the game for DLSS 5 (Neural Rendering): LEONIDA_DLSS_NR_DIR, the folder of `nvngx_dlssnr.dll`
/// (the `dlss-nr` runtime's `dlssnr\`), as soon as the DLL is installed, always as an absolute path; nothing without it.
/// Whether DLSS 5 is on is the game's `neural_rendering` in settings.ini, which SETTINGS › Upscaling and the game's F1
/// menu both write: LEONIDA_DLSS_NR is never passed, as it would win over the file and lock the F1 choice. The strengths
/// are never passed either: the game's own defaults are kept (all at 1 made skin too red).
///
/// The `dlss-nr-compat` runtime (`dlss-nr-compat\`, the unsigned build for RTX 20/30/40, which the game loads itself and
/// never through NGX) is said the same way, in LEONIDA_DLSS_NR_COMPAT_DIR: never in LEONIDA_DLSS_NR_DIR, which NGX
/// searches.
fn dlss_nr_env(root: &Path, game_dir: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    [("LEONIDA_DLSS_NR_DIR", "dlssnr"), ("LEONIDA_DLSS_NR_COMPAT_DIR", "dlss-nr-compat")]
        .into_iter()
        .filter_map(|(name, folder)| {
            let dir = resolve_runtime_dir(root, game_dir, folder, "nvngx_dlssnr.dll")?;
            // Always an absolute path: a relative one would depend on the game's working folder.
            let dir = std::path::absolute(&dir).unwrap_or(dir);
            Some((name, dir.into_os_string()))
        })
        .collect()
}

/// Whether the advanced options hold the game's frame generation off: LEONIDA_FRAME_GENERATION typed as off. A variable
/// fixes the option for the whole run, F1 cannot turn it on again, so nothing in the run needs the MFG Unlocker.
/// settings.ini's own "off" (SETTINGS, the PLAY page, F1: one file) is not that: F1 turns frame generation on while the
/// game runs, and the unlocker can only be loaded as the game starts.
fn frame_generation_held_off(advanced: &str) -> bool {
    parse_advanced(advanced).0.iter().any(|(name, value)| {
        name == "LEONIDA_FRAME_GENERATION" && (value.trim() == "0" || value.trim().eq_ignore_ascii_case("off"))
    })
}

fn resolve_mfg_unlocker(
    root: &Path,
    game_dir: &Path,
    launch: &config::LaunchOptions,
    streamline_present: bool,
) -> Result<Option<PathBuf>> {
    if !launch.use_mfg_unlocker || !streamline_present {
        return Ok(None);
    }
    if !launch.mfg_unlocker.as_os_str().is_empty() {
        config::validate_path("mfgUnlocker", &launch.mfg_unlocker)?;
        return Ok(Some(launch.mfg_unlocker.clone()));
    }
    Ok([
        root.join("mfg").join("MFGUnlocker.dll"),
        game_dir.join("bin").join("mfg").join("MFGUnlocker.dll"),
    ]
    .into_iter()
    .find(|file| file.is_file()))
}

/// Whether PLAY says the MFG Unlocker is off (`LEONIDA_MFG_UNLOCKER=0`): it is off in the launcher, and the game's F1
/// menu has no choice of its own in its file (`menu`, `settings::load_menu`). An F1 choice is the game's to take
/// (`leonida run`'s `menu_choices`): the variable would win over it and lock the F1 row. The launcher's own switch
/// writes the file too (`SettingsStore.setMfgUnlocker`), so its "off" takes the F1 line out and is said here.
fn mfg_off_said(launch: &config::LaunchOptions, menu: &Values) -> bool {
    !launch.use_mfg_unlocker && !menu.contains_key("mfg_unlocker")
}

/// The MFG Unlocker's overlay settings, beside the working directory.
const MFG_UI_INI: &str = "RTX40MFG-UI.ini";

/// `text` (an `RTX40MFG-UI.ini`) with `[Overlay] FirstLaunchMenuShown=1`, so
/// the unlocker does not open its menu over the game on the first start, or
/// `None` when it already says so. Users still open it with its hotkey.
fn mfg_menu_marked_seen(text: &str) -> Option<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut section = String::new();
    let mut overlay_end = None;
    for (i, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_ascii_lowercase();
            continue;
        }
        if section == "[overlay]" {
            overlay_end = Some(i + 1);
            if let Some((key, value)) = trimmed.split_once('=')
                && key.trim().eq_ignore_ascii_case("FirstLaunchMenuShown")
            {
                if value.trim() == "1" {
                    return None;
                }
                *line = "FirstLaunchMenuShown=1".to_owned();
                return Some(lines.join("\r\n") + "\r\n");
            }
        }
    }
    match overlay_end.or_else(|| lines.iter().position(|l| l.trim().eq_ignore_ascii_case("[overlay]")).map(|i| i + 1)) {
        Some(at) => lines.insert(at, "FirstLaunchMenuShown=1".to_owned()),
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Overlay]".to_owned());
            lines.push("FirstLaunchMenuShown=1".to_owned());
        }
    }
    Some(lines.join("\r\n") + "\r\n")
}

/// The launcher's language for the game's menu and overlay (LEONIDA_LANGUAGE, as Mandy passed it): only a language
/// chosen in the launcher (Auto lets the game read Windows' itself), and only while the game's own Language
/// (settings.ini, the F1 menu) is at its default, so a choice made in the game wins. Each launcher language is one of
/// the game's locales (pt is its pt-BR's alias).
fn game_language(config: &Config, data_dir: &Path) -> Option<&'static str> {
    let language = config::LANGUAGES
        .iter()
        .copied()
        .find(|code| *code == config.language)?;
    let chosen_in_game =
        settings::load(data_dir).is_ok_and(|values| values.contains_key("language"));
    (!chosen_in_game).then_some(language)
}

/// What PLAY says to the game for the output size: LEONIDA_RESOLUTION, or nothing. settings.ini's `resolution` is the one
/// place the size is kept: the launcher's row writes it there (`SettingsStore.setLaunch`), the game's F1 menu too, and
/// the row follows the file after a run. The variable is not passed while the file has the line, as it would win over
/// the file and lock the F1 row: the F1 choice would be lost at the next start. A file without it (written before the
/// launcher kept the size there) gets the launcher's choice once; the variable carries it only when that cannot be
/// written (`writes` false, or the write failed).
fn launch_resolution<'a>(config: &'a Config, data_dir: &Path, writes: bool) -> Option<&'a str> {
    let wanted = config.launch.resolution.as_str();
    if wanted == DEFAULT
        || settings::load(data_dir).is_ok_and(|values| values.contains_key("resolution"))
    {
        return None;
    }
    let kept = writes
        && settings::save(data_dir, &Values::from([("resolution".into(), wanted.into())]))
            .inspect_err(|error| eprintln!("could not keep the resolution in settings.ini: {error:#}"))
            .is_ok();
    (!kept).then_some(wanted)
}

/// Whether two paths name one folder (as Windows gives them where both are there, else as written, case aside).
fn same_folder(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

fn prepare_command(config: &Config, root: &Path, kind: Kind) -> Result<Command> {
    #[cfg(target_os = "macos")]
    if kind == Kind::Shaders {
        let mut child = prepare_command(config, root, Kind::Play)?;
        child.env(PREPARES, "only");
        return Ok(child);
    }
    let mut child = prepare_env(config, root, kind)?;
    if kind != Kind::Play {
        return Ok(child);
    }
    let (paths, launch) = (&config.paths, &config.launch);
    child
        .arg("run")
        .arg(paths.game_dir.join(GAME_EXE))
        .arg("--execute")
        .args(["--console", &launch.console]);
    for (flag, value) in [
        ("--stream-budget", launch.stream_budget),
        ("--card-budget", launch.card_budget),
    ] {
        if let Some(value) = value {
            child.arg(flag).arg(value.to_string());
        }
    }
    child.arg("--");
    if settings::load_menu(&paths.data_dir).get(settings::SKIP_INTRO).is_some_and(|value| value == "1") {
        child.arg("-skipToIIS");
    }
    Ok(child)
}

/// `only`: the native engine compiles what is missing, and no game begins behind it (`render/prepare.rs`).
#[cfg(target_os = "macos")]
const PREPARES: &str = "LEONIDA_NATIVE_RENDER_PREPARE";

/// "Prepare shaders"' arguments: `first-start <game exe>`, the precompile PLAY runs before the title.
fn shader_args(child: &mut Command, config: &Config) {
    // (A start of the native engine's, which has its arguments already: `prepare_command`.)
    if cfg!(target_os = "macos") {
        return;
    }
    child.arg("first-start").arg(config.paths.game_dir.join(GAME_EXE));
}

/// A line (lower case) saying this leonida.exe does not know the shader step: an older build, run in compatibility
/// mode (`translate --pipelines`) instead.
fn unknown_prepare_line(lower: &str) -> bool {
    (lower.contains("first-start") || lower.contains("prepare-shaders"))
        && (lower.contains("unrecognized subcommand")
            || lower.contains("unknown command")
            || lower.contains("unexpected argument")
            || lower.contains("unknown subcommand"))
}

/// In a session the game reads its own memory with nothing asked of Windows before, which held a picture back every ten
/// seconds or so (docs/online.md). leonida.exe waits to be asked for it, so PLAY asks; "0" is the game's old way.
/// Both engines then load nothing from the mods folders.
const NO_MODS: &str = "LEONIDA_NO_MODS";
const ONLINE_READS: &str = "LEONIDA_ONLINE_READS";

/// What PLAY says for [`ONLINE_READS`]: the player's own word when they set the variable in Windows (`set`), else on.
/// One typed in the advanced options goes over both.
fn online_reads(set: Option<std::ffi::OsString>) -> std::ffi::OsString {
    set.filter(|value| !value.is_empty()).unwrap_or_else(|| "1".into())
}

/// The lighting's lists recorded by a thread more, which the game turns on by the processor. Left to it on NVIDIA cards, on
/// which it was played, and on AMD's: the same calls go to the driver in the same order, from another thread, and other
/// ports whose players have Radeons record all of the game's lists so by default. On any other card PLAY says no, until it
/// has been tried on one.
const LISTS_NOTED: &str = "LEONIDA_LISTS_NOTED";

/// What PLAY says for [`LISTS_NOTED`] on a card of `vendor` (its PCI number, 0 where none was found): the player's own word
/// when they set the variable in Windows (`set`), nothing on an NVIDIA card or an AMD one, where the game goes by its rule,
/// else no.
fn lists_noted(set: Option<std::ffi::OsString>, vendor: u32) -> Option<std::ffi::OsString> {
    set.filter(|value| !value.is_empty()).or_else(|| (!matches!(vendor, 0x10de | 0x1002)).then(|| "0".into()))
}

/// The child with what PLAY says to the game in its environment (and, for the shader and profile tools, their
/// arguments too); `prepare_command` adds PLAY's own arguments.
fn prepare_env(config: &Config, root: &Path, kind: Kind) -> Result<Command> {
    env_for(config, root, kind, true)
}

/// PLAY's environment for a question asked of leonida.exe (`fg-tools`, `recommend`), with nothing written: no shader
/// cache folder made, the MFG Unlocker's first-launch menu left as it is.
pub(crate) fn question_env(config: &Config, root: &Path) -> Result<Command> {
    env_for(config, root, Kind::Play, false)
}

/// `prepare_env`'s work; `writes` false leaves every file and folder as it is (`question_env`).
fn env_for(config: &Config, root: &Path, kind: Kind, writes: bool) -> Result<Command> {
    let paths = &config.paths;
    let mut child = command(&paths.leonida_exe);
    child.current_dir(root);
    child
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("LEONIDA_") {
            child.env_remove(key);
        }
    }
    child.env("LEONIDA_LOG", "info").env("NO_COLOR", "1");
    // MANDY_LAUNCHER: leonida.exe writes its precompile progress for the launcher's bar (one "@progress" line as
    // each pipeline is ready), Mandy's protocol; not a LEONIDA_ name, which the loop above clears.
    child.env("MANDY_LAUNCHER", "1");
    if kind == Kind::Profile {
        return Ok(child);
    }

    config::validate_path("gameDir", &paths.game_dir)?;
    config::validate_path("cacheDir", &paths.cache_dir)?;
    // The game reads the shader-replace folder beside leonida.exe by itself, so that one is not named; only another
    // folder the player chose is.
    let shader_replace = Some(&paths.shader_replace)
        .filter(|dir| !dir.as_os_str().is_empty() && !same_folder(dir, &root.join("shader-replace")));
    if let Some(dir) = shader_replace {
        config::validate_path("shaderReplace", dir)?;
    }

    if writes {
        fs::create_dir_all(&paths.cache_dir).context("Creating the shader cache directory")?;
    }
    child
        .env("LEONIDA_GAME_DIR", &paths.game_dir)
        .env("LEONIDA_CACHE_DIR", run_cache_dir(config));
    if let Some(dir) = shader_replace {
        child.env("LEONIDA_SHADER_REPLACE", dir);
    }
    // The data folder for the shader step too: a custom one holds the pipeline cache PLAY reads, so first-start
    // must fill that one, not the default.
    config::ensure_set("dataDir", &paths.data_dir)?;
    let data = config::data_dir(&paths.data_dir)?;
    child.env("LEONIDA_DATA_DIR", &data);
    if kind == Kind::Shaders {
        // Of the engine that would play. What is typed in the advanced options says how it is done, too: on how many
        // threads, or that it is the other engine after all.
        if writes && native_engine::chosen(config) {
            // (The cache folder is set above already, from them too.)
            let typed = parse_advanced(&config.launch.advanced).0.into_iter().filter(|(name, _)| name != "LEONIDA_CACHE_DIR");
            child.env(native_engine::SWITCH, "1").envs(typed);
        }
        return Ok(child);
    }

    let language = game_language(config, &data);
    let dlss_dir = resolve_runtime_dir(root, &paths.game_dir, "dlss", "nvngx_dlss.dll")
        .unwrap_or_else(|| root.join("dlss"));
    let fsr_dir = resolve_runtime_dir(
        root,
        &paths.game_dir,
        "fsr",
        "amd_fidelityfx_loader_dx12.dll",
    )
    .unwrap_or_else(|| root.join("fsr"));
    let streamline_dir =
        resolve_runtime_dir(root, &paths.game_dir, "streamline", "sl.interposer.dll");
    child
        .env("LEONIDA_DLSS_PATH", dlss_dir)
        .env("LEONIDA_FSR_PATH", fsr_dir);
    if let Some(ref dir) = streamline_dir {
        child.env("LEONIDA_STREAMLINE_DIR", dir);
    }
    // Intel's XeSS DLLs: the frame generation's (the `xess` runtime), for the frame generator XeFG, and the upscaler's
    // (`xess-sr`), which goes beside them.
    if let Some(dir) = xess_dir(root, &paths.game_dir) {
        child.env("LEONIDA_XESS_PATH", dir);
    }

    let launch = &config.launch;
    if frame_generation_held_off(&launch.advanced) {
        // Said as off, not left out: the game finds an unlocker in `mfg\` by itself on an RTX 20/30, where it can keep
        // DLSS upscaling from starting. A LEONIDA_MFG_UNLOCKER typed in the advanced options still wins, below.
        child.env("LEONIDA_MFG_UNLOCKER", "0");
    } else if let Some(mfg) = resolve_mfg_unlocker(root, &paths.game_dir, launch, streamline_dir.is_some())? {
        child.env("LEONIDA_MFG_UNLOCKER", mfg);
        // Mandy already configures the unlocker: keep its first-launch menu closed.
        let ini = root.join(MFG_UI_INI);
        let text = fs::read_to_string(&ini).unwrap_or_default();
        if let Some(seen) = mfg_menu_marked_seen(&text).filter(|_| writes)
            && let Err(error) = fs::write(&ini, seen)
        {
            eprintln!("could not write {}: {error}", ini.display());
        }
    } else if launch.use_mfg_unlocker {
        // On, and no file of it: an RTX 40's unlocker is built into the game and needs none, but waits to be asked.
        // On an RTX 20/30 the game then says the file is missing.
        child.env("LEONIDA_MFG_UNLOCKER", "1");
    } else if mfg_off_said(launch, &settings::load_menu(&data)) {
        // The player's "off" is said to the game: it finds an unlocker in `mfg\` by itself and would turn it on
        // for an RTX 20/30 otherwise.
        child.env("LEONIDA_MFG_UNLOCKER", "0");
    }
    if launch.without_mods {
        child.env(NO_MODS, "1");
    }
    if let Some(size) = launch_resolution(config, &data, writes) {
        let resolution = SETTINGS.iter().find(|def| def.key == "resolution").unwrap();
        child.env(resolution.env.unwrap(), size);
    }
    if launch.dlss_preset != DEFAULT {
        child.env("LEONIDA_DLSS_PRESET", &launch.dlss_preset);
    }
    // DLSS 5 (Neural Rendering): where NVIDIA's DLL is, once the `dlss-nr` runtime is installed (`dlssnr\`). On or off
    // is settings.ini's `neural_rendering`, shared with the game's F1 menu.
    for (name, value) in dlss_nr_env(root, &paths.game_dir) {
        child.env(name, value);
    }
    for (name, value) in crate::card_textures::env(config, root) {
        child.env(name, value);
    }
    // Nothing is passed at the default, the most there are: the game then takes as many as the processor has room for.
    if launch.subrender_workers != config::LaunchOptions::default().subrender_workers {
        child.env("LEONIDA_SUBRENDER_WORKERS", launch.subrender_workers.to_string());
    }
    if let Some(cap) = launch.dstorage_cache_gb {
        child.env("LEONIDA_DSTORAGE_CACHE_GB", cap.to_string());
    }
    if let Some(language) = language {
        child.env("LEONIDA_LANGUAGE", language);
    }
    // The display mode only when chosen here: a variable set makes the game hold the option fixed, so at "default"
    // nothing is passed and the choice made in the game (F1, Alt+Enter) is kept.
    if let mode @ ("borderless" | "windowed") = launch.display_mode.as_str() {
        child.env("LEONIDA_DISPLAY_MODE", mode);
    }
    if let Some(display) = displays::launch_value(&launch.game_display) {
        child.env("LEONIDA_DISPLAY", display);
    }
    // Both engines read this name (the native one is told it by its own, `apps/leonida/src/native.rs`).
    if launch.total_frame_rate == "auto" || launch.total_frame_rate.parse::<u32>().is_ok() {
        child.env("LEONIDA_FG_FRAME_CAP", &launch.total_frame_rate);
    }
    // PLAY and what is made before it: the questions to leonida.exe and the benchmark are the usual engine's.
    if writes && native_engine::chosen(config) {
        child.env(native_engine::SWITCH, "1");
    }
    child.env(ONLINE_READS, online_reads(std::env::var_os(ONLINE_READS)));
    if let Some(noted) = lists_noted(std::env::var_os(LISTS_NOTED), crate::pcsetup::facts().vendor) {
        child.env(LISTS_NOTED, noted);
    }
    // The advanced options last, so a variable typed there wins over the launcher's own (as in Mandy). The cache
    // folder is set above already, from them too (`run_cache_dir`: an empty one is not passed).
    for (name, value) in parse_advanced(&launch.advanced).0 {
        if name != "LEONIDA_CACHE_DIR" {
            child.env(name, value);
        }
    }

    Ok(child)
}

/// The cache folder a run of leonida.exe uses: a LEONIDA_CACHE_DIR typed in the advanced options wins over the
/// configured one (an empty one counts as unset). PLAY and Compile only get it, a run's record is marked made for it,
/// and the pipelines' state is read in it (`prepare_status`).
pub(crate) fn run_cache_dir(config: &Config) -> PathBuf {
    parse_advanced(&config.launch.advanced)
        .0
        .into_iter()
        .find(|(name, dir)| name == "LEONIDA_CACHE_DIR" && !dir.is_empty())
        .map_or_else(|| config.paths.cache_dir.clone(), |(_, dir)| PathBuf::from(dir))
}

/// Whether this exe has its pipelines made for this card and driver in the cache folder a run of `config` uses
/// ([`run_cache_dir`]), from the launcher's record in `base`; `read` reads the identity (`stats::Identity::of`: it
/// hashes the exe). What `prepare_status` answers.
pub(crate) fn prepare_state_now(
    base: &Path,
    config: &Config,
    read: impl FnOnce(&Path, &Path) -> stats::Identity,
) -> stats::PrepareState {
    let now = read(&config.paths.leonida_exe, &run_cache_dir(config));
    stats::prepare_state(&stats::load(base), &now)
}

/// How long the launcher waits for a question it asks leonida.exe (`fg-tools`, `recommend`) before it gives up.
#[cfg(windows)]
const ASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);
#[cfg(not(windows))]
const ASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(not(windows))]
pub(crate) fn wrap_prepared(
    prepared: &Command,
    config: &Config,
    base: &Path,
    root: &Path,
    extra_args: &[std::ffi::OsString],
    diagnostic: bool,
) -> Result<Command> {
    let mut args: Vec<std::ffi::OsString> = prepared.get_args().map(|a| a.to_os_string()).collect();
    args.extend_from_slice(extra_args);
    let envs: Vec<(String, std::ffi::OsString)> = prepared
        .get_envs()
        .filter_map(|(k, v)| Some((k.to_string_lossy().into_owned(), v?.to_os_string())))
        .collect();
    crate::host::wrap_windows_command(
        config,
        base,
        Path::new(prepared.get_program()),
        root,
        &args,
        &envs,
        diagnostic,
    )
}

/// Ends the game, or whatever else runs, at once. On Linux the child is a wrapper, and what it started goes with it.
fn end_child(child: &mut Child) -> Result<()> {
    #[cfg(target_os = "linux")]
    crate::linux::kill_process_group(child);
    #[cfg(target_os = "macos")]
    crate::mac::end_game(child);
    #[cfg(windows)]
    child.kill().context("Stopping leonida.exe")?;
    Ok(())
}

/// Stops a question asked of leonida.exe. On Linux the child is a wrapper with Wine and leonida.exe behind it, and all of
/// it is stopped, so that nothing is written after the answer was given up: Proton, Wine and `gamemoderun` keep them in
/// the wrapper's process group, and `umu-run`, which gives them a session of their own, passes the signal on to them.
fn stop_question(child: &mut Child) {
    #[cfg(not(windows))]
    crate::host::kill_process_group(child);
    #[cfg(windows)]
    let _ = child.kill();
    let _ = child.wait();
}

/// The child's output, or None when it has not ended within `limit` (it is then stopped): a question that hangs
/// leaves its card unshown instead of holding a thread. The pipes are read only until the same limit too: a child
/// that ended while a process it started still holds them gives what was read by then.
pub(crate) fn output_within(child: &mut Command, limit: Duration) -> std::io::Result<Option<std::process::Output>> {
    let mut running = child.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (done, finished) = mpsc::channel();
    let stdout = read_pipe(running.stdout.take(), done.clone());
    let stderr = read_pipe(running.stderr.take(), done);
    let deadline = Instant::now() + limit;
    let status = loop {
        match running.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                // Not left running behind the error.
                stop_question(&mut running);
                return Err(error);
            }
        }
        if Instant::now() >= deadline {
            stop_question(&mut running);
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(50));
    };
    // Both readers reach the pipe's end once every process holding it has ended, but not past the limit: the
    // readers left behind end on their own when the last holder does.
    for _ in 0..2 {
        if finished.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_err() {
            break;
        }
    }
    let taken = |bytes: &Arc<Mutex<Vec<u8>>>| bytes.lock().map(|b| b.clone()).unwrap_or_default();
    Ok(Some(std::process::Output { status, stdout: taken(&stdout), stderr: taken(&stderr) }))
}

/// Reads `pipe` on its own thread into the returned buffer, as it comes, and says on `done` when it reached the end.
fn read_pipe(pipe: Option<impl Read + Send + 'static>, done: mpsc::Sender<()>) -> Arc<Mutex<Vec<u8>>> {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&bytes);
    thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => match sink.lock() {
                        Ok(mut buffer) => buffer.extend_from_slice(&chunk[..n]),
                        Err(_) => break,
                    },
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        let _ = done.send(());
    });
    bytes
}

/// Whether the game finds DittoSR, which no package brings: its DLL in the folder LEONIDA_DITTOSR_PATH names (the
/// advanced options, else `of_this_pc`, the variable PLAY hands down), else in `dittosr\` beside leonida.exe. The game's
/// rule (`library_path` in crates/leonida-gpu/src/ffx.rs): change both together.
pub(crate) fn ditto_found(config: &Config, root: &Path, of_this_pc: Option<std::ffi::OsString>) -> bool {
    let typed = parse_advanced(&config.launch.advanced)
        .0
        .into_iter()
        .rev()
        .find(|(name, _)| name == "LEONIDA_DITTOSR_PATH")
        .map(|(_, folder)| std::ffi::OsString::from(folder));
    let folder = typed
        .or(of_this_pc)
        .filter(|folder| !folder.to_string_lossy().trim().is_empty())
        .map_or_else(|| root.join("dittosr"), |folder| root.join(folder));
    folder.join("amd_fidelityfx_dx12.dll").is_file()
}

/// What the game would find for frame generation with PLAY's settings: `leonida.exe fg-tools --json` run with
/// the same environment (the card, an MFG Unlocker or OptiScaler found beside it, what is chosen and why). None
/// when this leonida.exe has no such command (an older build) or its answer is not JSON.
pub fn fg_tools(config: &Config, root: &Path, base: &Path) -> Result<Option<serde_json::Value>> {
    #[cfg(windows)]
    let _ = base;
    let mut child = question_env(config, root)?;
    #[cfg(not(windows))]
    let mut child = wrap_prepared(
        &child,
        config,
        base,
        root,
        &["fg-tools".into(), "--json".into()],
        false,
    )?;
    #[cfg(windows)]
    child.current_dir(root).env("NO_COLOR", "1").arg("fg-tools").arg("--json");
    let Some(out) = output_within(&mut child, ASK_LIMIT).context("Starting leonida.exe fg-tools")? else {
        return Ok(None);
    };
    if !out.status.success() {
        return Ok(None);
    }
    Ok(parse_fg_tools(&String::from_utf8_lossy(&out.stdout)))
}

/// The displays as Wine names them for the game (`leonida.exe displays`). None when this leonida.exe has no such command,
/// or did not answer.
#[cfg(target_os = "linux")]
pub fn wines_displays(config: &Config, root: &Path, base: &Path) -> Result<Option<serde_json::Value>> {
    let mut child = wrap_prepared(&question_env(config, root)?, config, base, root, &["displays".into()], false)?;
    let Some(out) = output_within(&mut child, ASK_LIMIT).context("Starting leonida.exe displays")? else {
        return Ok(None);
    };
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(text.lines().rev().filter_map(|line| serde_json::from_str::<serde_json::Value>(line.trim()).ok()).find(|said| said.is_array()))
}

/// `leonida.exe recommend <game exe>`: the settings that work best on this PC beside what is set now (JSON), with
/// PLAY's environment so it reads the same settings file. `action` "apply" writes the proposed lines, "decline"
/// notes the player's no; anything else only reads. None when this leonida.exe has no such command. An answer
/// (apply or decline) that fails or does not end is an error (leonida.exe's last stderr line, or the limit), so the
/// launcher does not report it as done. It is not proof that nothing was written: an answer stopped at the limit
/// may have written part of the file, which the launcher reads again.
pub fn recommend(config: &Config, root: &Path, base: &Path, action: &str) -> Result<Option<serde_json::Value>> {
    #[cfg(windows)]
    let _ = base;
    let mut child = question_env(config, root)?;
    let answer = match action {
        "apply" => Some("--apply"),
        "decline" => Some("--decline"),
        _ => None,
    };
    #[cfg(not(windows))]
    let mut child = {
        let mut extra: Vec<std::ffi::OsString> = vec![
            "recommend".into(),
            config.paths.game_dir.join(GAME_EXE).into_os_string(),
        ];
        if let Some(flag) = answer {
            extra.push(flag.into());
        }
        wrap_prepared(&child, config, base, root, &extra, false)?
    };
    #[cfg(windows)]
    {
        child.current_dir(root).env("NO_COLOR", "1").arg("recommend").arg(config.paths.game_dir.join(GAME_EXE));
        if let Some(flag) = answer {
            child.arg(flag);
        }
    }
    let Some(out) = output_within(&mut child, ASK_LIMIT).context("Starting leonida.exe recommend")? else {
        if let Some(flag) = answer {
            anyhow::bail!("leonida.exe recommend {flag} did not answer within {} s", ASK_LIMIT.as_secs());
        }
        return Ok(None);
    };
    if !out.status.success() {
        if let Some(flag) = answer {
            return Err(answer_failed(flag, out.status.code(), &out.stderr));
        }
        return Ok(None);
    }
    Ok(parse_report(&String::from_utf8_lossy(&out.stdout)))
}

/// The last non-empty line of a child's stderr.
fn last_stderr_line(stderr: &[u8]) -> Option<String> {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// The error of a recommend answer that leonida.exe refused: its last stderr line, else its exit code.
fn answer_failed(flag: &str, code: Option<i32>, stderr: &[u8]) -> anyhow::Error {
    match last_stderr_line(stderr) {
        Some(line) => anyhow::anyhow!("leonida.exe recommend {flag} failed: {line}"),
        None => match code {
            Some(code) => anyhow::anyhow!("leonida.exe recommend {flag} failed (exit code {code})"),
            None => anyhow::anyhow!("leonida.exe recommend {flag} failed"),
        },
    }
}

/// A report printed as one JSON object, possibly over several lines and after log lines: from the first line that
/// opens it to the end.
pub fn parse_report(stdout: &str) -> Option<serde_json::Value> {
    let start = stdout.lines().position(|line| line.trim_start().starts_with('{'))?;
    let text: Vec<&str> = stdout.lines().skip(start).collect();
    serde_json::from_str::<serde_json::Value>(&text.join("\n")).ok().filter(|v| v.is_object())
}

/// The report's line in `leonida fg-tools --json`'s output: the last line that reads as a JSON object.
pub fn parse_fg_tools(stdout: &str) -> Option<serde_json::Value> {
    stdout
        .lines()
        .rev()
        .map(str::trim)
        .filter(|line| line.starts_with('{'))
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok().filter(|v| v.is_object()))
}

/// The options of one part of the advanced options: a space ahead of the next `LEONIDA_NAME=` parts two of them, as people write
/// variables in a shell. A part whose value begins with a quote stays whole.
fn apart(part: &str) -> Vec<&str> {
    if part.split_once('=').is_some_and(|(_, value)| value.trim_start().starts_with(['"', '\''])) {
        return vec![part];
    }
    let begins = |at: usize| {
        part[..at].ends_with(char::is_whitespace)
            && part[at..].split_once('=').is_some_and(|(name, _)| name.starts_with("LEONIDA_") && advanced_name(name))
    };
    let mut out = Vec::new();
    let mut from = 0;
    for (at, _) in part.match_indices("LEONIDA_").filter(|&(at, _)| at > 0 && begins(at)) {
        out.push(part[from..at].trim_end());
        from = at;
    }
    out.push(&part[from..]);
    out
}

/// Mandy's advanced options (`parse_advanced`): `NAME=value` pairs separated by `;`, new lines or a space ([`apart`]), each NAME a
/// LEONIDA_* variable (`LEONIDA_` then 1 to 64 of A-Z, 0-9, _). A value in matching quotes loses them; a value with a
/// double quote or a NUL is not passed. Returns the pairs in order (a later one of the same name wins), and the
/// parts that are not such a pair (shown, not passed).
pub(crate) fn parse_advanced(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut values: Vec<(String, String)> = Vec::new();
    let mut wrong = Vec::new();
    for part in text.split([';', '\r', '\n']).flat_map(apart) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, value, sep) = match part.split_once('=') {
            Some((name, value)) => (name.trim(), value.trim(), true),
            None => (part, "", false),
        };
        let mut value = value;
        if value.len() >= 2 {
            let (first, last) = (value.as_bytes()[0], value.as_bytes()[value.len() - 1]);
            if first == last && (first == b'"' || first == b'\'') {
                value = &value[1..value.len() - 1];
            }
        }
        if !sep || !advanced_name(name) || value.contains(['"', '\0']) {
            wrong.push(part.to_owned());
            continue;
        }
        values.retain(|(known, _)| known != name);
        values.push((name.to_owned(), value.to_owned()));
    }
    (values, wrong)
}

fn advanced_name(name: &str) -> bool {
    let valid_chars = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    };
    if let Some(rest) = name.strip_prefix("LEONIDA_") {
        return valid_chars(rest);
    }
    #[cfg(target_os = "linux")]
    {
        // (Mesa's own options have small letters. This one the launcher sets itself: whoever wants another value can say so.)
        if name == crate::linux::MESA_WAITS.0 {
            return true;
        }
        for prefix in [
            "VKD3D_", "PROTON_", "WINE", "DXVK_", "RADV_", "MESA_", "AMD_", "DRI_PRIME", "MANGOHUD", "__GL_", "__NV_",
        ] {
            if let Some(rest) = name.strip_prefix(prefix) {
                return (rest.is_empty() && matches!(prefix, "DRI_PRIME" | "MANGOHUD"))
                    || valid_chars(rest);
            }
        }
    }
    false
}

/// The precompile's progress lines leonida.exe writes before the game (Mandy's protocol, MANDY_LAUNCHER=1):
/// `@progress pipelines <made> <all> <seconds left>` and `@progress shaders <kB read> <kB in all> <seconds left>`.
/// Gives the phase ("pipelines" or "shaders"), done, total and seconds left.
fn precompile_progress(text: &str) -> Option<(&'static str, u64, u64, u64)> {
    let rest = text.trim().strip_prefix("@progress ")?;
    let mut parts = rest.split_whitespace();
    let phase = match parts.next()? {
        "pipelines" => "pipelines",
        "shaders" => "shaders",
        _ => return None,
    };
    let done: u64 = parts.next()?.parse().ok()?;
    let total: u64 = parts.next()?.parse().ok()?;
    let left: u64 = parts.next()?.parse().ok()?;
    let more = parts.count();
    if more > 1 || more == 1 && precompile_share(text).is_none() {
        return None;
    }
    Some((phase, done.min(total), total, left))
}

/// What a Mac's engine says besides: how much of the time that step takes is over, in thousandths. (How many are made says nothing of it there: the
/// large ones go first.)
fn precompile_share(text: &str) -> Option<u64> {
    let share = text.trim().strip_prefix("@progress pipelines ")?.split_whitespace().nth(3)?;
    share.parse().ok().filter(|share| *share <= 1000)
}

/// The precompile's line when its list is known: "94112 pipelines known, 36709 made before (...), 0 bad; 94112 to
/// make, 14 processes". Gives how many are to make (the bar turns to the pipelines before the first is made).
fn precompile_start(text: &str) -> Option<u64> {
    let text = text.trim();
    let (head, rest) = text.split_once(" pipelines known, ")?;
    head.trim().parse::<u64>().ok()?;
    let (_, tail) = rest.split_once("; ")?;
    let (count, after) = tail.split_once(" to make")?;
    after.trim_start().starts_with(',').then_some(())?;
    count.trim().parse().ok()
}

/// The first start's own end: "The pipeline list is made", after its precompile and the pipeline-blob step.
fn list_made(text: &str) -> bool {
    text.contains("The pipeline list is made")
}

/// The precompile's end: its summary ("<n> made in <s> s (...)"), the first start's "The pipeline list is made",
/// or a start with nothing to make.
fn precompile_end(text: &str) -> bool {
    let text = text.trim();
    list_made(text) || precompile_start(text) == Some(0) || summary_made(text).is_some()
}

/// Of the precompile's summary ("<n> made in <s> s (<r> have no host pipeline, <c> ended their process); ..."), the
/// pipelines that ended their process: answered as the game counts them (warm.rs: noted in `warm-bad.txt`, never made
/// again). 0 when the line does not say.
fn summary_ended(text: &str) -> u64 {
    text.split_once(" ended their process")
        .and_then(|(head, _)| head.rsplit([' ', '(']).next())
        .and_then(|count| count.parse().ok())
        .unwrap_or(0)
}

/// The precompile's summary, "<n> made in <s> s (...)" (warm.rs): how many it made.
fn summary_made(text: &str) -> Option<u64> {
    let (made, rest) = text.trim().split_once(" made in ")?;
    let seconds = rest.split_once(" s").map(|(s, _)| s)?;
    let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let made = made.rsplit(' ').next().filter(|n| digits(n))?;
    if !digits(seconds) {
        return None;
    }
    made.parse().ok()
}

/// A first start's notes that its precompile failed or was stopped (first_start.rs `note_end`): its end, with the
/// list not made. ("… failed twice on this PC" is not one of them: no precompile ran.)
fn list_not_made(text: &str) -> bool {
    matches!(unmade(text), Some(Unmade::Failed | Unmade::LastTry | Unmade::Rests | Unmade::Stopped))
}

/// How a first start left its list unmade ([`unmade`]). A Prepare shaders run says it at its end ([`run_end`]): its
/// process exits well all the same.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unmade {
    /// Its precompile failed (first_start.rs `note_end`): the next start tries again.
    Failed,
    /// It failed for the second time for this list (`failed_said`): this precompile ran, and none is tried again until
    /// what [`Self::GaveUp`] waits for.
    LastTry,
    /// It failed, and is not tried again right away, but later, as the note says (`failed_said`): with more memory free (that may be at the next start) or the next
    /// pipeline the game meets, or in a week.
    Rests,
    /// Its precompile was stopped (`note_end`): the next start goes on.
    Stopped,
    /// It failed twice before for this list (first_start.rs `Due::GaveUp`): no precompile ran, and none is tried again
    /// until the list's id changes (the driver, the pipeline list shipped beside leonida.exe) or its note goes with the
    /// shader cache. Compile now would only repeat the skip: the end message says what makes it try again.
    GaveUp,
    /// It could not be set up (first_start.rs `ensure`: the identity the list is made for could not be read) or its
    /// process not started (`start_and_wait`, in PLAY's own process): no precompile ran; the next start tries again.
    NotStarted,
}

/// The end of a Prepare shaders run whose first start left its list unmade, one per [`Unmade`]. The interface words
/// each one (`launcher/src/lib/state/progress.ts`, `SHADERS_ENDS`).
const SHADERS_FAILED: &str = "Prepare Shaders ended: the pipeline list's precompile failed";
const SHADERS_LAST_TRY: &str = "Prepare Shaders ended: the pipeline list's precompile failed for the second time; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared";
const SHADERS_RESTS: &str = "Prepare Shaders ended: the pipeline list's precompile failed; it is not tried again right away, but later";
const SHADERS_STOPPED: &str = "Prepare Shaders ended: the pipeline list's precompile was stopped";
const SHADERS_GAVE_UP: &str = "Prepare Shaders ended: the pipeline list's precompile failed twice on this PC; it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared";
const SHADERS_NOT_STARTED: &str = "Prepare Shaders ended: the pipeline list's precompile could not start";

impl Unmade {
    /// What a Prepare shaders run says at its end.
    fn message(self) -> &'static str {
        match self {
            Self::Failed => SHADERS_FAILED,
            Self::LastTry => SHADERS_LAST_TRY,
            Self::Rests => SHADERS_RESTS,
            Self::Stopped => SHADERS_STOPPED,
            Self::GaveUp => SHADERS_GAVE_UP,
            Self::NotStarted => SHADERS_NOT_STARTED,
        }
    }
}

/// A first start's note that its list is left unmade: its precompile failed or was stopped ([`list_not_made`]), it
/// gave up before ("… failed twice on this PC"), or it could not be set up or started ("… could not be set up (",
/// "… could not be started (": the game starts without it).
fn unmade(text: &str) -> Option<Unmade> {
    let rest = text.trim().strip_prefix("The pipeline list's precompile ")?;
    if rest.starts_with("failed twice on this PC") {
        Some(Unmade::GaveUp)
    } else if rest.starts_with("failed (") {
        // (What the next start does is said behind the reason, which may have words of its own.)
        let then = rest.rsplit_once("); the next start ").map_or("", |(_, then)| then);
        Some(if then.contains(" for now") {
            Unmade::Rests
        } else if then.contains("for that was the second time") {
            Unmade::LastTry
        } else {
            Unmade::Failed
        })
    } else if rest.starts_with("was stopped") {
        Some(Unmade::Stopped)
    } else if rest.starts_with("could not be set up (") || rest.starts_with("could not be started (") {
        Some(Unmade::NotStarted)
    } else {
        None
    }
}

/// What a line of the game says of DLSS's frame generation: true, that it was on for hundreds of frames in front of the
/// player and made none (it is not said with the window behind another, nor with OptiScaler, which makes them itself);
/// false, that it made some, or that another generator took over (crates/leonida-gpu/src/slfg.rs and slfg/choice.rs).
/// It goes by what was measured: many a card whose maker does not offer it makes them with MFG Unlocker.
fn generated_none(text: &str) -> Option<bool> {
    if text.contains("DLSS Frame Generation is on, but no generated frame was shown") {
        return Some(true);
    }
    if text.contains("DLSS frame generation goes through leonida's own path") {
        return Some(false);
    }
    let made = text.split_once("frames shown by DLSS-G of which ")?.1.split(' ').next()?.parse::<u64>().ok()?;
    (made > 0).then_some(false)
}

/// What such a note gives as its reason, between its parentheses: "… precompile failed (<why>); the next start …". The
/// reason may have some of its own.
fn unmade_why(text: &str) -> Option<&str> {
    unmade(text)?;
    let rest = text.split_once('(')?.1;
    let end = ["); the game starts", "): the game starts", "); the next start", "): what is made"];
    end.iter().filter_map(|end| rest.find(end)).min().map(|end| rest[..end].trim()).filter(|why| !why.is_empty())
}

/// Where a run's precompile ends, from the lines it said so far ([`Precompile::ends`]).
#[derive(Default)]
struct Precompile {
    /// A PLAY or Prepare shaders run (both run the first-start step) said a first-start note: its precompile ends at
    /// "The pipeline list is made", which comes after the pipeline-blob step that follows the summary.
    first_start: bool,
    /// Outside a first start: the pipelines the precompile planned, from its known line ("... ; <n> to make, ...").
    to_make: Option<u64>,
}

/// How a line ends a run's precompile ([`Precompile::ends`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// It does not end it.
    No,
    /// It ends it with the pipelines made: the record is marked made ([`note_prepared`]).
    Made,
    /// It ends it with the list not made: a first start's precompile failed or was stopped ([`list_not_made`]), or,
    /// outside a first start, a summary short of the list ([`Precompile::made_whole`]). Over, the game goes on, nothing
    /// is marked made.
    NotMade,
}

impl Precompile {
    /// Takes in a line of a run of `kind`: how it ends the precompile (the game goes on, play counts from there). After
    /// a first-start note (PLAY, or Prepare shaders, which runs the same step) that is "The pipeline list is made", or
    /// its failed or stopped note (nothing made); otherwise [`precompile_end`], made or not as
    /// [`Precompile::made_whole`] says.
    fn ends(&mut self, kind: Kind, text: &str) -> End {
        self.first_start |= matches!(kind, Kind::Play | Kind::Shaders) && first_start_note(text);
        if !self.first_start {
            if let Some(to_make) = precompile_start(text) {
                self.to_make = Some(to_make);
            }
            return match (precompile_end(text), self.made_whole(text)) {
                (false, _) => End::No,
                (true, true) => End::Made,
                (true, false) => End::NotMade,
            };
        }
        if list_made(text) {
            End::Made
        } else if list_not_made(text) {
            End::NotMade
        } else {
            End::No
        }
    }

    /// Outside a first start, whether a line that ends the precompile ([`precompile_end`]) says its list made as the
    /// game counts it (warm.rs `ended`: no planned pipeline left unanswered): "The pipeline list is made", nothing to
    /// make, or a summary whose pipelines made (those with no host pipeline among them) and ended their process
    /// ([`summary_ended`]) reach the known line's count to make. The summary is printed whatever the count (after a
    /// round whose processes ended early, and before an interrupted precompile says so); one with no known line before
    /// it has nothing to be compared with: not made.
    fn made_whole(&self, text: &str) -> bool {
        if list_made(text) || precompile_start(text) == Some(0) {
            return true;
        }
        match (summary_made(text), self.to_make) {
            (Some(made), Some(to_make)) => made.saturating_add(summary_ended(text)) >= to_make,
            _ => false,
        }
    }
}

/// A line that says the pipelines are made (`made`: the precompile's end in this run with its list made as the game
/// counts it, [`Precompile::ends`]; or the list checked, nothing left to make) marks the record as made for
/// `identity`'s exe, card and driver, in its cache folder ("" when none is configured); true when it did. An identity
/// with the exe, card or driver missing marks nothing.
pub(crate) fn note_prepared(
    record: &mut stats::Stats,
    identity: Option<&stats::Identity>,
    made: bool,
    text: &str,
) -> bool {
    let Some(stats::Identity {
        exe_sha256: Some(exe_sha256),
        gpu: Some(gpu),
        driver: Some(driver),
        cache_dir,
        direct3d,
        card: _,
    }) = identity
    else {
        return false;
    };
    if !(made || matches!(stats::parse(text), Some(stats::Event::Checked { .. }))) {
        return false;
    }
    record.prepared_for = Some(stats::PreparedFor {
        exe_sha256: exe_sha256.clone(),
        gpu: gpu.clone(),
        driver: driver.clone(),
        cache_dir: cache_dir.as_deref().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default(),
        direct3d: direct3d.clone().unwrap_or_default(),
    });
    true
}

/// What a first start's note says of a precompile (first_start.rs `ensure`): `Some(true)` when one starts now (the
/// first one with this list, one made again, one for pipelines met while playing), `Some(false)` when none runs
/// (nothing to make, given up, not set up or not started) or none yet (it waits for another first start); `None` for
/// any other line (where a precompile ends is [`Precompile::ends`]'s).
fn precompile_note(text: &str) -> Option<bool> {
    let text = text.trim();
    let starts = [
        "First start with this pipeline list",
        "The pipeline list's precompile runs again",
        "pipelines: the game met pipelines while playing",
    ];
    let none = ["pipelines: the list was made before", "Another first start is making"];
    if starts.iter().any(|prefix| text.starts_with(prefix)) {
        Some(true)
    } else if none.iter().any(|prefix| text.starts_with(prefix))
        || matches!(unmade(text), Some(Unmade::GaveUp | Unmade::NotStarted))
    {
        Some(false)
    } else {
        None
    }
}

/// The first start's own lines, shown as they are under PLAY (first_start.rs).
fn first_start_note(text: &str) -> bool {
    let text = text.trim();
    [
        "First start with this pipeline list",
        "The pipeline list is made",
        "The pipeline list's precompile",
        "Another first start is making",
        "pipelines: the list was made before",
        "pipelines: the game met pipelines while playing",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

/// The status message a line of leonida.exe gives the interface, with `done` and `total` set on `status`; None when
/// the line changes nothing. Under PLAY (`launcher/src/lib/state/run.ts` reads them): "@note <line>", "@pipelines 0"
/// when the list is known, "@<phase> <seconds left>" for each progress line, and "" only at the precompile's end
/// (`ended`, [`Precompile::ends`]).
fn line_status(status: &mut Status, ended: bool, text: &str) -> Option<String> {
    if ended {
        status.done = None;
        status.total = None;
        Some(String::new())
    } else if first_start_note(text) {
        Some(format!("@note {}", text.trim()))
    } else if let Some(total) = precompile_start(text) {
        status.done = Some(0);
        status.total = Some(total);
        Some("@pipelines 0".to_owned())
    } else if let Some(made) = summary_made(text) {
        // A first start's summary, not its end: nothing left to make, and the pipeline-blob step follows. The bar shows
        // the count the summary made, at most the list (full after a whole precompile, the count made after a cut-short
        // one). The progress lines count the same pipelines (warm.rs: both are the pipelines made; one that ended its
        // process is in neither), but their last tick can be throttled, a few behind the summary.
        if let Some(total) = status.total {
            status.done = Some(made.min(total));
        }
        Some("@pipelines 0".to_owned())
    } else if let Some((phase, done, total, left)) = precompile_progress(text) {
        // The bar under PLAY: "@<phase> <seconds left>" for the interface to word. A full bar stays in its phase (with the
        // seconds of what comes after it, 0 when leonida.exe does not know them): the shaders end before the pipelines
        // start, and only the precompile's end above says "".
        status.done = Some(done);
        status.total = Some(total);
        status.share = precompile_share(text);
        Some(format!("@{phase} {left}"))
    } else if status.kind == Kind::Shaders {
        let lower = text.to_ascii_lowercase();
        if let Some((done, total)) = progress(text) {
            status.done = Some(done);
            status.total = Some(total);
            Some(text.to_owned())
        } else if lower.starts_with("containers ") || lower.starts_with("programs ") {
            Some(text.to_owned())
        } else {
            None
        }
    } else {
        None
    }
}

fn progress(text: &str) -> Option<(u64, u64)> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("PROGRESS ") {
        let (done, total) = rest.split_whitespace().next()?.split_once('/')?;
        let (done, total): (u64, u64) = (done.parse().ok()?, total.parse().ok()?);
        return (total > 0).then_some((done.min(total), total));
    }
    if let Some(rest) = text.strip_prefix("programs ") {
        let (done, total) = rest.trim().split_once(" translated of ")?;
        let (done, total): (u64, u64) = (
            done.parse().ok()?,
            total.split_whitespace().next()?.parse().ok()?,
        );
        return (total > 0).then_some((done.min(total), total));
    }
    None
}

fn read_lines(stream: impl Read, source: &'static str, output: mpsc::Sender<Line>) {
    let mut reader = BufReader::new(stream);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&bytes)
                    .trim_end_matches(['\n', '\r'])
                    .to_owned();
                if output.send(Line { source, text }).is_err() {
                    // The run is over, but a game restarted from inside it writes into the same pipes: closed, its next
                    // `println!` would end it. Read to the end, nothing kept.
                    let _ = std::io::copy(&mut reader, &mut std::io::sink());
                    break;
                }
            }
            Err(error) => {
                let _ = output.send(Line {
                    source,
                    text: format!("Reading process output: {error}"),
                });
                break;
            }
        }
    }
}

/// The message a run's end shows; a failed run also sets `status.failed`, and `status.reason` unless it is the NVIDIA
/// profile step (the interface words that step's failures from its message). A Prepare shaders run whose first start
/// left the list unmade (`unmade`, [`Taken::line`]) ends well with its own message ([`Unmade::message`]).
fn run_end(
    kind: Kind,
    cancelled: bool,
    result: Result<RunReport>,
    unmade: Option<Unmade>,
    status: &mut Status,
    root: &Path,
    data_dir: &Path,
) -> String {
    if cancelled {
        return if kind == Kind::Play { "Game stopped".into() } else { "Operation canceled".into() };
    }
    match result {
        Ok(report) if report.exit.success() && report.compatibility_mode => {
            "Shader translation finished in compatibility mode".into()
        }
        // A Prepare shaders run whose first start left the list unmade exits well: its end says how.
        Ok(report) if report.exit.success() => match unmade {
            Some(how) if kind == Kind::Shaders => how.message().into(),
            _ => format!("{} finished", kind.label()),
        },
        Ok(report) if kind == Kind::Profile && report.exit.code() == Some(3) => {
            "NVIDIA shader profile needs no changes".into()
        }
        Ok(report) => {
            status.failed = true;
            if kind != Kind::Profile {
                status.reason = Some(if cfg!(windows) && no_memory_left(&report) {
                    CrashReason::NoMemory
                } else if by_damaged_memory(&report) {
                    CrashReason::DamagedMemory
                } else {
                    crash_reason(report.code(), report.panic.is_some())
                });
            }
            status.mods = blamed_mods(kind, &report);
            status.damaged_file = by_damaged_file(&report).map(str::to_owned);
            status.said = (kind != Kind::Profile).then(|| last_words(&report)).flatten();
            let lost = status.reason == Some(CrashReason::DeviceLost);
            status.removed = report.removed.clone().filter(|_| lost);
            status.raised_clocks = report.raised_clocks.clone().filter(|_| lost);
            let crash = report.crash(kind);
            status.smooth_motion = crash.as_ref().is_some_and(Crash::in_smooth_motion);
            status.nvidia_compiler = crash.as_ref().is_some_and(Crash::in_nvidia_compiler);
            status.driver = crash.as_ref().and_then(Crash::in_driver);
            if kind == Kind::Profile && report.exit.code() == Some(2) {
                "NVIDIA shader profile requires administrator rights".into()
            } else {
                diagnose_exit(kind, &report, root, data_dir)
            }
        }
        Err(error) => {
            status.failed = true;
            if kind != Kind::Profile {
                status.reason = Some(CrashReason::Other);
            }
            format!("{error:#}")
        }
    }
}

struct RunReport {
    exit: ExitStatus,
    unknown_prepare: bool,
    compatibility_mode: bool,
    /// The first Rust panic Mandy printed (`panicked at <file>:<line>`), if any.
    panic: Option<String>,
    /// The line after it: what a panic says.
    panic_said: Option<String>,
    /// Mandy's own crash report lines (`leonida: unhandled exception …` and the
    /// `title said:` lines after it), when the run ended on a fault.
    fault: Vec<String>,
    /// The calls under that fault (`  #0  <module>+<offset>`).
    frames: Vec<String>,
    /// What the native engine's game said last ([`native_engine::Crash::words`]).
    words: Vec<String>,
    /// The last exception the game told of while it went on (`leonida: first-chance exception <code> …`), with the calls
    /// under it: some crashes end the process right there, and nothing else says where.
    chance: Option<(String, Vec<String>)>,
    /// Why the graphics card was lost, when the game said it (`device_removed.rs`).
    removed: Option<String>,
    /// By how much the card's clocks were raised, as the game said last.
    raised_clocks: Option<String>,
    /// The game said that the graphics card was lost, with a reason or without one.
    #[cfg_attr(windows, allow(dead_code, reason = "Windows gives the whole exit code"))]
    card_lost: bool,
    /// The game said that Windows refused it memory.
    memory_refused: bool,
    /// The native engine found bytes of the game's files damaged in memory ([`native_engine::memory_damaged`]).
    memory_damaged: bool,
    /// The game's file that it found damaged on the drive ([`native_engine::damaged_file`]).
    damaged_file: Option<String>,
    /// MFG Unlocker was on in this game ([`unlocker_on`]).
    unlocker: bool,
    /// The last `Error: …` leonida.exe gave up with.
    error: Option<String>,
    /// The lines under it, after `Caused by:`.
    causes: Vec<String>,
    /// The mods the game said it loaded (`Mod <name> loaded (<path>).`).
    mods: Vec<String>,
    /// The maker of the card, for what to try when it was lost.
    vendor: Option<u32>,
    /// The native engine played and ended badly, with this code: leonida.exe's own is 1 then.
    native: Option<Option<i32>>,
}

/// The code Windows ended the run with. Wine and Proton keep the last eight bits of it (0xC0000005 and 0x887A0005 are
/// both a 5): the rest comes from what the game said before it ended, `fault` (its line on an unhandled exception) and
/// `card_lost` (its line on the card), when the bits agree. A fail-fast says nothing; leonida.exe has no 9 of its own.
#[cfg(any(not(windows), test))]
fn whole_code(code: i32, fault: Option<&str>, card_lost: bool) -> i32 {
    let faulted = fault.and_then(|line| {
        let line = line.to_ascii_lowercase();
        let (_, rest) = line.split_once("unhandled exception 0x")?;
        let end = rest.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(rest.len());
        u32::from_str_radix(&rest[..end], 16).ok()
    });
    let lost: &[u32] = if card_lost { &[0x887A_0005, 0x887A_0006] } else { &[] };
    lost.iter()
        .copied()
        .chain(faulted)
        .chain([0xC000_0409])
        .find(|whole| (whole & 0xFF) as i32 == code)
        .map_or(code, |whole| whole as i32)
}

/// Whether a process that ended with `own` ended with the exception `code` (`0xc0000005`). Wine keeps eight bits of it.
fn is_code(own: i32, code: &str) -> bool {
    let kept = if cfg!(windows) { u32::MAX } else { 0xff };
    u32::from_str_radix(code.trim_start_matches("0x"), 16).is_ok_and(|code| code & kept == own as u32 & kept)
}

/// What a program ends with on a C++ exception nobody took.
const CPP_EXCEPTION: i32 = 0xE06D_7363_u32 as i32;

impl RunReport {
    /// The run's exit code, as Windows gives it.
    fn code(&self) -> Option<i32> {
        if let Some(code) = self.native.flatten() {
            return Some(code);
        }
        let code = self.exit.code();
        #[cfg(not(windows))]
        let code = code.map(|code| whole_code(code, self.fault.first().map(String::as_str), self.card_lost));
        code
    }

    /// The native engine's own word on its game's crash, for this and, in the lines it gives back, for the log: that has
    /// where it was alone, and a report to the team is made of it.
    #[must_use]
    fn takes(&mut self, crash: native_engine::Crash) -> Vec<Line> {
        let told = crash.told().map(|text| Line { source: "native", text: text.to_owned() }).collect();
        (self.fault, self.frames, self.words) = (vec![crash.fault], crash.frames, crash.words);
        told
    }

    /// What the native engine's game said before it ended on an exception nobody took: for the Console, and not for the log.
    fn words(&self) -> Option<String> {
        let words = self.words.first().filter(|_| self.code() == Some(CPP_EXCEPTION))?;
        Some(format!("The game said \"{}\"", words.chars().take(140).collect::<String>()))
    }

    /// What a report to the team calls the way this run of `kind` ended; `None` when it ended well.
    /// The calls the run ended in: those of its fault, else those of the last exception it told of, when the process ended
    /// with that very code.
    fn last_calls(&self) -> &[String] {
        match &self.chance {
            Some((code, calls)) if self.frames.is_empty() && self.code().is_some_and(|own| is_code(own, code)) => calls,
            _ => &self.frames,
        }
    }

    fn crash(&self, kind: Kind) -> Option<Crash> {
        if self.exit.success() {
            return None;
        }
        Crash::of(
            kind,
            Ending {
                code: self.code(),
                panic: self.panic.clone(),
                panic_said: self.panic_said.clone(),
                fault: self.fault.first().cloned(),
                frames: self.frames.clone(),
                removed: self.removed.clone(),
                error: self.error.clone(),
            },
        )
        .map(|crash| crash.by_native(self.native.is_some()))
    }
}

struct Output {
    app: AppHandle,
    log: File,
    status: Status,
    /// What the run's lines change besides its status.
    taken: Taken,
    /// When a game of the native engine was last told of ([`Output::still_plays`]).
    beat: Option<Instant>,
}

/// What a run keeps from its lines besides its status: the record, when play began, where the precompile ends.
/// [`Taken::line`] is the loop's own step for each line, apart from the interface (so it is tested as the loop
/// drives it).
struct Taken {
    /// PLAY and Prepare shaders (Compile only, PC SETUP's Compile now: the same first-start step): the launcher's
    /// record of the runs (stats.rs), with its folder. Both mark it made ([`note_prepared`]) and record the precompile
    /// they ran (its counts, its time, its end); only PLAY records the game's times ([`Taken::time`]).
    record: Option<(PathBuf, stats::Stats)>,
    /// With the record: this run's state for the precompile's counts and times ([`stats::Stats::apply`]).
    run: Option<stats::Run>,
    /// A PLAY run: the game starts after the precompile, so the record takes its start and end ([`Taken::time`]) and
    /// the run counts the time played ([`Taken::played_secs`]).
    play: bool,
    /// With the record: this exe, card, driver and cache folder, read when the run starts (what a finished precompile
    /// is recorded for).
    identity: Option<stats::Identity>,
    /// When play began: the start, moved to the end of the run's first precompile when it has one (for
    /// `played_secs`). A later line that would end a precompile (a summary printed while playing) leaves it.
    play_from: Instant,
    /// The run's first precompile ended: play began at `play_from`, and nothing moves it again.
    play_began: bool,
    /// A precompile started before play began and has not ended: the game is not playing. Still set at the run's end
    /// (stopped or crashed while it ran), the run played nothing.
    precompiling: bool,
    /// Where this run's precompile ends.
    precompile: Precompile,
    /// The first start left its list unmade ([`unmade`]): what a Prepare shaders run says at its end ([`run_end`]).
    unmade: Option<Unmade>,
    /// PLAY only: how much of the card's memory this game takes, for the record.
    memory: Option<video_memory::Watch>,
    /// Generated frames were shown in this game: it is no longer one that made none.
    generated: bool,
}

impl Taken {
    /// A run of `kind` starting at `now`, with the launcher's record in `base` (PLAY and Prepare shaders).
    fn new(kind: Kind, base: &Path, now: Instant) -> Self {
        let recorded = matches!(kind, Kind::Play | Kind::Shaders);
        Self {
            record: recorded.then(|| (base.to_owned(), stats::load(base))),
            run: recorded.then(stats::Run::default),
            play: kind == Kind::Play,
            identity: None,
            play_from: now,
            play_began: false,
            precompiling: false,
            precompile: Precompile::default(),
            unmade: None,
            memory: None,
            generated: false,
        }
    }

    /// Measures the card's memory for a game of `config` (PLAY).
    fn watch_memory(&mut self, config: &Config) {
        self.memory = self.play.then(|| video_memory::Watch::new(config));
    }

    /// The game's figures of its card's memory at `now`: true when the record took the measure (to save and tell).
    fn memory(&mut self, figures: (u64, u64), now: Instant, unix: u64) -> bool {
        let measured = self.memory.as_mut().and_then(|watch| watch.take(figures, now, unix));
        self.record_memory(measured)
    }

    /// Puts a measure in the record, with the card and driver it was made on.
    fn record_memory(&mut self, measured: Option<video_memory::VideoMemory>) -> bool {
        let (Some(mut measured), Some((_, record))) = (measured, self.record.as_mut()) else { return false };
        if let Some(identity) = &self.identity {
            measured.gpu = identity.gpu.clone().unwrap_or_default();
            measured.driver = identity.driver.clone().unwrap_or_default();
        }
        record.video_memory = Some(measured);
        true
    }

    /// Reads this exe, card, driver and cache folder with `read` (`stats::Identity::of`: it hashes the exe) for a run of
    /// `config` with a record to mark made: PLAY and Prepare shaders. The folder is the one the run uses
    /// ([`run_cache_dir`]). `start` and the tests both set the identity here.
    fn read_identity(&mut self, config: &Config, read: impl FnOnce(&Path, &Path) -> stats::Identity) {
        if self.record.is_some() {
            self.identity = Some(read(&config.paths.leonida_exe, &run_cache_dir(config)));
        }
    }

    /// Takes in a line of leonida.exe, seen at `now`, in a run shown by `status`: how it ends the precompile
    /// ([`Precompile::ends`]) is what marks the record made, takes in what a first start held of its precompile
    /// ([`stats::Stats::ended`]) and starts the play time. Gives the status message
    /// ([`line_status`], which sets `status`'s done and total; None when the line changes nothing) and whether the
    /// record changed (to save and tell).
    fn line(&mut self, status: &mut Status, now: Instant, text: &str) -> (Option<String>, bool) {
        if self.play && let Some(said) = native_engine::said(text) {
            return (self.native_line(status, now, said), false);
        }
        let end = self.precompile.ends(status.kind, text);
        let ended = end != End::No;
        let changed = self.record.as_mut().is_some_and(|(_, record)| {
            let marked = note_prepared(record, self.identity.as_ref(), end == End::Made, text);
            let Some(run) = self.run.as_mut() else { return marked };
            // What a first start's precompile says (its counts, its check, its full precompile) reaches the record
            // only when its list is made: held from the note that starts it; a note that starts none holds nothing.
            match precompile_note(text) {
                Some(true) => run.until_made(),
                Some(false) => run.release(),
                None => {}
            }
            let applied = stats::parse(text).is_some_and(|event| record.apply(run, event, stats::now()));
            let held = ended && record.ended(run, end == End::Made, stats::now());
            marked || applied || held
        });
        if !self.play_began {
            // A first start's note that starts a precompile, or the precompile's known line with pipelines to make.
            if precompile_note(text) == Some(true) || precompile_start(text).is_some_and(|to_make| to_make > 0) {
                self.precompiling = true;
            }
            if ended {
                self.play_began = true;
                self.precompiling = false;
                self.play_from = now;
            }
        }
        if let Some(how) = unmade(text) {
            self.unmade = Some(how);
            status.unmade_why = unmade_why(text).map(str::to_owned);
        }
        if self.play && let Some(none) = generated_none(text) {
            self.generated |= !none;
            status.generated_none = none && !self.generated;
        }
        (line_status(status, ended, text), changed)
    }

    /// Takes in what leonida.exe says of the native engine. Its preparation is not the usual engine's: the record of the
    /// pipelines stays as it is.
    fn native_line(&mut self, status: &mut Status, now: Instant, said: native_engine::Said) -> Option<String> {
        use native_engine::Said;
        match said {
            Said::Asked => self.precompiling = true,
            Said::Prepares => {
                (status.done, status.total) = (None, None);
                return Some("@shaders 0".into());
            }
            Said::Begins => {
                status.native = true;
                (self.play_began, self.precompiling, self.play_from) = (true, false, now);
                (status.done, status.total) = (None, None);
                return Some(String::new());
            }
            Said::Ended { .. } => status.native = true,
            Said::Unused(why) => {
                self.precompiling = false;
                status.native_unused = Some(why);
                (status.done, status.total) = (None, None);
                // (Sent now: the reason is worth knowing while the other engine starts.)
                return Some(status.message.clone());
            }
        }
        None
    }

    /// The game's start or end (`start`) at Unix time `now`, into the record: PLAY only (a Prepare shaders run starts
    /// no game). True when it was taken (to save and tell).
    fn time(&mut self, start: bool, now: u64) -> bool {
        if !start {
            let measured = self.memory.take().and_then(|watch| watch.end());
            self.record_memory(measured);
        }
        let Some((_, record)) = self.record.as_mut().filter(|_| self.play) else { return false };
        if start {
            record.last_start_at = Some(now);
        } else {
            record.last_stop_at = Some(now);
        }
        true
    }

    /// PLAY only (the game ran): the seconds played at `now`, the run's end, counted from the end of its first
    /// precompile (or from the start when it had none). None when a precompile started and never ended: the run was
    /// stopped or crashed before the game played.
    fn played_secs(&self, now: Instant) -> Option<u64> {
        (self.play && !self.precompiling).then(|| now.duration_since(self.play_from).as_secs())
    }
}

impl Output {
    /// The native engine says when its game begins, and nothing while it goes on: once a minute the count of who plays hears of it from here. (It sends
    /// every hour, and nothing for a player who does not want to be counted.)
    fn still_plays(&mut self, now: Instant) {
        const EVERY: Duration = Duration::from_secs(60);
        let due = self.beat.is_none_or(|at| now.duration_since(at) >= EVERY);
        if due
            && self.status.kind == Kind::Play
            && self.status.native
            && let Some((base, _)) = &self.taken.record
        {
            self.beat = Some(now);
            live_count::playing(base);
        }
    }

    fn message(&mut self, message: impl Into<String>) {
        self.status.message = message.into();
        let _ = self.app.emit("process-status", &self.status);
    }

    /// For the Console alone: what is written down goes into a report.
    fn shows(&self, text: String) {
        let _ = self.app.emit("process-log", [Line { source: "launcher", text }]);
    }

    fn lines(&mut self, lines: &[Line]) {
        for line in lines {
            let _ = writeln!(self.log, "[{}] {}", line.source, line.text);
        }
        let _ = self.app.emit("process-log", lines);
    }

    /// Takes a line of leonida.exe in ([`Taken::line`]): saves the record and tells the interface when it changed, and
    /// gives the line's status message.
    fn take(&mut self, text: &str) -> Option<String> {
        let (message, mut changed) = self.taken.line(&mut self.status, Instant::now(), text);
        if self.status.kind == Kind::Play
            && native_engine::said(text) == Some(native_engine::Said::Begins)
        {
            #[cfg(target_os = "macos")]
            crate::mac::hand_over();
            if let Some((base, _)) = &self.taken.record {
                live_count::playing(base);
            }
        }
        // The game says its card's memory every few seconds once it draws: it is running.
        if self.status.kind == Kind::Play
            && let Some(figures) = video_memory::parse(text)
        {
            changed |= self.taken.memory(figures, Instant::now(), stats::now());
            if let Some((base, _)) = &self.taken.record {
                live_count::playing(base);
            }
        }
        if changed {
            self.save_record();
        }
        message
    }

    /// The game's start or end (PLAY only, [`Taken::time`]), as Unix time.
    fn record_time(&mut self, start: bool) {
        if self.taken.time(start, stats::now()) {
            self.save_record();
        }
    }

    /// Saves the record and tells the interface.
    fn save_record(&self) {
        if let Some((base, record)) = &self.taken.record {
            let _ = stats::save(base, record);
            let _ = self.app.emit("launcher-stats", record);
        }
    }

    fn note(&mut self, text: impl Into<String>) {
        self.lines(&[Line {
            source: "launcher",
            text: text.into(),
        }]);
    }
}

impl Runner {
    pub fn busy(&self) -> bool {
        self.active.lock().unwrap().kind.is_some()
    }

    /// How the last run crashed, while no other has started.
    pub fn crash(&self) -> Option<Crash> {
        self.crash.lock().unwrap().clone()
    }

    pub fn stop(&self) -> Result<()> {
        let active = &mut *self.active.lock().unwrap();
        if active.kind.is_some() {
            active.cancelled = true;
            // (Asked once: a second stop leaves the game the time the first one gave it.)
            if active.asked.is_none()
                && let Some(child) = active.child.as_mut()
                && child.try_wait()?.is_none()
            {
                if active.kind == Some(Kind::Play)
                    && let Some(within) = closing::ask(child.id(), active.family.as_ref())
                {
                    active.asked = Some(Asked { at: Instant::now(), within });
                    return Ok(());
                }
                if let Some(family) = &active.family {
                    family.end();
                }
                #[cfg(not(windows))]
                if !active.askers.is_empty() {
                    closing::ask_through(std::mem::take(&mut active.askers), Arc::clone(&active.nobody));
                    let within =
                        if active.asks_native { closing::LINUX_NATIVE_CLOSES_WITHIN } else { closing::LINUX_CLOSES_WITHIN };
                    active.asked = Some(Asked { at: Instant::now(), within });
                    return Ok(());
                }
                end_child(child)?;
            }
        }
        Ok(())
    }

    /// [`Runner::stop`] for the launcher's own end: a game that was asked to close is waited for, and does not go on alone.
    pub fn stop_and_wait(&self) {
        let _ = self.stop();
        loop {
            let mut active = self.active.lock().unwrap();
            let ended = active.child.as_mut().is_none_or(|child| !matches!(child.try_wait(), Ok(None)));
            if ended || active.asked.is_none() || !matches!(active.end_if_late(Instant::now()), Ok(None)) {
                return;
            }
            drop(active);
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn start(
        &self,
        app: AppHandle,
        base: &Path,
        config: Config,
        kind: Kind,
        changes: Values,
        diagnostic: bool,
    ) -> Result<()> {
        let mut active = self.active.lock().unwrap();
        ensure!(active.kind.is_none(), "An operation is already running");
        config.validate()?;
        let root = runtime_dir(&config.paths.leonida_exe)?;
        let mut first = prepare_command(&config, &root, kind)?;
        let diagnostic = diagnostic && kind == Kind::Play;
        // The game folder is checked against the manifest's sizes first (Mandy's LAUNCHER-FILE-CHECK): one without the
        // game in it starts nothing, and PLAY notes what else differs. A folder that lacks a file may stop at the title's
        // own breakpoint while loading, and the log then says why; one from another packaging, whose sizes differ, starts.
        let files_note = (kind != Kind::Profile)
            .then(|| crate::diagnostics::play_gate(&config.paths.game_dir, &config.launch.advanced))
            .transpose()?
            .filter(|_| kind == Kind::Play);
        if diagnostic {
            // Mandy's "Run in diagnostic mode": the whole crash tracing (device-removed data: on a device removal
            // the log names the command each list stopped at and the faulting address), over the advanced options.
            first.env("LEONIDA_D3D12_DRED", "1");
        }
        if kind == Kind::Play {
            settings::save(&config.paths.data_dir, &changes)?;
        }
        let logs = base.join("logs");
        fs::create_dir_all(&logs)?;
        let output_logs = logs.clone();
        let log = open_launcher_log(&logs)?;
        let mut output = Output {
            app,
            log,
            status: Status {
                kind,
                active: true,
                message: String::new(),
                done: None,
                total: None,
                share: None,
                failed: false,
                diagnostic,
                reason: None,
                played_secs: None,
                mods: Vec::new(),
                mod_at_fault: None,
                short_file: None,
                damaged_file: None,
                reportable: false,
                said: None,
                unmade_why: None,
                removed: None,
                raised_clocks: None,
                nvidia_compiler: false,
                smooth_motion: false,
                driver: None,
                generated_none: false,
                native: false,
                native_unused: None,
            },
            taken: Taken::new(kind, base, Instant::now()),
            beat: None,
        };
        *active = Active { kind: Some(kind), ..Active::default() };
        drop(active);
        // What the Recovery section goes by once the game ends; nothing for a game without mods.
        let without_mods = first.get_envs().any(|(name, value)| name == NO_MODS && value.is_some_and(|value| value == "1"));
        let mods_dir = (kind == Kind::Play && !without_mods).then(|| crate::mods::mods_dir(&root));
        let mods_on = mods_dir.as_deref().map(crate::mods::recovery::on_now).unwrap_or_default();
        let unlocker = config::data_dir(&config.paths.data_dir).is_ok_and(|data| unlocker_on(&first, &settings::load_menu(&data)));
        let runner = self.clone();
        let base_dir = base.to_owned();
        *self.crash.lock().unwrap() = None;
        output.message(format!("Starting {}", kind.label()));
        output.record_time(true);
        thread::spawn(move || {
            output.note(format!(
                "{} • {}",
                kind.label(),
                config.paths.leonida_exe.display()
            ));
            if let Some(note) = files_note {
                output.note(note);
            }
            if diagnostic {
                output.note("Diagnostic mode: device-removed data on (LEONIDA_D3D12_DRED=1) for this start only; the logs folder opens when the game ends.");
            }
            output
                .taken
                .read_identity(&config, stats::Identity::of);
            output.taken.watch_memory(&config);
            let crashes = native_engine::crashes_written(&config);
            let before = native_engine::log_before(&config);
            let mut result = runner.run(first, &config, &root, &base_dir, diagnostic, &mut output);
            if let Ok(report) = &mut result {
                report.unlocker = unlocker;
            }
            if output.status.native {
                // leonida.exe hands on a few lines of it alone: the Console and a report have the rest from here.
                const FIRST: usize = 150;
                const LINES: usize = 400;
                let end = native_engine::log_ends_since(&config, &before, FIRST, LINES);
                output.lines(&end.into_iter().map(|text| Line { source: "native", text }).collect::<Vec<_>>());
                #[cfg(target_os = "macos")]
                if let Some((made, shown)) = native_engine::last_pictures(&config)
                    && let Some((_, record)) = &mut output.taken.record
                {
                    record.last_pictures = Some([made, shown]);
                    output.save_record();
                }
                if let Ok(report) = &mut result {
                    report.memory_damaged = native_engine::memory_damaged(&config, &before);
                    report.damaged_file = native_engine::damaged_file(&config, &before);
                    report.mods.extend(native_engine::last_mods(&config, &before).into_iter().take(5).map(|name| name.chars().take(40).collect::<String>()));
                    // (Where Windows' own code, or a driver, was called from: the game's place is in the calls.)
                    if report.native.is_some() {
                        match native_engine::last_crash(&config, crashes, report.fault.first().map(String::as_str), report.code()) {
                            Some(Ok(crash)) => output.lines(&report.takes(crash)),
                            Some(Err(another)) => output.note(another),
                            None => {}
                        }
                    }
                }
            }
            let mut active = runner.active.lock().unwrap();
            output.status.active = false;
            let crash = result.as_ref().ok().filter(|_| !active.cancelled).and_then(|report| report.crash(kind));
            output.status.reportable = crash.is_some();
            *runner.crash.lock().unwrap() = crash;
            // (The game ended: its mods' files are looked at now, not while it played.)
            let ended = result.as_ref().ok().filter(|report| !active.cancelled && asks_the_calls(kind, report));
            let at_fault = ended.and_then(|report| {
                let mods = crate::mods::mods_dir(config.paths.leonida_exe.parent()?);
                mod_at_fault(report.last_calls(), &report.mods, &mods)
            });
            let rivatuner = ended.is_some_and(|report| rivatuner_among(report.last_calls()));
            let words = result.as_ref().ok().filter(|_| !active.cancelled && at_fault.is_none() && !rivatuner).and_then(RunReport::words);
            let mut message = run_end(
                kind,
                active.cancelled,
                result,
                output.taken.unmade,
                &mut output.status,
                &root,
                &config.paths.data_dir,
            );
            output.status.played_secs = output.taken.played_secs(Instant::now());
            // (A PC that cannot run the game at all says nothing of its mods.)
            let of_the_pc = matches!(output.status.reason, Some(CrashReason::UnsupportedGpu | CrashReason::OldProcessor));
            if let Some(dir) = mods_dir.filter(|_| !active.cancelled && !of_the_pc) {
                crate::mods::recovery::ended(&base_dir, &dir, &mods_on, output.status.failed, output.status.played_secs);
            }
            if let Some(name) = &at_fault {
                // The general advice (the pagefile, frame generation) is not for a mod's crash.
                message = at_fault_note(name);
            } else if rivatuner {
                message = RIVATUNER_NOTE.to_owned();
            } else if output.status.smooth_motion {
                message = SMOOTH_MOTION_NOTE.to_owned();
            }
            output.note(&message);
            if let Some(words) = words {
                output.shows(words);
            }
            if let Some(note) = mods_note(&output.status.mods).filter(|_| at_fault.is_none()) {
                output.note(&note);
            }
            output.status.mod_at_fault = at_fault;
            output.status.short_file = output.status.reportable.then(|| crate::diagnostics::cut_short(&config.paths.game_dir, &config.launch.advanced)).flatten().filter(|_| kind == Kind::Play);
            output.record_time(false);
            output.message(message);
            *active = Active::default();
            drop(active);
            if diagnostic {
                let logs = output_logs.clone();
                if let Err(error) = crate::diagnostics::reveal(&logs) {
                    eprintln!("could not open {}: {error:#}", logs.display());
                }
            }
        });
        Ok(())
    }

    fn run(
        &self,
        mut first: Command,
        config: &Config,
        root: &Path,
        base: &Path,
        diagnostic: bool,
        output: &mut Output,
    ) -> Result<RunReport> {
        #[cfg(windows)]
        let _ = (base, diagnostic);
        let kind = output.status.kind;
        match kind {
            Kind::Play => {
                #[cfg(windows)]
                {
                    if crate::pcsetup::ensure_gpu_preference(&config.paths.leonida_exe) {
                        output.note("leonida.exe now runs on the High performance GPU (Windows graphics preference).");
                    }
                    ensure_nvprofile(&config.paths.leonida_exe, root, output);
                }
            }
            Kind::Shaders => {
                // The real precompile: the game's shaders translated and every pipeline of the shipped list made,
                // as PLAY does before the title (`run` calls the same step). An older build without it falls back
                // below.
                shader_args(&mut first, config);
            }
            Kind::Profile => {
                #[cfg(target_os = "linux")]
                anyhow::bail!("NVIDIA shader profile is managed automatically on Linux.");
                #[cfg(target_os = "macos")]
                anyhow::bail!("A Mac has no NVIDIA card.");
                #[cfg(windows)]
                first.args([NV_PROFILE, "--check"]);
            }
        };
        #[cfg(target_os = "linux")]
        {
            let runner = crate::proton_setup::ensure_ready(
                config,
                base,
                &mut |step| output.message(step.message),
                &|| self.active.lock().unwrap().cancelled,
            )?;
            output.note(format!("Linux: {}", runner.label));
        }
        #[cfg(target_os = "macos")]
        {
            crate::mac_parts::ensure_rosetta()?;
            crate::mac_parts::ensure_ready(&mut |step| output.message(step))?;
        }
        #[cfg(not(windows))]
        let mut first = wrap_prepared(&first, config, base, root, &[], diagnostic)?;
        #[cfg(not(windows))]
        first.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(not(windows))]
        if kind == Kind::Play {
            let mut active = self.active.lock().unwrap();
            active.asks_native = native_engine::chosen(config);
            active.askers = closing::askers(config, base, root, native_engine::chosen(config));
        }
        let report = self.execute(first, output)?;
        #[cfg(windows)]
        if kind == Kind::Profile
            && report.exit.code() == Some(1)
            && !self.active.lock().unwrap().cancelled
        {
            output.message("Raising NVIDIA's shader heap (Windows asks)…");
            if run_nvprofile_elevated(&config.paths.leonida_exe, root, nv_heap_mb()) == Some(0) {
                let mut recheck = prepare_command(config, root, kind)?;
                recheck.args([NV_PROFILE, "--check"]);
                return self.execute(recheck, output);
            }
        }
        if kind == Kind::Shaders
            && !report.exit.success()
            && report.unknown_prepare
            && !self.active.lock().unwrap().cancelled
        {
            output.status.done = None;
            output.status.total = None;
            output.message("Translating shaders in compatibility mode");
            output.note("This LEONIDA build uses translate --pipelines. Compatibility mode reports shader and pipeline results, and may leave the gameplay cache unchanged.");
            let mut fallback = prepare_command(config, root, kind)?;
            fallback
                .arg("translate")
                .arg(&config.paths.game_dir)
                .arg("--pipelines");
            #[cfg(not(windows))]
            let mut fallback = wrap_prepared(&fallback, config, base, root, &[], diagnostic)?;
            #[cfg(not(windows))]
            fallback.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut report = self.execute(fallback, output)?;
            report.compatibility_mode = true;
            return Ok(report);
        }
        Ok(report)
    }

    fn execute(&self, mut command: Command, output: &mut Output) -> Result<RunReport> {
        let mut active = self.active.lock().unwrap();
        ensure!(!active.cancelled, "Operation canceled");
        let mut child = command.spawn().context("Starting leonida.exe")?;
        active.family = native_engine::is_asked(&command).then(|| closing::Family::of(&child)).flatten();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        active.child = Some(child);
        drop(active);
        let mut playtime = output
            .taken
            .record
            .as_ref()
            .and_then(|(base, _)| playtime::Session::start(base, output.status.kind, Instant::now()));

        if output.status.kind == Kind::Play {
            output.message("Game running");
        } else if output.status.kind == Kind::Profile {
            output.message("Applying NVIDIA shader profile");
        } else if !output.status.message.starts_with("Translating") {
            output.message("Preparing shaders");
        }
        let (send, receive) = mpsc::channel();
        let error_send = send.clone();
        thread::spawn(move || read_lines(stdout, "stdout", send));
        thread::spawn(move || read_lines(stderr, "stderr", error_send));
        let mut unknown_prepare = false;
        let mut panic: Option<String> = None;
        let mut panic_said: Option<String> = None;
        let mut fault: Vec<String> = Vec::new();
        let mut frames: Vec<String> = Vec::new();
        let mut chance: Option<(String, Vec<String>)> = None;
        // The first line on a lost card, then the one right after it.
        let mut card: Option<(String, Option<String>)> = None;
        let mut raised_clocks: Option<String> = None;
        let mut memory_refused = false;
        let mut error: Option<String> = None;
        let mut causes: Option<Vec<String>> = None;
        let mut mods: Vec<String> = Vec::new();
        let mut native: Option<Option<i32>> = None;
        let mut exit = None;
        let mut disconnected = false;
        let mut exited_at = None;
        #[cfg(target_os = "linux")]
        let mut saw_radv_warning = false;
        while exit.is_none() || !disconnected {
            let mut lines = Vec::new();
            match receive.recv_timeout(Duration::from_millis(60)) {
                Ok(line) => lines.push(line),
                Err(mpsc::RecvTimeoutError::Disconnected) => disconnected = true,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            for _ in 0..255 {
                match receive.try_recv() {
                    Ok(line) => lines.push(line),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
            if exit.is_none() {
                output.still_plays(Instant::now());
            }
            let mut update = None;
            for line in &lines {
                if let Some(message) = output.take(&line.text) {
                    update = Some(message);
                }
                if let Some(native_engine::Said::Ended { code, why }) = native_engine::said(&line.text) {
                    native = Some(code);
                    match why.as_deref().and_then(|why| native_engine::fault(code, why)) {
                        Some(at) => fault.push(at),
                        None => error = why.map(|why| format!("Error: {why}")),
                    }
                }
                let lower = line.text.to_ascii_lowercase();
                if panic.is_none() {
                    panic = lower.find("panicked at ").map(|at| line.text[at..].trim().to_owned());
                } else if panic_said.is_none() && line.source == "stderr" && !lower.trim().is_empty() && !lower.starts_with("note: ") {
                    panic_said = Some(line.text.trim().to_owned());
                }
                if lower.starts_with("error: ") {
                    (error, causes) = (Some(line.text.trim().to_owned()), None);
                } else if error.is_some() && line.source == "stderr" {
                    take_cause(&mut causes, &line.text);
                }
                if (fault.is_empty() && lower.contains("leonida: unhandled exception"))
                    || (!fault.is_empty() && fault.len() < 4 && lower.trim_start().starts_with("title said:"))
                {
                    fault.push(line.text.trim().trim_start_matches("leonida: ").to_owned());
                }
                if line.source == "stderr" {
                    match &mut card {
                        None if device_removed::is_failure(&line.text) => card = Some((line.text.clone(), None)),
                        Some((_, next @ None)) => *next = Some(line.text.clone()),
                        _ => {}
                    }
                }
                // (pager.rs)
                memory_refused |= lower.contains("streamed memory: the host refused to commit pages");
                if lower.contains("card clocks ") {
                    raised_clocks = device_removed::raised_clocks(&line.text);
                }
                if let Some(code) = first_chance(&lower) {
                    chance = Some((code.to_owned(), Vec::new()));
                }
                if lower.trim_start().starts_with('#') {
                    let calls = if fault.is_empty() { chance.as_mut().map(|(_, calls)| calls) } else { Some(&mut frames) };
                    if let Some(calls) = calls.filter(|calls| calls.len() < 40) {
                        calls.push(line.text.trim().to_owned());
                    }
                }
                if let Some(name) = loaded_mod(&line.text)
                    && mods.len() < 6
                    && !mods.iter().any(|m| m == name)
                {
                    // Five names, then that there are more.
                    mods.push(if mods.len() < 5 { name.chars().take(40).collect() } else { "…".to_owned() });
                }
                unknown_prepare |= unknown_prepare_line(&lower);
            }
            // The progress lines feed the bar only, never the Output panel (one per pipeline: tens of thousands).
            lines.retain(|line| {
                if precompile_progress(&line.text).is_some() {
                    return false;
                }
                #[cfg(target_os = "linux")]
                if line.source == "stderr" && line.text.contains("radv is not a conformant Vulkan implementation") {
                    if saw_radv_warning {
                        return false;
                    }
                    saw_radv_warning = true;
                }
                true
            });
            if !lines.is_empty() {
                output.lines(&lines);
            }
            if let Some(message) = update {
                output.message(message);
            }
            if exit.is_none() {
                if let Some(within) = self.active.lock().unwrap().end_if_late(Instant::now())? {
                    output.note(format!(
                        "The game was asked to close, did not within {} seconds, and was ended.",
                        within.as_secs()
                    ));
                }
                let polled =
                    self.active.lock().unwrap().child.as_mut().unwrap().try_wait().map_err(anyhow::Error::from);
                // Before the pipes are drained, or an error returned.
                if let Some(session) = &mut playtime {
                    let now = Instant::now();
                    if output.taken.precompiling {
                        session.preparing(now);
                    }
                    if session.observe(now, &polled) {
                        let _ = output.app.emit("playtime-changed", ());
                    }
                }
                exit = polled?;
                if exit.is_some() {
                    exited_at = Some(Instant::now());
                    if output.status.kind == Kind::Play
                        && let Some((base, _)) = &output.taken.record
                    {
                        live_count::ended(base);
                    }
                }
            }
            if exited_at.is_some_and(|time| time.elapsed() > Duration::from_secs(1)) {
                break;
            }
            if disconnected && exit.is_none() {
                thread::sleep(Duration::from_millis(60));
            }
        }
        let ended = self.active.lock().unwrap().child.take();
        // A fast fail goes past the game's own handlers: only Windows saw where.
        #[cfg(windows)]
        if panic.is_none()
            && fault.is_empty()
            && exit.and_then(|exit| exit.code()).is_some_and(|code| code as u32 == crate::windows_log::FAST_FAIL)
            && let Some(said) = ended.as_ref().and_then(|child| crate::windows_log::fast_fail(child.id()))
        {
            output.note(said.clone());
            fault.push(said);
        }
        drop(ended);
        Ok(RunReport {
            exit: exit.unwrap(),
            unknown_prepare,
            compatibility_mode: false,
            panic,
            panic_said,
            fault,
            chance,
            frames,
            words: Vec::new(),
            card_lost: card.is_some(),
            memory_refused,
            memory_damaged: false,
            damaged_file: None,
            unlocker: false,
            removed: card.and_then(|(line, next)| device_removed::reason(&line, next.as_deref())),
            raised_clocks,
            error,
            causes: causes.unwrap_or_default(),
            mods,
            vendor: output.taken.identity.as_ref().and_then(|now| now.card).map(|card| card.vendor),
            native,
        })
    }
}

/// Takes a line said after an `Error: …`: under `Caused by:`, each indented line is a cause (`    0: …`, or without the
/// number when there is one), until another line.
fn take_cause(causes: &mut Option<Vec<String>>, line: &str) {
    match causes {
        None if line.trim_end() == "Caused by:" => *causes = Some(Vec::new()),
        Some(said) if line.starts_with("    ") && !line.trim().is_empty() && said.len() < 4 => {
            let line = line.trim();
            let bare = line.split_once(": ").filter(|(n, _)| n.bytes().all(|b| b.is_ascii_digit())).map_or(line, |(_, rest)| rest);
            said.push(bare.to_owned());
        }
        _ => {}
    }
}

/// What the game gave up with, when it ended by itself: its last `Error: …` with its causes. A crash's code says more
/// than a line from before it, so then there is none.
fn last_words(report: &RunReport) -> Option<String> {
    const MOST: usize = 700;
    // Proton keeps the last eight bits of Windows' code: a crash's is no longer negative, and only the two codes the
    // game gives up with are known for no crash.
    let crash_code = |code: i32| if cfg!(windows) { code < 0 } else { !matches!(code, 1 | 78) };
    let crashed = report.panic.is_some() || !report.fault.is_empty() || report.exit.code().is_none_or(crash_code);
    let error = report.error.as_deref().filter(|_| !crashed)?;
    let error = error.get("error: ".len()..)?.trim();
    if error.is_empty() {
        return None;
    }
    let said = std::iter::once(error).chain(report.causes.iter().map(String::as_str)).collect::<Vec<_>>().join(": ");
    Some(if said.chars().count() > MOST { said.chars().take(MOST).chain(['…']).collect() } else { said })
}

fn read_recent_crash_tail(root: &Path, data_dir: &Path) -> String {
    let mut candidates = Vec::new();
    if !data_dir.as_os_str().is_empty() {
        candidates.push(data_dir.join("7952987A").join("crashes.log"));
    }
    if let Ok(default_dir) = config::data_dir(root) {
        candidates.push(default_dir.join("7952987A").join("crashes.log"));
    }
    let Some(path) = candidates.into_iter().find(|p| p.is_file()) else {
        return String::new();
    };
    let Ok(meta) = fs::metadata(&path) else {
        return String::new();
    };
    if let Ok(modified) = meta.modified()
        && modified.elapsed().is_ok_and(|age| age > Duration::from_secs(120))
    {
        return String::new();
    }
    let Ok(text) = fs::read_to_string(&path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(24);
    lines[start..].join("\n")
}

/// The game ended itself where one of its pools has no room, after Windows had refused it memory.
fn no_memory_left(report: &RunReport) -> bool {
    report.memory_refused
        && report.panic.is_none()
        && report.code() == Some(0x8000_0003_u32 as i32)
        && report.fault.iter().any(|line| line.to_ascii_lowercase().contains("+0x2219650"))
}

/// A crash of a run in which memory did not keep what was read into it: whatever it crashed in, that comes first. (Not where the end has a
/// reason of its own, as a card that cannot run the game.)
fn by_damaged_memory(report: &RunReport) -> bool {
    use CrashReason::*;
    report.memory_damaged && matches!(crash_reason(report.code(), report.panic.is_some()), AccessViolation | DeviceLost | CppException | FailFast | Other)
}

/// The game's file to name after a run in which one was damaged on the drive, whatever it ended on: the game can neither play nor load without what
/// was in it, so this goes before any other advice. (Not where this PC cannot run the game at all, nor where Windows gave no memory: the engine calls a
/// file damaged as well that it had no memory to unpack.)
fn by_damaged_file(report: &RunReport) -> Option<&str> {
    let runs = !matches!(crash_reason(report.code(), report.panic.is_some()), CrashReason::UnsupportedGpu | CrashReason::OldProcessor);
    report.damaged_file.as_deref().filter(|_| runs && !no_memory_left(report))
}

/// (`play.notice.damaged_file` in the interface.)
fn damaged_file_note(file: &str) -> String {
    format!("A file of the game is damaged: {file}. Open PC Setup and press \"Check all files\": it shows every file that is not as it should be. Copy those again from your Xbox, then play again.")
}

const DAMAGED_MEMORY: &str = "Part of the game's files was damaged in this PC's memory, while it is fine on the drive. That is a sign of a processor or memory that is not stable, and the game can then close at any moment. Update the PC's BIOS, remove any overclock (XMP or EXPO too), and test the memory.";

/// The game's pools are filled by memory that has to come from the system: where it gives none, they are not to blame.
#[cfg(not(target_os = "linux"))]
const NO_MEMORY_LEFT: &str = "Windows had no memory left to give (0x80000003): the pagefile is off or too small. Open PC Setup and press \"Set to System managed\" at Windows pagefile, restart Windows, and close other programs before you play.";
#[cfg(target_os = "linux")]
const NO_MEMORY_LEFT: &str = "The system had no memory left to give (0x80000003). Check Swap in PC Setup, and close other apps before you play.";

fn diagnose_exit(kind: Kind, report: &RunReport, root: &Path, data_dir: &Path) -> String {
    if let Some(file) = by_damaged_file(report) {
        return damaged_file_note(file);
    }
    if let Some(panic) = &report.panic {
        return diagnose_panic(kind, report.code(), panic);
    }
    if let Some(said) = last_words(report) {
        return format!("{} ended: {said}", kind.label());
    }
    // (That file is the usual engine's: what its last game said is nothing of this one's.)
    let mut tail = if report.native.is_some() { String::new() } else { read_recent_crash_tail(root, data_dir) };
    for line in &report.fault {
        tail.push('\n');
        tail.push_str(line);
    }
    // (Compile only prepares the usual engine's shaders: no help to a game of the native one.)
    if report.native.is_some() && crash_reason(report.code(), false) == CrashReason::NotResponding {
        return NATIVE_NOT_RESPONDING.into();
    }
    if no_memory_left(report) {
        return NO_MEMORY_LEFT.into();
    }
    if by_damaged_memory(report) {
        return DAMAGED_MEMORY.into();
    }
    let mut said = if report.native.is_some() && report.code() == Some(CPP_EXCEPTION) {
        // (What it said names the cause at times. The advice is chosen by it, and is all that is written down.)
        diagnose_cpp_exception(kind, &tail, &format!("{tail}\n{}", report.words.join("\n")), report.vendor, names_unlocker(report))
    } else {
        diagnose_exit_code(kind, report.code(), &tail, report.vendor, names_unlocker(report))
    };
    if report.removed.as_deref().is_some_and(|why| why.contains("0x887A002B")) && crash_reason(report.code(), false) == CrashReason::DeviceLost {
        said = LOST_DENIED.into();
    }
    // (The message of a fast fail names no place of its own.)
    if crash_reason(report.code(), false) == CrashReason::FailFast
        && let Some((at, _)) = report.fault.first().and_then(|line| line.split_once(" at ")?.1.split_once(' '))
    {
        said.push_str(&format!(" It ended in {at}."));
    }
    if let Some(clocks) = report.raised_clocks.as_ref().filter(|_| crash_reason(report.code(), false) == CrashReason::DeviceLost) {
        said.push_str(&format!(" The card is overclocked ({clocks}, core and memory): set it back to 0 before anything else."));
    }
    said
}

/// Whether MFG Unlocker is on in a game that `command` starts: what PLAY says of it, and where it says nothing the choice in the game's own menu, which
/// stands then ([`mfg_off_said`]). The path of its file is an "on" too.
fn unlocker_on(command: &Command, menu: &Values) -> bool {
    let on = |value: &str| !matches!(value.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "off" | "no");
    match command.get_envs().find(|(name, _)| *name == "LEONIDA_MFG_UNLOCKER") {
        Some((_, value)) => value.is_some_and(|value| on(&value.to_string_lossy())),
        None => menu.get("mfg_unlocker").is_some_and(|value| on(value)),
    }
}

/// Whether the advice on a crash may name MFG Unlocker: it was on, and the card is not an AMD or an Intel one, for which it does nothing.
fn names_unlocker(report: &RunReport) -> bool {
    report.unlocker && !matches!(report.vendor, Some(0x1002 | 0x8086))
}

/// What to try after the card was lost. Every maker's driver comes from the same two places on Linux, and the shader
/// memory PC Setup raises for NVIDIA is Windows' registry.
#[cfg(target_os = "linux")]
fn lost_card_advice(_vendor: Option<u32>) -> &'static str {
    "Update your NVIDIA driver or Mesa, and Proton. On an 8 GB card, use Series S and close browsers and overlays. Send a report if it keeps happening."
}

/// What to try after the card was lost, for its maker: what is said of one card is wrong for another.
#[cfg(not(target_os = "linux"))]
fn lost_card_advice(vendor: Option<u32>) -> &'static str {
    match vendor {
        Some(0x10de) => "Raise the NVIDIA shader memory in PC Setup (PLAY asks for it once). On an 8 GB card, use Series S and close browsers and overlays.",
        Some(0x1002) => "Update the Radeon driver first. AMD cards are still being worked on: send a report if it keeps happening.",
        Some(0x8086) => "Update the Intel Arc driver first. Arc cards are still being worked on: send a report if it keeps happening.",
        _ => "Update the graphics driver first, and close browsers and overlays.",
    }
}

/// The name in the game's line `Mod <name> loaded (<path>).`.
fn loaded_mod(line: &str) -> Option<&str> {
    let (name, _) = line.trim().strip_prefix("Mod ")?.split_once(" loaded (")?;
    (!name.is_empty()).then_some(name)
}

/// The Console's line on a stopped game that had mods in it: a mod is code in the game's own process, and its crash
/// looks like the game's or the driver's. The interface words its own from [`Status::mods`].
fn mods_note(mods: &[String]) -> Option<String> {
    (!mods.is_empty())
        .then(|| format!("Mods were loaded ({}): try once without them first, a mod can cause this.", mods.join(", ")))
}

/// The code in the game's line `leonida: first-chance exception <code> at <place> …`, `line` being in lower case. Not in
/// the lines that only count one more at the same place: no calls come under these.
fn first_chance(line: &str) -> Option<&str> {
    let (code, rest) = line.split_once("leonida: first-chance exception ")?.1.split_once(' ')?;
    (!rest.contains(" times; only the first ")).then_some(code)
}

/// The mod whose file is among `calls` (`#3  <module>+<offset>`), the nearest to the crash first: a file of the mods
/// folder, by its name in the calls. Some mods run from a copy of their file, in a folder of their own. `loaded` are the
/// names the game gave them.
fn mod_at_fault(calls: &[String], loaded: &[String], mods: &Path) -> Option<String> {
    let modules: Vec<String> = calls
        .iter()
        .filter_map(|call| Some(call.trim_start().strip_prefix('#')?.split_once(' ')?.1.trim().rsplit_once('+')?.0.to_ascii_lowercase()))
        .collect();
    if modules.is_empty() {
        return None;
    }
    let mut found: Vec<(usize, PathBuf)> = Vec::new();
    let mut folders = vec![(mods.to_owned(), 0)];
    // (A mods folder may hold thousands of files: what is beyond is not looked at.)
    let mut left = 20_000;
    while let Some((folder, depth)) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            left -= 1;
            if left == 0 {
                folders.clear();
                break;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && depth < 4 {
                folders.push((entry.path(), depth + 1));
            } else if kind.is_file() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if let Some(at) = modules.iter().position(|module| *module == name) {
                    found.push((at, entry.path()));
                }
            }
        }
    }
    let (_, file) = found.into_iter().min()?;
    let inside = file.strip_prefix(mods).ok()?;
    let first = Path::new(inside.components().next()?.as_os_str());
    let named = |name: &str| loaded.iter().find(|mod_name| mod_name.eq_ignore_ascii_case(name)).cloned();
    let stem = |path: &Path| path.file_stem().map(|stem| stem.to_string_lossy().chars().take(40).collect::<String>());
    // Its own name when the game gave it one, else its folder's, else the file's.
    let own = stem(inside)?;
    named(&own).or_else(|| named(&first.to_string_lossy())).or_else(|| stem(first))
}

/// The Console's line on a crash with a mod's code among the calls. It may only have been on the way there: a mod can sit
/// between the game and its own functions. So it says where to begin, not that the mod is the cause.
fn at_fault_note(name: &str) -> String {
    format!("The game stopped in the middle of a call of the mod {name}: turn it off on the Mods page first, then play again.")
}

/// Whether RivaTuner's overlay was among the game's last calls. It puts itself between the game and Windows as a picture is shown.
fn rivatuner_among(calls: &[String]) -> bool {
    calls.iter().any(|call| call.to_ascii_lowercase().contains("rtsshooks"))
}

/// The Console's line then. (It may only have been on the way there, as a mod.)
const RIVATUNER_NOTE: &str = "The game stopped in the middle of a call of RivaTuner Statistics Server, the overlay that comes with MSI Afterburner: close both first, then play again.";

/// The Console's line on a card that was lost for a picture it may not write to (DXGI_ERROR_ACCESS_DENIED): told of by three players, each with a mod menu
/// and frame generation on.
const LOST_DENIED: &str = "GPU Driver Reset / Device Removed (0x887A002B, access denied): something else probably drew into the game's picture while frame generation was using it. Turn frame generation off, or play without a mod menu or an overlay.";

/// The Console's line on a crash in NVIDIA's driver with its Smooth Motion at work.
const SMOOTH_MOTION_NOTE: &str = "The game crashed in NVIDIA's driver with Smooth Motion on, the driver's own frame generation: turn Smooth Motion off in the NVIDIA App (Graphics, for Mandy and in the global settings), then play again. Mandy's frame generation can stay on.";

/// The mods to name for a failed run: PLAY's, unless the card cannot run the game at all, or a damaged file is named.
fn blamed_mods(kind: Kind, report: &RunReport) -> Vec<String> {
    if kind != Kind::Play || report.exit.code() == Some(78) || by_damaged_file(report).is_some() { Vec::new() } else { report.mods.clone() }
}

/// Whether the calls a run ended in are looked at for a mod or an overlay to name: a PLAY that failed, and of which no damaged file is named.
fn asks_the_calls(kind: Kind, report: &RunReport) -> bool {
    kind == Kind::Play && !report.exit.success() && by_damaged_file(report).is_none()
}

/// Mandy stopped on an internal error of its own (a Rust panic). Those also
/// end with 0xC0000409 (a panic on a thread that cannot unwind) or exit code
/// 101, which must not be reported as a VRAM, pagefile or GPU problem.
fn diagnose_panic(kind: Kind, code: Option<i32>, panic: &str) -> String {
    let code = code.map(|raw| format!(" ({:#010x})", raw as u32)).unwrap_or_default();
    let mut at: String = panic.chars().take(160).collect();
    if at.len() < panic.len() {
        at.push('…');
    }
    format!(
        "{} stopped on an internal Mandy error{code}: {at}. Update Mandy to the latest version; if it still happens, report it on Mandy's GitHub with your logs (Log → Open logs folder).",
        kind.label()
    )
}

/// (`unlocker`: MFG Unlocker may be named, [`names_unlocker`].)
fn diagnose_exit_code(kind: Kind, code: Option<i32>, crash_tail: &str, vendor: Option<u32>, unlocker: bool) -> String {
    let Some(raw) = code else {
        return format!("{} ended unexpectedly", kind.label());
    };
    let hex = raw as u32;
    let lower = crash_tail.to_ascii_lowercase();
    match hex {
        0xC000_0005 if kind == Kind::Shaders => {
            #[cfg(target_os = "linux")]
            {
                "Shader preparation crashed (0xC0000005). Click Prepare Shaders again: finished shaders are kept, so it continues where it stopped. If it keeps crashing, verify Linux swap and vm.max_map_count in PC Setup, update Mesa/NVIDIA drivers, and close other heavy apps.".into()
            }
            #[cfg(not(target_os = "linux"))]
            {
                "Shader preparation crashed (0xC0000005). Click Prepare Shaders again: finished shaders are kept, so it continues where it stopped. If it keeps crashing, update your GPU driver, set your Windows pagefile to System Managed, and close other heavy apps.".into()
            }
        }
        0xC000_0005 => {
            if lower.contains("amdxc64.dll") {
                "Crash (0xC0000005 in AMD shader compiler): Update your AMD Radeon driver, delete the cache folder, and try Series S.".into()
            } else if lower.contains("nvwgf2umx.dll") || lower.contains("nvgpucomp64.dll") || lower.contains("sl.interposer") || lower.contains("mfgunlocker") {
                let also = if unlocker { "MFG Unlocker or " } else { "" };
                format!("Crash (0xC0000005 in NVIDIA / Frame Gen driver): Try turning off {also}Frame Generation, and update your NVIDIA driver.")
            } else if lower.contains("leonida-image-") {
                #[cfg(target_os = "linux")]
                {
                    "Crash (0xC0000005 inside game code): Check Swap and vm.max_map_count in PC Setup, and verify your game .rpf files are not corrupted.".into()
                }
                #[cfg(not(target_os = "linux"))]
                {
                    "Crash (0xC0000005 inside game code): Check that your Windows pagefile is System Managed (at least 2x RAM) and verify your game .rpf files are not corrupted.".into()
                }
            } else {
                let first = if unlocker { "Try turning off MFG Unlocker in Settings -> Upscaling. " } else { "" };
                #[cfg(target_os = "linux")]
                {
                    format!("Crash (0xC0000005 access violation): {first}Check Swap and vm.max_map_count in PC Setup, and look at crashes.log in Open Logs Folder.")
                }
                #[cfg(not(target_os = "linux"))]
                {
                    format!("Crash (0xC0000005 access violation): {first}Make sure that the Windows pagefile is System Managed, and check crashes.log in Open Logs Folder.")
                }
            }
        }
        0x887A_0005 | 0x887A_0006 => {
            format!("GPU Driver Reset / Device Removed (0x887A0005): {}", lost_card_advice(vendor))
        }
        0xC000_0409 => {
            #[cfg(target_os = "linux")]
            {
                "Fail-fast stop (0xC0000409): the game ended itself on a fatal error. Common causes: out of VRAM or of virtual memory (Linux swap / vm.max_map_count), or the integrated GPU selected. Check Swap and vm.max_map_count in PC Setup, use Series S, and verify PRIME GPU offload.".into()
            }
            #[cfg(not(target_os = "linux"))]
            {
                "Fail-fast stop (0xC0000409): the game ended itself on a fatal error. Common causes: out of VRAM or of virtual memory (pagefile), or the integrated GPU selected. Set leonida.exe to High Performance GPU in Windows Graphics Settings, use Series S, and ensure Windows Virtual Memory (pagefile) is System Managed.".into()
            }
        }
        0x8000_0003 => {
            if lower.contains("+0x3e42541") {
                "Game Assertion (0x80000003): Missing data\\ttdb\\graphics\\ttdb_graphics.ttpf in your game folder. Re-verify your game dump.".into()
            } else if lower.contains("+0x2237178") || lower.contains("+0x2237320") {
                "Game Assertion (0x80000003): Missing or corrupted appdata0.rpf. Ensure game_scarlett_master.exe is in the same folder as your .rpf files.".into()
            } else if lower.contains("+0x2219650") {
                // (Where the game ends itself when one of its own memory pools has no room, whatever asked for it.)
                "Game Assertion (0x80000003): One of the game's own memory pools ran full. With Series S, Upscaler Mode set to Native does this: choose Quality or Performance. If it is not on Native, try Series X, run the full check of the game files, and send a report.".into()
            } else if lower.contains("+0x1ce6e13") || lower.contains("+0x29defb1") {
                "Game Assertion (0x80000003): Corrupted or truncated .rpf archive in your game folder. Re-copy your game files.".into()
            } else if lower.contains("+0x2215c35") || lower.contains("+0x23cf683") {
                "30-Second Hang Watchdog (0x80000003): First-time shader/pipeline compile took over 30s. Simply click Play again — compiled shaders are already saved!".into()
            } else {
                "Game Assertion / Breakpoint (0x80000003): Check data\\7952987A\\crashes.log for the +0x offset, or verify your game files.".into()
            }
        }
        0xE06D_7363 => diagnose_cpp_exception(kind, crash_tail, crash_tail, vendor, unlocker),
        NOT_RESPONDING => {
            "Windows closed the game because it had stopped responding (0xCFFFFFFF). Most often shaders were not ready yet: Compile only prepares them before you play.".into()
        }
        78 => {
            "Unsupported GPU (exit 78): Your GPU does not support DirectX 12 Hardware Ray Tracing (DXR), which the game requires (RTX 20-series / RX 6000-series or newer). A GTX 1660 starts without it.".into()
        }
        ILLEGAL_INSTRUCTION if let Some(lacks) = processor_lacks() => old_processor(lacks),
        _ => format!("{} ended with exit code {raw} ({hex:#010x})", kind.label()),
    }
}

fn old_processor(lacks: &str) -> String {
    format!("This processor cannot run the game: it has no {lacks}. The game needs AVX2, which Intel Core processors have since 2013 (4th generation) and AMD since Ryzen. No setting changes that.")
}

/// An unhandled C++ exception (0xE06D7363): thrown by the game or by a graphics
/// component (driver, Streamline, frame generation). Mandy's crash line names
/// what was thrown; it is shown, with a hint for the causes that `heard` points to.
fn diagnose_cpp_exception(kind: Kind, crash_tail: &str, heard: &str, vendor: Option<u32>, unlocker: bool) -> String {
    let lower = heard.to_ascii_lowercase();
    let thrown = crash_tail
        .lines()
        .find(|l| l.contains("0xe06d7363") || l.contains("0xE06D7363"))
        .and_then(|l| l.split_once("(C++ "))
        .map(|(_, rest)| rest.trim_end_matches(')').trim_end_matches(" thrown").to_owned());
    let said = crash_tail
        .lines()
        .filter_map(|l| l.trim().strip_prefix("title said:"))
        .map(str::trim)
        .find(|l| !l.is_empty());
    let mut message = format!(
        "{} stopped on an error the game or a graphics component did not handle (0xE06D7363)",
        kind.label()
    );
    if let Some(said) = said {
        let said: String = said.chars().take(140).collect();
        message.push_str(&format!(": the game said \"{said}\""));
    } else if let Some(thrown) = thrown {
        message.push_str(&format!(" ({thrown})"));
    }
    message.push_str(". ");
    let lost = format!("The GPU driver reset. {}", lost_card_advice(vendor));
    let hint = if lower.contains("887a0005") || lower.contains("887a0006") || lower.contains("887a0007") {
        lost.as_str()
    } else if ["8007000e", "bad_alloc", "bad allocation", "out of memory"].iter().any(|word| lower.contains(word)) {
        // (`bad allocation` is what a `bad_alloc` says of itself, also where another name is around it.)
        #[cfg(target_os = "linux")]
        {
            "Out of memory: verify Linux swap and vm.max_map_count in PC Setup and close other heavy apps."
        }
        #[cfg(not(target_os = "linux"))]
        {
            "Windows ran out of memory: set your pagefile to System Managed and close other heavy apps."
        }
    } else if names_streamline(&lower) || lower.contains("mfgunlocker") || lower.contains("nvngx") {
        if unlocker {
            "It came from DLSS / Frame Generation: turn off MFG Unlocker or Frame Generation and update your NVIDIA driver."
        } else {
            "It came from DLSS / Frame Generation: turn off Frame Generation and update your NVIDIA driver."
        }
    } else if unlocker {
        "Update your GPU driver, try with Frame Generation and MFG Unlocker off, and click Play again. If it keeps happening, report it on Mandy's GitHub with your logs (Log → Open logs folder)."
    } else {
        "Update your GPU driver, try with Frame Generation off, and click Play again. If it keeps happening, report it on Mandy's GitHub with your logs (Log → Open logs folder)."
    };
    message.push_str(hint);
    message
}

/// Whether one of Streamline's files or functions (`sl.interposer.dll`) is named in `lower`: `sl.` where a name begins, and
/// more of the name behind it. (`hlsl.` and `openssl.` have the same letters.)
fn names_streamline(lower: &str) -> bool {
    let begins = |at: usize| !lower[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
    let goes_on = |at: usize| lower[at + 3..].starts_with(|c: char| c.is_ascii_alphabetic());
    lower.match_indices("sl.").any(|(at, _)| begins(at) && goes_on(at))
}

/// `launcher.log` past this size is moved aside before a run appends to it.
const LAUNCHER_LOG_MAX: u64 = 5 << 20;

/// `launcher.log` in `logs`, opened to append. A log past [`LAUNCHER_LOG_MAX`] is first renamed to
/// `launcher.log.1` (replacing the one before), so the file never grows without end over months of play; a failed
/// rename keeps appending to the long file rather than stopping the run.
fn open_launcher_log(logs: &Path) -> std::io::Result<File> {
    let path = logs.join("launcher.log");
    if fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() > LAUNCHER_LOG_MAX) {
        let older = logs.join("launcher.log.1");
        if older.is_file() {
            let _ = fs::remove_file(&older);
        }
        let _ = fs::rename(&path, &older);
    }
    OpenOptions::new().create(true).append(true).open(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_quote_powershell_reads_as_one_is_doubled() {
        assert_eq!(
            ps_single_quote("a'\u{2018}\u{2019}\u{201A}\u{201B}b"),
            "'a''\u{2018}\u{2018}\u{2019}\u{2019}\u{201A}\u{201A}\u{201B}\u{201B}b'"
        );
    }

    /// DittoSR is where the game looks for it: the folder typed in the advanced options, else the PC's variable, else
    /// `dittosr\` beside leonida.exe; an empty name counts as none.
    #[test]
    fn ditto_is_found_where_the_game_looks_for_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let elsewhere = temp.path().join("elsewhere");
        let config = |advanced: String| {
            let mut config = Config::default();
            config.launch.advanced = advanced;
            config
        };
        let typed = config(format!("LEONIDA_DITTOSR_PATH={}", elsewhere.display()));
        let put = |dir: &Path| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("amd_fidelityfx_dx12.dll"), b"x").unwrap();
        };
        std::fs::create_dir_all(root.join("dittosr")).unwrap();
        assert!(!ditto_found(&config(String::new()), &root, None), "an empty folder is not it");
        put(&elsewhere);
        assert!(ditto_found(&typed, &root, None));
        assert!(ditto_found(&config(String::new()), &root, Some(elsewhere.clone().into())));
        assert!(!ditto_found(&config(String::new()), &root, None));
        put(&root.join("dittosr"));
        assert!(ditto_found(&config(String::new()), &root, None));
        assert!(ditto_found(&config("LEONIDA_DITTOSR_PATH= ".into()), &root, None));
        // The one typed wins, and it is not there.
        std::fs::remove_file(elsewhere.join("amd_fidelityfx_dx12.dll")).unwrap();
        assert!(!ditto_found(&typed, &root, None));
    }

    #[test]
    fn launcher_log_moves_aside_past_its_limit() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("mandy-launcher-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("launcher.log");
        // Small: kept, appended to.
        std::fs::write(&log, "first\n").unwrap();
        super::open_launcher_log(&dir).unwrap().write_all(b"second\n").unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "first\nsecond\n");
        assert!(!dir.join("launcher.log.1").exists());
        // Past the limit: moved to launcher.log.1 (an older .1 replaced), a fresh file started.
        std::fs::write(dir.join("launcher.log.1"), "oldest").unwrap();
        std::fs::write(&log, vec![b'x'; (super::LAUNCHER_LOG_MAX + 1) as usize]).unwrap();
        super::open_launcher_log(&dir).unwrap().write_all(b"new run\n").unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "new run\n");
        assert_eq!(std::fs::metadata(dir.join("launcher.log.1")).unwrap().len(), super::LAUNCHER_LOG_MAX + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn a_pretty_report_is_read_after_log_lines() {
        let out = "INFO hello
{
  \"version\": 1,
  \"changes\": 2
}
";
        assert_eq!(parse_report(out).unwrap()["changes"], 2);
        assert!(parse_report("error: unrecognized subcommand
").is_none());
    }

    #[test]
    fn the_fg_tools_report_is_its_last_json_line() {
        let out = "INFO something
{\"card\":\"ada\",\"summary\":\"x\"}
";
        let value = parse_fg_tools(out).unwrap();
        assert_eq!(value["card"], "ada");
        assert!(parse_fg_tools("error: unrecognized subcommand 'fg-tools'
").is_none());
        assert!(parse_fg_tools("{not json
").is_none());
        assert!(parse_fg_tools("[1,2]
").is_none());
    }

    #[test]
    fn a_failed_run_is_given_a_reason_from_its_exit_code() {
        let r = |code: u32, panicked| crash_reason(Some(code as i32), panicked);
        assert_eq!(r(0xC000_0005, false), CrashReason::AccessViolation);
        assert_eq!(r(0x887A_0005, false), CrashReason::DeviceLost);
        assert_eq!(r(0x887A_0006, false), CrashReason::DeviceLost);
        assert_eq!(r(0xE06D_7363, false), CrashReason::CppException);
        assert_eq!(r(0xC000_0409, false), CrashReason::FailFast);
        assert_eq!(r(78, false), CrashReason::UnsupportedGpu);
        assert_eq!(illegal_instruction(Some("AVX2")), CrashReason::OldProcessor);
        assert_eq!(illegal_instruction(None), CrashReason::Other);
        assert_eq!(r(0xC000_001D, false), illegal_instruction(processor_lacks()));
        assert_eq!(serde_json::to_value(CrashReason::OldProcessor).unwrap(), "old_processor");
        assert!(old_processor("AVX2").contains("no AVX2"));
        assert_eq!(r(0xC000_0409, true), CrashReason::InternalError);
        assert_eq!(r(0x8000_0003, false), CrashReason::Other);
        assert_eq!(r(0xCFFF_FFFF, false), CrashReason::NotResponding);
        assert_eq!(serde_json::to_value(CrashReason::NotResponding).unwrap(), "not_responding");
        let message = diagnose_exit_code(Kind::Play, Some(0xCFFF_FFFF_u32 as i32), "", None, false);
        assert!(message.contains("0xCFFFFFFF") && message.contains("Compile only"), "{message}");
        assert_eq!(crash_reason(None, false), CrashReason::Other);
    }

    /// "Frame generation made no picture" is said of a whole game in which it made none: not of one in which it did for a
    /// while, whatever the card, nor once another generator took over.
    #[test]
    fn a_game_without_one_generated_frame_is_told_as_that() {
        const NONE: &str = "WARN leonida_gpu::slfg: Streamline: DLSS Frame Generation is on, but no generated frame was shown: the generator did not start; a presents=600";
        const OWN: &str = "WARN leonida_gpu::slfg::choice: frame generation: Streamline showed no generated frame, off-and-on cycles included; DLSS frame generation goes through leonida's own path (NGX) from here on";
        let period = |made: u32| format!("  Streamline frame generation: 77 presents of the title's, 77 with DLSS-G on (1 generated asked, 5 most), 77 frames shown by DLSS-G of which {made} generated; 77 tagged");
        let (some, none) = (period(53), period(0));
        for (lines, said) in [
            (vec![NONE, &none], true),
            (vec![&none, &none], false),
            (vec![NONE, &some], false),
            (vec![&some, &none, NONE], false),
            (vec![NONE, OWN], false),
            (vec!["57 fps"], false),
        ] {
            for kind in [Kind::Play, Kind::Shaders] {
                let temp = tempfile::tempdir().unwrap();
                let mut taken = Taken::new(kind, temp.path(), Instant::now());
                let mut status = active(kind);
                for line in &lines {
                    taken.line(&mut status, Instant::now(), line);
                }
                assert_eq!(status.generated_none, said && kind == Kind::Play, "{lines:?}");
            }
        }
        // The game's own words, as it writes them.
        let game = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/leonida-gpu/src");
        for (file, words) in [
            ("slfg.rs", "DLSS Frame Generation is on, but no generated frame was shown"),
            ("slfg.rs", "frames shown by DLSS-G of which {} generated"),
            ("slfg/choice.rs", "DLSS frame generation goes through leonida's own path"),
        ] {
            assert!(fs::read_to_string(game.join(file)).unwrap().contains(words), "{file}: {words}");
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_lost_card_is_given_advice_for_linux() {
        let lost = Some(0x887A_0005_u32 as i32);
        let tail = "unhandled exception 0xe06d7363 at a.dll+0x1 (C++ 0x887a0005 thrown)";
        for vendor in [None, Some(0x10de), Some(0x1002), Some(0x8086)] {
            for said in [
                diagnose_exit_code(Kind::Play, lost, "", vendor, true),
                diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), tail, vendor, true),
            ] {
                assert!(said.contains("Mesa, and Proton") && !said.contains("shader memory"), "{said}");
            }
        }
    }

    #[test]
    #[cfg(not(target_os = "linux"))]
    fn a_lost_card_is_given_its_makers_advice() {
        let lost = Some(0x887A_0005_u32 as i32);
        let tail = "unhandled exception 0xe06d7363 at a.dll+0x1 (C++ 0x887a0005 thrown)";
        for (vendor, wants) in [(0x10de, "NVIDIA shader memory"), (0x1002, "Radeon driver"), (0x8086, "Intel Arc driver"), (0x1414, "graphics driver")] {
            for said in [
                diagnose_exit_code(Kind::Play, lost, "", Some(vendor), true),
                diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), tail, Some(vendor), true),
            ] {
                assert!(said.contains(wants), "{said}");
                assert_eq!(said.contains("NVIDIA"), vendor == 0x10de, "{said}");
                assert_eq!(said.contains("AMD") || said.contains("Radeon"), vendor == 0x1002, "{said}");
            }
        }
    }

    #[test]
    fn a_stopped_game_with_mods_says_to_try_without_them_first() {
        assert_eq!(loaded_mod(r"Mod my-mod loaded (C:\Mandy\mods\my-mod.dll)."), Some("my-mod"));
        for line in ["Mod my-mod did not load (Windows error 5): running without it.", "Mod  loaded (", "a Mod x loaded (y)"] {
            assert_eq!(loaded_mod(line), None, "{line}");
        }
        assert_eq!(mods_note(&[]), None);
        let said = mods_note(&["one".into(), "two".into()]).unwrap();
        assert!(said.starts_with("Mods were loaded (one, two)"), "{said}");
    }

    #[test]
    fn a_crash_in_a_mods_code_names_that_mod() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        fs::create_dir_all(mods.join("one").join("live")).unwrap();
        for file in ["one.dll", "two.asi", "one/live/core-12-1.dll", "one/notes.txt"] {
            fs::write(mods.join(file), "").unwrap();
        }
        let loaded = ["One".to_owned(), "two".to_owned()];
        let calls = |of: &[&str]| of.iter().enumerate().map(|(n, module)| format!("#{n}  {module}+0x1a2b")).collect::<Vec<_>>();
        let named = |of: &[&str]| mod_at_fault(&calls(of), &loaded, &mods);
        assert_eq!(named(&["leonida-image-1.dll", "core-12-1.dll", "two.asi"]).as_deref(), Some("One"), "a copy in its own folder");
        assert_eq!(named(&["leonida-image-1.dll", "TWO.asi", "core-12-1.dll"]).as_deref(), Some("two"), "the nearest");
        assert_eq!(named(&["leonida-image-1.dll", "nvwgf2umx.dll", "0x7ff9e86c0043"]), None);
        assert_eq!(named(&[]), None);
        assert_eq!(mod_at_fault(&calls(&["two.asi"]), &[], &mods).as_deref(), Some("two"), "not among the names the game gave");
        assert_eq!(mod_at_fault(&calls(&["two.asi"]), &loaded, &temp.path().join("none")), None);
    }

    #[test]
    fn rivatuners_overlay_among_the_last_calls_is_told() {
        let calls = |of: &[&str]| of.iter().enumerate().map(|(n, module)| format!("#{n}  {module}+0x1a2b")).collect::<Vec<_>>();
        assert!(rivatuner_among(&calls(&["nvwgf2umx.dll", "RTSSHooks64.dll", "leonida.exe"])));
        assert!(!rivatuner_among(&calls(&["nvwgf2umx.dll", "leonida.exe"])) && !rivatuner_among(&[]));
    }

    /// As a player's log had it: the process ended at an exception it told of while it went on, and no line says
    /// "unhandled". An exception with another code than the end's is not where it ended.
    #[test]
    fn the_last_exception_tells_where_a_run_ended_when_nothing_else_does() {
        assert_eq!(first_chance("leonida: first-chance exception 0xc0000005 at a.dll+0x1 (read 0x248: nothing mapped there)"), Some("0xc0000005"));
        assert_eq!(first_chance("leonida: first-chance exception 0xc0000005 at a.dll+0x1 seen 8 times; only the first 3 were reported in full"), None);
        assert_eq!(first_chance("leonida: unhandled exception 0xc0000005 at a.dll+0x1"), None);
        let calls = vec!["#0  a.dll+0x1".to_owned()];
        let chance = |code: &str| Some((code.to_owned(), calls.clone()));
        assert_eq!(RunReport { chance: chance("0xc0000005"), ..exited(0xC000_0005) }.last_calls(), calls);
        assert!(RunReport { chance: chance("0x80000003"), ..exited(0xC000_0005) }.last_calls().is_empty());
        let own = vec!["#0  b.dll+0x2".to_owned()];
        assert_eq!(RunReport { frames: own.clone(), chance: chance("0xc0000005"), ..exited(0xC000_0005) }.last_calls(), own);
    }

    /// 0xC0000409 is a fail-fast: the process ended itself at once (`__fastfail`: a stack buffer check, `abort`, a
    /// panic that cannot unwind). Running out of video or virtual memory and the integrated GPU are common causes, not
    /// the only ones: the reason the interface words is the code's own ("fail_fast"), not a certain "out of memory",
    /// and the message names the code with the common causes as hints and what to try.
    #[test]
    fn a_fail_fast_is_told_as_one_with_its_common_causes_as_hints() {
        let code = Some(0xC000_0409_u32 as i32);
        assert_eq!(serde_json::to_value(crash_reason(code, false)).unwrap(), "fail_fast");
        let message = diagnose_exit_code(Kind::Play, code, "", None, true);
        assert!(message.contains("0xC0000409"), "{message}");
        assert!(!message.starts_with("Out of"), "{message}");
        assert!(message.contains("Common causes"), "{message}");
        #[cfg(target_os = "linux")]
        for hint in ["vm.max_map_count", "Series S", "PC Setup"] {
            assert!(message.contains(hint), "{hint}: {message}");
        }
        #[cfg(not(target_os = "linux"))]
        for hint in ["High Performance GPU", "Series S", "System Managed"] {
            assert!(message.contains(hint), "{hint}: {message}");
        }
    }

    #[test]
    fn the_status_carries_the_reason_and_the_time_played() {
        let mut status = Status {
            kind: Kind::Play,
            active: false,
            message: String::new(),
            done: None,
            total: None,
            share: None,
            failed: false,
            diagnostic: false,
            reason: None,
            played_secs: None,
            mods: Vec::new(),
            mod_at_fault: None,
            short_file: None,
            damaged_file: None,
            reportable: false,
            said: None,
            unmade_why: None,
            removed: None,
            raised_clocks: None,
            nvidia_compiler: false,
            smooth_motion: false,
            driver: None,
            generated_none: false, native: false, native_unused: None,
        };
        let fresh = serde_json::to_value(&status).unwrap();
        assert!(fresh["reason"].is_null());
        assert!(fresh["playedSecs"].is_null());
        status.failed = true;
        status.reason = Some(CrashReason::DeviceLost);
        status.played_secs = Some(754);
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["reason"], "device_lost");
        assert_eq!(json["playedSecs"], 754);
    }

    #[test]
    fn a_refused_recommend_answer_carries_the_last_stderr_line() {
        let error = answer_failed("--apply", Some(1), b"INFO reading settings\r\nerror: settings.ini is read-only\r\n\r\n");
        assert_eq!(error.to_string(), "leonida.exe recommend --apply failed: error: settings.ini is read-only");
        let error = answer_failed("--decline", Some(2), b"  \n");
        assert_eq!(error.to_string(), "leonida.exe recommend --decline failed (exit code 2)");
        assert_eq!(last_stderr_line(b""), None);
    }

    /// A child that waits about `seconds` and prints nothing to stderr.
    fn sleeper(seconds: u32) -> Command {
        #[cfg(windows)]
        {
            let mut child = Command::new("ping");
            child.args(["-n", &(seconds + 1).to_string(), "127.0.0.1"]);
            child
        }
        #[cfg(not(windows))]
        {
            let mut child = Command::new("sleep");
            child.arg(seconds.to_string());
            child
        }
    }

    /// The game is asked to close where it has a window; one that has none yet is ended, as is whatever is no game.
    #[test]
    fn a_stop_ends_at_once_what_has_no_window_to_ask() {
        for kind in RUNS {
            let runner = Runner::default();
            *runner.active.lock().unwrap() =
                Active { kind: Some(kind), child: Some(sleeper(30).stdout(Stdio::null()).spawn().unwrap()), ..Active::default() };
            let start = Instant::now();
            runner.stop().unwrap();
            runner.stop_and_wait();
            let mut active = runner.active.lock().unwrap();
            assert!(active.cancelled && active.asked.is_none());
            active.child.as_mut().unwrap().wait().unwrap();
            assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        }
    }

    #[test]
    fn a_game_that_was_asked_to_close_has_its_time_and_no_more() {
        let asked = Instant::now();
        let child = sleeper(30).stdout(Stdio::null()).spawn().unwrap();
        let runner = Runner::default();
        let within = closing::NATIVE_CLOSES_WITHIN;
        *runner.active.lock().unwrap() =
            Active { kind: Some(Kind::Play), child: Some(child), cancelled: true, asked: Some(Asked { at: asked, within }), ..Active::default() };
        // A second stop does not cut it short.
        runner.stop().unwrap();
        let mut active = runner.active.lock().unwrap();
        assert_eq!(active.end_if_late(asked + within / 2).unwrap(), None);
        assert!(active.child.as_mut().unwrap().try_wait().unwrap().is_none(), "it is still at work");
        assert_eq!(active.end_if_late(asked + within).unwrap(), Some(within));
        assert!(!active.child.as_mut().unwrap().wait().unwrap().success());
        // Once is enough; and nothing is late where nothing was asked.
        assert_eq!(active.end_if_late(asked + within * 2).unwrap(), None);
    }

    /// The game asked through Proton: it has its time when the message reached it, and is ended at once when none did.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_stop_on_linux_asks_first_and_ends_what_nobody_could_ask() {
        let runs: [(&[&str], bool); 5] =
            [(&["true"], true), (&["false"], false), (&["/nowhere/umu-run"], false), (&["false", "true"], true), (&["false", "false"], false)];
        for (askers, reached) in runs {
            let runner = Runner::default();
            *runner.active.lock().unwrap() = Active {
                kind: Some(Kind::Play),
                child: Some(sleeper(30).stdout(Stdio::null()).spawn().unwrap()),
                askers: askers.iter().map(Command::new).collect(),
                ..Active::default()
            };
            let start = Instant::now();
            runner.stop().unwrap();
            // (A second one neither asks again nor cuts it short.)
            runner.stop().unwrap();
            assert!(start.elapsed() < Duration::from_secs(1), "the window does not wait for the answer");
            if reached {
                thread::sleep(Duration::from_millis(500));
                let mut active = runner.active.lock().unwrap();
                assert_eq!(active.end_if_late(Instant::now()).unwrap(), None);
                assert!(active.child.as_mut().unwrap().try_wait().unwrap().is_none(), "it is still at work");
                let late = start + closing::LINUX_CLOSES_WITHIN + Duration::from_secs(1);
                assert_eq!(active.end_if_late(late).unwrap(), Some(closing::LINUX_CLOSES_WITHIN));
                active.child.as_mut().unwrap().wait().unwrap();
            } else {
                runner.stop_and_wait();
                runner.active.lock().unwrap().child.as_mut().unwrap().wait().unwrap();
                assert!(start.elapsed() < Duration::from_secs(5), "{askers:?}: {:?}", start.elapsed());
            }
        }
    }

    /// The game of the native engine is a program below leonida.exe: none of them goes on alone with the player's saves.
    #[cfg(windows)]
    #[test]
    fn a_stop_ends_the_programs_below_too() {
        let mut command = Command::new("cmd");
        command.args(["/c", "ping -n 30 127.0.0.1"]).stdin(Stdio::null()).stdout(Stdio::null());
        let child = command.spawn().unwrap();
        let family = closing::Family::of(&child).unwrap();
        let start = Instant::now();
        while family.processes().len() < 2 && start.elapsed() < Duration::from_secs(20) {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(family.processes().len() >= 2);
        let runner = Runner::default();
        *runner.active.lock().unwrap() = Active { kind: Some(Kind::Play), child: Some(child), family: Some(family), ..Active::default() };
        runner.stop().unwrap();
        let mut active = runner.active.lock().unwrap();
        active.child.as_mut().unwrap().wait().unwrap();
        while !active.family.as_ref().unwrap().processes().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(30));
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// A child that prints "hello" and ends at once.
    fn greeter() -> Command {
        #[cfg(windows)]
        {
            let mut child = Command::new("cmd");
            child.args(["/C", "echo hello"]);
            child
        }
        #[cfg(not(windows))]
        {
            let mut child = Command::new("sh");
            child.args(["-c", "echo hello"]);
            child
        }
    }

    #[test]
    fn a_question_that_does_not_end_is_stopped_at_the_limit() {
        let start = Instant::now();
        let out = output_within(&mut sleeper(30), Duration::from_millis(200)).unwrap();
        assert!(out.is_none(), "stopped, no answer");
        assert!(start.elapsed() < Duration::from_secs(5), "returned at the limit, not when the child ended: {:?}", start.elapsed());
    }

    /// What runs on Linux is a wrapper: leonida.exe behind it must not go on, and write settings, after the limit.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_question_stopped_at_the_limit_leaves_nothing_of_its_own_running() {
        use std::os::unix::process::CommandExt;
        let temp = tempfile::tempdir().unwrap();
        let pid_file = temp.path().join("pid");
        let mut wrapper = Command::new("sh");
        wrapper.args(["-c", "sleep 60 & echo $! > \"$0\"; wait"]).arg(&pid_file).process_group(0);
        assert!(output_within(&mut wrapper, Duration::from_secs(2)).unwrap().is_none());
        let pid = fs::read_to_string(&pid_file).unwrap();
        assert!(crate::linux::ended_soon(pid.trim()), "process {pid} is still there");
    }

    /// The sleeper of [`a_process_left_holding_the_pipes_does_not_hold_the_answer_past_the_limit`] works in the
    /// folder `work` and stops within a second once a file `stop` is beside that folder. Dropped (the test's end, a
    /// failed assertion included), it writes that file and waits until `work` can be removed (Windows keeps a
    /// process's working folder): the sleeper is gone.
    struct Sleeper(tempfile::TempDir);

    impl Sleeper {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir(dir.path().join("work")).unwrap();
            Self(dir)
        }

        fn work(&self) -> PathBuf {
            self.0.path().join("work")
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = fs::write(self.0.path().join("stop"), b"");
            for _ in 0..100 {
                if fs::remove_dir(self.work()).is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// The limit covers the shell's own run too (its start, its echo): under load (many test threads, a build beside
    /// them) a shell can take more than a second to end, so the limit is a long one, and the test lasts it: it is
    /// meant to. What the test proves is in the bound: the answer comes at the limit (a few seconds' slack), long
    /// before the sleeper, which would live four times as long, lets the pipes go. The sleeper is stopped when the
    /// test ends ([`Sleeper`]).
    #[test]
    fn a_process_left_holding_the_pipes_does_not_hold_the_answer_past_the_limit() {
        const LIMIT: Duration = Duration::from_secs(10);
        const SLEEPER: Duration = Duration::from_secs(40);
        let sleeper = Sleeper::new();
        let work = sleeper.work();
        // The shell ends at once; the sleeper it starts in the background keeps its stderr open (one second a turn,
        // nothing more to do once `stop` is there).
        #[cfg(windows)]
        let mut child = {
            let mut child = Command::new("cmd");
            let turns = SLEEPER.as_secs();
            child.args([
                "/C",
                &format!(
                    "echo hello & start /B cmd /C for /L %i in (1,1,{turns}) do @if not exist ..\\stop ping -n 2 127.0.0.1 >nul"
                ),
            ]);
            child.current_dir(sleeper.work());
            child
        };
        #[cfg(not(windows))]
        let mut child = {
            let mut child = Command::new("sh");
            let turns = SLEEPER.as_secs();
            child.args([
                "-c",
                &format!("echo hello; (i=0; while [ $i -lt {turns} ] && [ ! -e ../stop ]; do sleep 1; i=$((i+1)); done) &"),
            ]);
            child.current_dir(sleeper.work());
            child
        };
        let start = Instant::now();
        let out = output_within(&mut child, LIMIT).unwrap().expect("the shell ended within the limit");
        let took = start.elapsed();
        assert!(took < LIMIT + Duration::from_secs(5), "held past the limit, until the sleeper ended: {took:?}");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
        // Dropped, the guard stops the sleeper, and its working folder goes with the test's: Windows keeps the folder
        // a process works in, so a sleeper left running would keep it.
        drop(sleeper);
        assert!(!work.exists(), "the sleeper still works in {}", work.display());
    }

    #[test]
    fn a_question_that_ends_gives_its_output() {
        let out = output_within(&mut greeter(), Duration::from_secs(20)).unwrap().expect("ended within the limit");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
        assert!(out.stderr.is_empty());
    }

    #[test]
    fn cpp_exceptions_show_what_was_thrown() {
        let tail = "unhandled exception 0xe06d7363 at KERNELBASE.dll+0xc569a (C++ .J = 0x887e0003 thrown)\ntitle said: D3D12 XDXR Error:";
        let message = diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), tail, None, true);
        assert!(message.contains("0xE06D7363"), "{message}");
        assert!(message.contains("D3D12 XDXR Error:"), "{message}");
        let message = diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), "", None, true);
        assert!(message.contains("Update your GPU driver"), "{message}");
        assert!(!message.contains("exit code"), "{message}");
    }

    /// The launcher's message goes to its log, and that into a report: nothing the game said is in it, for the native engine's
    /// game, not even of the usual engine's game that ended a minute before.
    #[test]
    fn a_native_crash_is_told_without_what_the_game_said() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("7952987A")).unwrap();
        fs::write(folder.path().join("7952987A/crashes.log"), "leonida: unhandled exception 0xe06d7363 at a.dll+0x1\n  title said: an old word\n").unwrap();
        let written = "unix time 7, process 3\nmandy: unhandled exception 0xe06d7363 at KERNELBASE.dll+0x10 (C++ .?AVbad_alloc@std@@: a word thrown)\n  \
                       #0  KERNELBASE.dll+0x10\n  #1  leonida-native-game.exe+0x20\n  title said: the last words\n";
        let mut report = RunReport { native: Some(Some(0xE06D_7363_u32 as i32)), ..exited(0xE06D_7363) };
        let lines = report.takes(native_engine::crashes_in(written).remove(0));
        let lines: Vec<_> = lines.iter().map(|line| (line.source, line.text.as_str())).collect();
        let thrown = "unhandled exception 0xe06d7363 at KERNELBASE.dll+0x10 (C++ .?AVbad_alloc@std@@ thrown)";
        assert_eq!(lines, [("native", thrown), ("native", "#0  KERNELBASE.dll+0x10"), ("native", "#1  leonida-native-game.exe+0x20")]);
        assert_eq!((report.fault.as_slice(), report.frames.len()), (&[thrown.to_owned()][..], 2));
        // The Console has it, in a line that is not written down.
        assert_eq!(report.words().as_deref(), Some("The game said \"the last words\""));
        assert_eq!(RunReport { words: vec!["a word".into()], native: Some(Some(0xC000_0005_u32 as i32)), ..exited(0xC000_0005) }.words(), None);
        let said = diagnose_exit(Kind::Play, &report, folder.path(), folder.path());
        assert!(said.contains("0xE06D7363") && said.contains(".?AVbad_alloc@std@@") && said.contains("ut of memory"), "{said}");
        assert!(!said.contains("word") && !said.contains("the game said"), "{said}");
        // The usual engine's is told as before. (Under Wine its code comes without the upper bits, and the file is not asked.)
        if cfg!(windows) {
            let usual = diagnose_exit(Kind::Play, &exited(0xE06D_7363), folder.path(), folder.path());
            assert!(usual.contains("an old word"), "{usual}");
        }
    }

    /// Where only the exception's message or the game names the cause, the advice is still the right one, and neither is repeated.
    #[test]
    fn the_advice_on_a_native_crash_is_chosen_by_words_that_are_not_told() {
        let folder = tempfile::tempdir().unwrap();
        let advice = |message: &str, title: &str| {
            let written = format!("unix time 7, process 3\nmandy: unhandled exception 0xe06d7363 at KERNELBASE.dll+0x10 (C++ .?AVruntime_error@std@@: {message} thrown)\n  title said: hello\n  title said: {title}\n");
            let mut report = RunReport { native: Some(Some(CPP_EXCEPTION)), ..exited(0xE06D_7363) };
            let logged: String = report.takes(native_engine::crashes_in(&written).remove(0)).iter().map(|line| format!("{}\n", line.text)).collect();
            logged + &diagnose_exit(Kind::Play, &report, folder.path(), folder.path())
        };
        for (message, title, right) in [
            ("a word 0x887A0005", "", "The GPU driver reset."),
            ("a word", "a word: HRESULT 887a0006", "The GPU driver reset."),
            ("a word 0x8007000E", "", "ut of memory: "),
            ("a word", "Out of memory in a word", "ut of memory: "),
            ("bad allocation", "", "ut of memory: "),
            ("a word", "nvngx has a word", "It came from DLSS / Frame Generation"),
            ("a word", "a word in sl.dlss_g.dll", "It came from DLSS / Frame Generation"),
            ("a word of lit.hlsl.", "openssl.cnf has a word", "Update your GPU driver, try"),
            ("a word", "a word", "Update your GPU driver, try"),
        ] {
            let said = advice(message, title);
            assert!(said.contains(right), "{message}, {title}: {said}");
            for left in ["a word", "bad allocation", "hello", "HRESULT", "887A0005", "887a0006", "8007000E", "nvngx", "sl."] {
                assert!(!said.contains(left), "{left}: {said}");
            }
        }
    }

    /// The letters of `sl.` end other names, too.
    #[test]
    fn streamline_is_known_by_a_name_of_its_own() {
        for named in ["sl.interposer.dll+0x10", "#2  sl.dlss_g.dll+0xabc", "c:\\a folder\\sl.common.dll", "in sl.api/sl.cpp", "(sl.reflex)", "hlsl. and sl.pcl.dll"] {
            assert!(names_streamline(named), "{named}");
        }
        for other in ["", "lit.hlsl.", "lit.hlsl.dxil", "openssl.cnf", "wsl.exe", "my_sl.dll", "\u{e9}sl.dll", "the end of ssl. a word", "a word sl. a word", "sl."] {
            assert!(!names_streamline(other), "{other}");
        }
    }

    #[test]
    fn shader_prepare_crashes_get_their_own_advice() {
        let message = diagnose_exit_code(Kind::Shaders, Some(0xC000_0005_u32 as i32), "", None, true);
        assert!(message.contains("Prepare Shaders again"), "{message}");
        assert!(!message.contains("MFG"), "{message}");
    }

    #[test]
    fn panics_are_not_reported_as_vram_problems() {
        let text = diagnose_panic(
            Kind::Shaders,
            Some(101),
            "panicked at crates\\leonida-shader\\src\\emit\\bitcode\\opt.rs:4211:27:",
        );
        assert!(text.contains("internal Mandy error (0x00000065)"));
        assert!(text.contains("opt.rs:4211"));
        assert!(!text.contains("VRAM"));
    }

    #[test]
    fn advanced_options_read_as_mandy() {
        let (values, wrong) = parse_advanced("LEONIDA_A=1; LEONIDA_B = 'two words'
foo=1;LEONIDA_A=3;LEONIDA_C;LEONIDA_D=\"x\"y;leonida_e=1");
        assert_eq!(values, vec![("LEONIDA_B".to_owned(), "two words".to_owned()), ("LEONIDA_A".to_owned(), "3".to_owned())]);
        assert_eq!(wrong, vec!["foo=1", "LEONIDA_C", "LEONIDA_D=\"x\"y", "leonida_e=1"]);
        assert_eq!(parse_advanced("LEONIDA_X=\"quoted\"").0, vec![("LEONIDA_X".to_owned(), "quoted".to_owned())]);
        assert!(parse_advanced(&format!("LEONIDA_{}=1", "A".repeat(65))).0.is_empty());
        assert!(parse_advanced("").0.is_empty());
        // Two on one line, as in a shell; a value with a space in it stays whole, and so does one in quotes.
        let read = |text| parse_advanced(text).0.into_iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>();
        assert_eq!(read("LEONIDA_A=b8e4 LEONIDA_B=1  LEONIDA_C=x"), ["LEONIDA_A=b8e4", "LEONIDA_B=1", "LEONIDA_C=x"]);
        assert_eq!(read(r"LEONIDA_A=C:\My games\LEONIDA_B LEONIDA_C=1"), [r"LEONIDA_A=C:\My games\LEONIDA_B", "LEONIDA_C=1"]);
        assert_eq!(read("LEONIDA_A='x LEONIDA_B=1'"), ["LEONIDA_A=x LEONIDA_B=1"]);
    }

    #[test]
    fn nv_heap_size_is_mandys() {
        assert_eq!(nv_heap_mb_for(Some(8 << 30)), 1024);
        assert_eq!(nv_heap_mb_for(Some((8 << 30) - 1)), 1024);
        assert_eq!(nv_heap_mb_for(Some((12usize) << 30)), 2048);
        assert_eq!(nv_heap_mb_for(None), 1024);
    }

    #[test]
    fn note_prepared_marks_the_record_for_this_exe_card_driver_and_cache_folder() {
        let now = stats::Identity {
            exe_sha256: Some("aa".into()),
            gpu: Some("RTX".into()),
            driver: Some("572.16".into()),
            cache_dir: Some(PathBuf::from(r"C:\Games\cache")),
            card: None,
            direct3d: Some("1.620.2.0".into()),
        };
        let expected = Some(stats::PreparedFor {
            exe_sha256: "aa".into(),
            gpu: "RTX".into(),
            driver: "572.16".into(),
            cache_dir: r"C:\Games\cache".into(),
            direct3d: "1.620.2.0".into(),
        });
        for line in [
            "12400 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: 4",
            "The pipeline list is made: later starts make only what is missing.",
            "pipelines: the list was made before, nothing to make (12 ms)",
        ] {
            let mut record = stats::Stats::default();
            assert!(note_prepared(&mut record, Some(&now), precompile_end(line), line), "{line}");
            assert_eq!(record.prepared_for, expected, "{line}");
        }
        // Other lines, and an identity that is not whole, leave the record alone.
        let mut record = stats::Stats::default();
        assert!(!note_prepared(&mut record, Some(&now), false, "57 fps"));
        assert!(!note_prepared(&mut record, None, true, "The pipeline list is made"));
        for partial in [
            stats::Identity { exe_sha256: None, ..now.clone() },
            stats::Identity { gpu: None, ..now.clone() },
            stats::Identity { driver: None, ..now.clone() },
        ] {
            assert!(!note_prepared(&mut record, Some(&partial), true, "The pipeline list is made"));
        }
        assert_eq!(record, stats::Stats::default());
        // No cache folder configured: the record is made and names none.
        let unknown_cache = stats::Identity { cache_dir: None, ..now.clone() };
        assert!(note_prepared(&mut record, Some(&unknown_cache), true, "The pipeline list is made"));
        assert_eq!(record.prepared_for.map(|made| made.cache_dir), Some(String::new()));
    }

    #[test]
    fn a_run_that_could_not_run_gives_a_reason_except_the_profile_step() {
        let temp = tempfile::tempdir().unwrap();
        for (kind, reason) in
            [(Kind::Play, Some(CrashReason::Other)), (Kind::Shaders, Some(CrashReason::Other)), (Kind::Profile, None)]
        {
            let mut status = Status {
                kind,
                active: false,
                message: String::new(),
                done: None,
                total: None,
                share: None,
                failed: false,
                diagnostic: false,
                reason: None,
                played_secs: None,
                mods: Vec::new(),
                mod_at_fault: None,
                short_file: None,
                damaged_file: None,
                reportable: false,
                said: None,
                unmade_why: None,
                removed: None,
                raised_clocks: None,
                nvidia_compiler: false,
                smooth_motion: false,
                driver: None,
                generated_none: false, native: false, native_unused: None,
            };
            let failure = Err(anyhow::anyhow!("Starting leonida.exe"));
            let message = run_end(kind, false, failure, None, &mut status, temp.path(), temp.path());
            assert_eq!(message, "Starting leonida.exe", "{kind:?}");
            assert!(status.failed, "{kind:?}");
            assert_eq!(status.reason, reason, "{kind:?}");
        }
    }

    /// What a line shows: the status message with done and total after it, or None when the line changes nothing.
    type Shown = Option<(String, Option<u64>, Option<u64>)>;

    /// The status of a run of `kind` under way, before its first line.
    fn active(kind: Kind) -> Status {
        Status {
            kind,
            active: true,
            message: String::new(),
            done: None,
            total: None,
            share: None,
            failed: false,
            diagnostic: false,
            reason: None,
            played_secs: None,
            mods: Vec::new(),
            mod_at_fault: None,
            short_file: None,
            damaged_file: None,
            reportable: false,
            said: None,
            unmade_why: None,
            removed: None,
            raised_clocks: None,
            nvidia_compiler: false,
            smooth_motion: false,
            driver: None,
            generated_none: false, native: false, native_unused: None,
        }
    }

    /// An exe, card and driver read whole (no cache folder configured): what a finished precompile is recorded for.
    fn identity() -> stats::Identity {
        stats::Identity {
            exe_sha256: Some("aa".into()),
            gpu: Some("RTX".into()),
            driver: Some("572.16".into()),
            cache_dir: None,
            card: None,
            direct3d: None,
        }
    }

    /// What a run of `kind` shows for each of `lines` in turn.
    fn statuses(kind: Kind, lines: &[&str]) -> Vec<Shown> {
        let mut status = active(kind);
        let mut precompile = Precompile::default();
        lines
            .iter()
            .map(|line| {
                let ended = precompile.ends(kind, line) != End::No;
                line_status(&mut status, ended, line).map(|message| (message, status.done, status.total))
            })
            .collect()
    }

    /// Which of `lines` mark the record as made, in turn, in a PLAY run.
    fn marks(lines: &[&str]) -> Vec<bool> {
        let now = identity();
        let mut record = stats::Stats::default();
        let mut precompile = Precompile::default();
        lines
            .iter()
            .map(|line| {
                let made = precompile.ends(Kind::Play, line) == End::Made;
                note_prepared(&mut record, Some(&now), made, line)
            })
            .collect()
    }

    /// What one line did in the loop's step ([`Taken::line`]): what it shows, whether the record changed (saved and
    /// told), whether the record is marked made after it, and when play began (seconds from the run's start).
    type Played = (Shown, bool, bool, u64);

    /// A run of `kind`'s `lines` through the loop's step, one a second from the run's start, as `start` sets the run
    /// up (its record read from an empty folder, the identity read through [`Taken::read_identity`]); and the run after
    /// them.
    fn played(kind: Kind, lines: &[&str]) -> (Vec<Played>, Taken) {
        played_over(kind, &stats::Stats::default(), lines)
    }

    /// [`played`] over the launcher's record `record` (saved in the run's folder before it starts).
    fn played_over(kind: Kind, record: &stats::Stats, lines: &[&str]) -> (Vec<Played>, Taken) {
        played_from(kind, record, lines, false)
    }

    /// [`played_over`]; with `timed`, the run first takes the game's start time as `start` does before any line
    /// ([`Taken::time`], `Output::record_time(true)`: PLAY only).
    fn played_from(kind: Kind, record: &stats::Stats, lines: &[&str], timed: bool) -> (Vec<Played>, Taken) {
        let folder = tempfile::tempdir().unwrap();
        stats::save(folder.path(), record).unwrap();
        let start = Instant::now();
        let mut status = active(kind);
        let mut taken = Taken::new(kind, folder.path(), start);
        taken.read_identity(&Config::default(), |_, _| identity());
        if timed {
            taken.time(true, 1_000);
        }
        let got: Vec<Played> = (1..)
            .zip(lines)
            .map(|(second, line)| {
                let (message, changed) = taken.line(&mut status, start + Duration::from_secs(second), line);
                let marked = taken.record.as_ref().is_some_and(|(_, record)| record.prepared_for.is_some());
                let from = taken.play_from.duration_since(start).as_secs();
                (message.map(|message| (message, status.done, status.total)), changed, marked, from)
            })
            .collect();
        (got, taken)
    }

    /// A game's figures of its card's memory reach the record during it and at its end, with the card they are of; the
    /// one before stays until this game has something to say, and a run that is no game measures nothing.
    #[test]
    fn a_game_records_the_card_memory_it_took() {
        let folder = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.data_dir = folder.path().join("data");
        let older = video_memory::VideoMemory { used_mb: 1, budget_mb: 2, samples: 99, ..Default::default() };
        let start = Instant::now();
        for (kind, lines, kept) in [(Kind::Play, 20, Some((6000, 7000, 20))), (Kind::Play, 5, None), (Kind::Shaders, 20, None)] {
            stats::save(folder.path(), &stats::Stats { video_memory: Some(older.clone()), ..Default::default() }).unwrap();
            let mut taken = Taken::new(kind, folder.path(), start);
            taken.read_identity(&config, |_, _| identity());
            taken.watch_memory(&config);
            let saves = (1..=lines).filter(|&i| taken.memory((6000, 7000), start + Duration::from_secs(i * 5), 50 + i)).count();
            assert_eq!(saves, if kept.is_some() { 2 } else { 0 }, "{kind:?}: written twice a minute, not at each line");
            taken.time(false, 900);
            let measured = taken.record.unwrap().1.video_memory.unwrap();
            match kept {
                Some((used, budget, samples)) => {
                    assert_eq!((measured.used_mb, measured.budget_mb, measured.samples), (used, budget, samples));
                    assert_eq!((measured.gpu.as_str(), measured.driver.as_str(), measured.at), ("RTX", "572.16", 70));
                }
                None => assert_eq!(measured, older, "{kind:?}, {lines} lines"),
            }
        }
    }

    /// PLAY and Prepare shaders (Compile only, Compile now) mark the record made, so both read the identity it is
    /// marked for when they start; the NVIDIA profile step has no record and reads nothing (the exe is not hashed).
    #[test]
    fn play_and_compile_only_runs_read_the_identity_the_profile_step_does_not() {
        let folder = tempfile::tempdir().unwrap();
        for (kind, reads) in [(Kind::Play, true), (Kind::Shaders, true), (Kind::Profile, false)] {
            let mut taken = Taken::new(kind, folder.path(), Instant::now());
            let mut read = false;
            taken.read_identity(&Config::default(), |_, _| {
                read = true;
                identity()
            });
            assert_eq!((read, taken.identity.is_some()), (reads, reads), "{kind:?}");
        }
    }

    /// A config whose advanced options name a cache folder other than the configured one.
    fn typed_cache_config() -> Config {
        let mut config = Config::default();
        config.paths.leonida_exe = PathBuf::from(r"C:\game\leonida.exe");
        config.paths.cache_dir = PathBuf::from(r"C:\configured");
        config.launch.advanced = r"LEONIDA_CACHE_DIR=D:\typed".to_owned();
        config
    }

    /// A run's record is marked made for the cache folder the run uses: the identity is read for the folder typed in
    /// the advanced options, not the configured one.
    #[test]
    fn a_runs_record_is_marked_for_the_cache_folder_the_run_uses() {
        let folder = tempfile::tempdir().unwrap();
        let mut taken = Taken::new(Kind::Play, folder.path(), Instant::now());
        let mut asked = None;
        taken.read_identity(&typed_cache_config(), |exe, cache| {
            asked = Some((exe.to_owned(), cache.to_owned()));
            identity()
        });
        assert_eq!(asked, Some((PathBuf::from(r"C:\game\leonida.exe"), PathBuf::from(r"D:\typed"))));
    }

    /// `prepare_status` reads the pipelines' state in the cache folder the run uses: its identity is asked for the
    /// folder typed in the advanced options, and the state is the record's against that identity.
    #[test]
    fn the_pipelines_state_is_read_in_the_cache_folder_the_run_uses() {
        let base = tempfile::tempdir().unwrap();
        let record = stats::Stats {
            prepared_for: Some(stats::PreparedFor {
                exe_sha256: "aa".into(),
                gpu: "RTX".into(),
                driver: "572.16".into(),
                cache_dir: r"D:\typed".into(),
                direct3d: String::new(),
            }),
            ..Default::default()
        };
        stats::save(base.path(), &record).unwrap();
        let mut asked = None;
        let state = prepare_state_now(base.path(), &typed_cache_config(), |exe, cache| {
            asked = Some((exe.to_owned(), cache.to_owned()));
            stats::Identity { cache_dir: Some(cache.to_owned()), ..identity() }
        });
        assert_eq!(asked, Some((PathBuf::from(r"C:\game\leonida.exe"), PathBuf::from(r"D:\typed"))));
        // The typed folder does not exist here: nothing a first start leaves is in it.
        assert_eq!(state, stats::PrepareState::NotPrepared);
        let configured = prepare_state_now(base.path(), &Config::default(), |_, _| identity());
        assert_eq!(configured, stats::PrepareState::Prepared, "no folder known: the record decides");
    }

    /// Whether the record is marked made after each line, then when play began after each.
    fn marked_and_from(got: &[Played]) -> (Vec<bool>, Vec<u64>) {
        got.iter().map(|(_, _, marked, from)| (*marked, *from)).unzip()
    }

    /// The recorded first start's shape on to its end: after the summary leonida.exe keeps the pipelines just made as
    /// pipeline blobs (one more process), then says "The pipeline list is made".
    const FIRST_START_TO_ITS_END: [&str; 9] = [
        "First start with this pipeline list: every pipeline is made now.",
        "@progress shaders 54321 54321 0",
        "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
        "@progress pipelines 12345 12345 0",
        "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
        "12345 pipelines through the pipeline blobs (kept there, or passed over: kept already)",
        "1000 of 12345 through the pipeline blobs, 12 s",
        "12345 of 12345 kept as pipeline blobs, in 36 s",
        "The pipeline list is made: later starts make only what is missing.",
    ];

    /// The summary's count is the list's: the whole list made, and the bar full.
    #[test]
    fn a_first_starts_bar_stays_full_through_its_blob_step_until_the_list_is_made() {
        let full = Some(("@pipelines 0".to_owned(), Some(12345), Some(12345)));
        assert_eq!(
            statuses(Kind::Play, &FIRST_START_TO_ITS_END),
            vec![
                Some(("@note First start with this pipeline list: every pipeline is made now.".to_owned(), None, None)),
                Some(("@shaders 0".to_owned(), Some(54321), Some(54321))),
                Some(("@pipelines 0".to_owned(), Some(0), Some(12345))),
                // The last progress line: the bar full.
                full.clone(),
                // The summary: nothing left to make, its own count (the whole list).
                full,
                None,
                None,
                None,
                Some((String::new(), None, None)),
            ]
        );
    }

    /// A first start whose precompile made fewer than its list (a round its processes ended early, an interrupt): the
    /// bar shows the count its summary gives (warm.rs), not a full bar, and not the last progress line's count, which
    /// can be a throttled tick behind (both count the pipelines made: one that ended its process is in neither).
    #[test]
    fn a_first_starts_summary_shows_the_count_it_made() {
        let got = statuses(
            Kind::Play,
            &[
                "First start with this pipeline list: every pipeline is made now.",
                "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
                "@progress pipelines 6100 12345 900",
                "6200 made in 700 s (3 have no host pipeline, 2 ended their process); ms each: median 4.0",
                "6200 pipelines through the pipeline blobs (kept there, or passed over: kept already)",
            ],
        );
        assert_eq!(
            got[2..],
            [
                Some(("@pipelines 900".to_owned(), Some(6100), Some(12345))),
                Some(("@pipelines 0".to_owned(), Some(6200), Some(12345))),
                None,
            ]
        );
    }

    /// A whole precompile whose last progress tick was throttled still ends with a full bar: its summary's count is the
    /// list's. A count past the list (never written) is held at the list's.
    #[test]
    fn a_whole_precompiles_summary_fills_the_bar_and_never_goes_past_it() {
        let run = |made: &str| {
            let summary =
                format!("{made} made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0");
            let lines = [
                "First start with this pipeline list: every pipeline is made now.",
                "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
                "@progress pipelines 12212 12345 1",
                summary.as_str(),
            ];
            statuses(Kind::Play, &lines)[3].clone()
        };
        let full = Some(("@pipelines 0".to_owned(), Some(12345), Some(12345)));
        assert_eq!(run("12345"), full);
        assert_eq!(run("13000"), full);
    }

    #[test]
    fn a_first_start_is_marked_made_when_the_list_is_made_not_at_its_summary() {
        assert_eq!(marks(&FIRST_START_TO_ITS_END), [false, false, false, false, false, false, false, false, true]);
    }

    /// The loop's step for each line ([`Taken::line`]) on the recorded first start to its end: the record is marked
    /// made (and saved and told) and play begins at "The pipeline list is made", not at the summary before the
    /// pipeline-blob step.
    #[test]
    fn the_loop_marks_a_first_start_made_and_begins_its_play_when_the_list_is_made() {
        let (got, _) = played(Kind::Play, &FIRST_START_TO_ITS_END);
        let (marked, from) = marked_and_from(&got);
        assert_eq!(marked, [false, false, false, false, false, false, false, false, true]);
        assert_eq!(from, [0, 0, 0, 0, 0, 0, 0, 0, 9]);
        assert_eq!(got[8], (Some((String::new(), None, None)), true, true, 9));
    }

    /// Outside a first start the loop's step still ends at the summary: marked made there, and play begins there.
    #[test]
    fn outside_a_first_start_the_loop_begins_play_at_the_summary() {
        let (got, _) = played(
            Kind::Play,
            &[
                "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
                "@progress pipelines 12345 12345 0",
                "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
                "12345 pipelines through the pipeline blobs (kept there, or passed over: kept already)",
            ],
        );
        assert_eq!(marked_and_from(&got), (vec![false, false, true, true], vec![0, 0, 3, 3]));
    }

    /// Play begins at the end of the run's first precompile: a later line that would end one (a summary the game
    /// prints while playing) does not move it, or the time played before it would be lost.
    #[test]
    fn play_counts_from_the_first_precompile_end_only() {
        let (got, _) = played(
            Kind::Play,
            &[
                "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
                "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
                "60 fps, 16.6 ms/frame",
                "120 made in 3 s (0 have no host pipeline, 0 ended their process); ms each: median 4.0",
            ],
        );
        assert_eq!(marked_and_from(&got).1, vec![0, 2, 2, 2]);
        let again = ["The pipeline list is made: later starts make only what is missing."];
        let (got, _) = played(Kind::Play, &[&FIRST_START_TO_ITS_END[..], &again[..]].concat());
        assert_eq!(got.last().map(|(_, _, _, from)| *from), Some(9));
    }

    /// A run stopped or crashed while its precompile ran never played: it gives no time played (the precompile is not
    /// play), whichever note started that precompile, or its known line outside a first start. A run with nothing to
    /// make plays from its start.
    #[test]
    fn a_run_whose_precompile_never_ended_played_nothing() {
        let end = Instant::now() + Duration::from_secs(600);
        let known = "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes";
        for first in PRECOMPILE_NOTES {
            let (_, taken) = played(Kind::Play, &[first, known, "@progress pipelines 6200 12345 900"]);
            assert_eq!(taken.played_secs(end), None, "{first}");
        }
        let (_, taken) = played(Kind::Play, &[known, "@progress pipelines 6200 12345 900"]);
        assert_eq!(taken.played_secs(end), None);
        for nothing in [
            "pipelines: the list was made before, nothing to make (12 ms)",
            "12345 pipelines known, 12345 made before (a list), 0 bad; 0 to make, 14 processes",
        ] {
            let (_, taken) = played(Kind::Play, &[nothing]);
            assert!(taken.played_secs(end).is_some_and(|secs| secs >= 590), "{nothing}");
        }
    }

    /// A game restarted from inside the game inherits the pipes: they are read on once the run no longer listens.
    #[test]
    fn output_nobody_takes_any_more_is_still_read_to_its_end() {
        let (send, receive) = mpsc::channel();
        drop(receive);
        let mut pipe = std::io::Cursor::new(b"a line of the game\n".repeat(10_000));
        read_lines(&mut pipe, "stdout", send);
        assert_eq!(pipe.position(), pipe.get_ref().len() as u64);
    }

    /// The lines of a first start whose precompile made part of its list, then ended on `note`.
    fn cut_short(note: &str) -> [&str; 5] {
        cut_short_after(PRECOMPILE_NOTES[0], note)
    }

    /// first_start.rs `ensure`'s notes that start a precompile (made-up endings): the first one with this list, the
    /// one made again (a new driver, among others), and the one for pipelines the game met while playing.
    const PRECOMPILE_NOTES: [&str; 3] = [
        "First start with this pipeline list: every pipeline is made now.",
        "The pipeline list's precompile runs again (made here for another driver).",
        "pipelines: the game met pipelines while playing that are not made yet: 12",
    ];

    /// [`cut_short`] after the note `first` (one of [`PRECOMPILE_NOTES`]).
    fn cut_short_after<'a>(first: &'a str, note: &'a str) -> [&'a str; 5] {
        [
            first,
            "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
            "@progress pipelines 6200 12345 900",
            "6200 made in 700 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
            note,
        ]
    }

    /// first_start.rs `note_end`'s two notes when a first start's precompile did not make its list.
    const NOT_MADE: [&str; 2] = [
        "The pipeline list's precompile failed (3 pipelines not made); the next start tries again.",
        "The pipeline list's precompile was stopped: the next start goes on.",
    ];

    /// A first start whose precompile failed or was stopped: its note ends the precompile (the game goes on: the
    /// interface stops saying compiling, and a crash after the title's first frame does not count the precompile as
    /// played), but nothing is marked made.
    #[test]
    fn a_failed_or_stopped_first_start_ends_at_its_note_with_nothing_made() {
        for note in NOT_MADE {
            let (got, _) = played(Kind::Play, &cut_short(note));
            assert_eq!(marked_and_from(&got), (vec![false; 5], vec![0, 0, 0, 0, 5]), "{note}");
            assert_eq!(got[4].0, Some((String::new(), None, None)), "{note}");
        }
    }

    /// Compile only and PC SETUP's Compile now (Prepare shaders) run the same first-start step: the record is marked
    /// made when the list is made (not at the summary, before the pipeline-blob step), and its "" changes nothing on
    /// screen (the interface reads "" under PLAY only).
    #[test]
    fn a_compile_only_run_marks_the_pipelines_made_when_the_list_is_made() {
        let (got, _) = played(Kind::Shaders, &FIRST_START_TO_ITS_END);
        let (marked, _) = marked_and_from(&got);
        assert_eq!(marked, [false, false, false, false, false, false, false, false, true]);
        assert_eq!(got[4].0, Some(("@pipelines 0".to_owned(), Some(12345), Some(12345))));
        assert_eq!(got[8].0, Some((String::new(), None, None)));
    }

    /// The native engine makes the game's shaders and its own pipelines first, in lines of the form the bar reads; play
    /// counts from the game's start, and the record of the usual engine's pipelines is not touched.
    #[test]
    fn a_native_start_fills_the_bar_and_plays_from_its_own_begin() {
        let lines = [
            "native engine  asked for (LEONIDA_NATIVE=1)",
            "native: the game's shaders are made ready for this card, once: this takes minutes",
            "@progress shaders 14000 28000 170",
            "@progress pipelines 100 9000 1000",
            "native: the game begins",
            "a line of the game",
        ];
        let (got, taken) = played(Kind::Play, &lines);
        let shown: Vec<_> = got.iter().map(|one| one.0.clone()).collect();
        assert_eq!(
            shown,
            [
                None,
                Some(("@shaders 0".to_owned(), None, None)),
                Some(("@shaders 170".to_owned(), Some(14_000), Some(28_000))),
                Some(("@pipelines 1000".to_owned(), Some(100), Some(9000))),
                Some((String::new(), None, None)),
                None,
            ]
        );
        assert_eq!(marked_and_from(&got), (vec![false; 6], vec![0, 0, 0, 0, 5, 5]));
        assert!(taken.play_began && !taken.precompiling);
        // One stopped before it was ready played nothing.
        let (_, taken) = played(Kind::Play, &lines[..4]);
        assert!(taken.precompiling);
    }

    /// The native engine could not: the reason goes to the interface at once, and the usual start follows.
    #[test]
    fn a_native_start_that_could_not_be_says_why() {
        let mut status = active(Kind::Play);
        let mut taken = Taken::new(Kind::Play, tempfile::tempdir().unwrap().path(), Instant::now());
        for line in ["native engine  asked for (LEONIDA_NATIVE=1)", "@progress shaders 5 10 9"] {
            taken.line(&mut status, Instant::now(), line);
        }
        let line = "native engine  not used: the game is running already. The usual engine starts (LEONIDA_NATIVE)";
        assert!(taken.line(&mut status, Instant::now(), line).0.is_some());
        assert_eq!(status.native_unused.as_deref(), Some("the game is running already"));
        assert!(!status.native && !taken.precompiling && status.total.is_none());
        // Its bad end is that of the native engine, with Windows' own code.
        taken.line(&mut status, Instant::now(), "native: the game ended with exit code: 0xc0000005: a crash at nvwgf2umx.dll+0x12ab");
        assert!(status.native);
        let fault = vec![native_engine::fault(Some(0xC000_0005_u32 as i32), "a crash at nvwgf2umx.dll+0x12ab").unwrap()];
        let report = RunReport { fault, native: Some(Some(0xC000_0005_u32 as i32)), ..exited(1) };
        assert_eq!(crash_reason(report.code(), false), CrashReason::AccessViolation);
        let crash = report.crash(Kind::Play).unwrap();
        assert_eq!(crash.in_driver().as_deref(), Some("nvwgf2umx.dll"));
        assert_eq!(crash, exited_like(&report).unwrap().by_native(true));
        // Closed by Windows for not responding, it is not sent to Compile only, which is the usual engine's.
        let hung = |native| {
            let report = RunReport { native, ..exited(0xCFFF_FFFF) };
            diagnose_exit(Kind::Play, &report, Path::new("nowhere"), Path::new("nowhere"))
        };
        assert_eq!(hung(Some(Some(0xCFFF_FFFF_u32 as i32))), NATIVE_NOT_RESPONDING);
        // (Elsewhere a process ends with eight bits of its code, and nothing tells that it hung.)
        #[cfg(windows)]
        assert!(hung(None).contains("Compile only"));
    }

    /// Bytes that memory did not keep say more of a crash than the place it happened in, but not of an end with a reason of its own.
    #[test]
    fn a_crash_with_damaged_memory_is_told_as_that() {
        let temp = tempfile::tempdir().unwrap();
        let end = |code: u32, memory_damaged| {
            let mut status = active(Kind::Play);
            let fault = vec!["unhandled exception 0xc0000005 at nvwgf2umx.dll+0x12ab".to_owned()];
            let report = RunReport { memory_damaged, fault, native: Some(Some(code as i32)), ..exited(1) };
            (run_end(Kind::Play, false, Ok(report), None, &mut status, temp.path(), temp.path()), status.reason)
        };
        let (message, reason) = end(0xC000_0005, true);
        assert!(message == DAMAGED_MEMORY && reason == Some(CrashReason::DamagedMemory), "{message}");
        let (message, reason) = end(0xC000_0005, false);
        assert!(message.contains("NVIDIA") && reason == Some(CrashReason::AccessViolation), "{message}");
        assert_eq!(end(NOT_RESPONDING, true).1, Some(CrashReason::NotResponding));
        assert_eq!(end(78, true).1, Some(CrashReason::UnsupportedGpu));
    }

    /// A player's game ended a moment after its engine had called a file damaged, and the advice was on frame generation.
    #[test]
    fn a_damaged_file_of_the_game_is_named_before_any_other_advice() {
        let temp = tempfile::tempdir().unwrap();
        let fault = |place: &str| vec![format!("unhandled exception 0xc0000005 at {place}")];
        let end = |report: RunReport| {
            let mut status = active(Kind::Play);
            let report = RunReport { damaged_file: Some("a b.rpf".into()), mods: vec!["one".into()], ..report };
            let asks = asks_the_calls(Kind::Play, &report);
            let message = run_end(Kind::Play, false, Ok(report), None, &mut status, temp.path(), temp.path());
            (message, status, asks)
        };
        let native = |code: u32| RunReport { native: Some(Some(code as i32)), unlocker: true, ..exited(1) };
        for report in [
            RunReport { fault: fault("game.exe+0x10"), vendor: Some(0x1002), ..native(0xC000_0005) },
            RunReport { fault: fault("nvwgf2umx.dll+0x10"), memory_damaged: true, ..native(0xC000_0005) },
            RunReport { fault: vec!["unhandled exception 0x80000003 at game+0x2219650".into()], ..native(0x8000_0003) },
            RunReport { raised_clocks: Some("+1 / +2 MHz".into()), ..native(0x887A_0005) },
            RunReport { panic: Some("panicked at a.rs:1:2:".into()), ..native(101) },
            RunReport { error: Some("Error: a word".into()), ..exited(1) },
            native(0xE06D_7363),
            native(0xC000_0409),
            native(NOT_RESPONDING),
        ] {
            let code = report.code();
            let (message, status, asks) = end(report);
            assert_eq!(message, damaged_file_note("a b.rpf"), "{code:x?}");
            assert_eq!(status.damaged_file.as_deref(), Some("a b.rpf"), "{code:x?}");
            assert!(status.failed && status.mods.is_empty() && !asks, "{code:x?}: no mod is named beside it");
        }
        // What this PC cannot run at all has no use for a better file, and without one all is as before.
        let (message, status, asks) = end(native(78));
        assert!(message.contains("exit 78") && status.damaged_file.is_none() && asks, "{message}");
        // Nor where Windows gave the game no memory: the file may only have found no room to be unpacked in.
        let (message, status, _) = end(RunReport { fault: vec!["unhandled exception 0x80000003 at game+0x2219650".into()], memory_refused: true, ..native(0x8000_0003) });
        assert!(message == NO_MEMORY_LEFT && status.damaged_file.is_none(), "{message}");
        let whole = RunReport { mods: vec!["one".into()], ..native(0xC000_0005) };
        assert!(asks_the_calls(Kind::Play, &whole) && !asks_the_calls(Kind::Shaders, &whole) && !asks_the_calls(Kind::Play, &exited(0)));
        assert_eq!(blamed_mods(Kind::Play, &whole), ["one"]);
        assert!(by_damaged_file(&whole).is_none() && !diagnose_exit(Kind::Play, &whole, temp.path(), temp.path()).contains("damaged"));
        // It names the page and the button as they are named there.
        let note = damaged_file_note("a b.rpf");
        let words: std::collections::BTreeMap<String, String> = serde_json::from_str(include_str!("../../src/lib/i18n/locales/en.json")).unwrap();
        assert!(note.contains(&format!("press \"{}\"", words["setup.files.check"])) && note.contains(&words["nav.setup"]), "{note}");
        assert_eq!(serde_json::to_value(active(Kind::Play)).unwrap()["damagedFile"], serde_json::Value::Null);
    }

    /// MFG Unlocker is for NVIDIA's cards, and one that is off made no crash.
    #[test]
    fn mfg_unlocker_is_named_only_where_it_was_on_and_can_be() {
        let temp = tempfile::tempdir().unwrap();
        let said = |code: u32, tail: &str, vendor, unlocker| {
            let report = RunReport { native: Some(Some(code as i32)), fault: vec![tail.to_owned()], vendor, unlocker, ..exited(1) };
            diagnose_exit(Kind::Play, &report, temp.path(), temp.path())
        };
        let cases = [
            (0xC000_0005, "at game.exe+0x4e8b302", "access violation"),
            (0xC000_0005, "at nvwgf2umx.dll+0x10", "update your NVIDIA driver"),
            (0xC000_0005, "at MFGUnlocker.dll+0x10", "update your NVIDIA driver"),
            (0xE06D_7363, "in sl.interposer.dll", "It came from DLSS / Frame Generation"),
            (0xE06D_7363, "at game.exe+0x10", "Update your GPU driver, try"),
        ];
        for (code, tail, right) in cases {
            for (vendor, unlocker, named) in [
                (Some(0x10de), true, true),
                (None, true, true),
                (Some(0x10de), false, false),
                (None, false, false),
                (Some(0x1002), true, false),
                (Some(0x8086), true, false),
            ] {
                let said = said(code, tail, vendor, unlocker);
                assert!(said.contains(right), "{tail}: {said}");
                assert_eq!(said.contains("MFG"), named, "{tail}, {vendor:x?}, {unlocker}: {said}");
                assert!(!said.contains("  ") && !said.contains(": ,"), "{said}");
            }
        }
        // By the name its switch has.
        let words: std::collections::BTreeMap<String, String> = serde_json::from_str(include_str!("../../src/lib/i18n/locales/en.json")).unwrap();
        for (code, tail, _) in cases {
            assert!(said(code, tail, None, true).contains(&words["settings.upscaling.useMfgUnlocker.label"]), "{tail}");
        }
    }

    fn exited_like(report: &RunReport) -> Option<Crash> {
        RunReport { fault: report.fault.clone(), ..exited(0xC000_0005) }.crash(Kind::Play)
    }

    #[test]
    fn play_and_what_is_made_before_it_ask_for_the_native_engine_and_only_when_it_is_chosen() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        // (A Mac has no other.)
        assert_eq!(passed(&config, &root, native_engine::SWITCH).is_some(), cfg!(target_os = "macos"));
        config.launch.engine = native_engine::NATIVE.into();
        assert_eq!(passed(&config, &root, native_engine::SWITCH).as_deref(), Some("1"));
        assert_eq!(env_value(&question_env(&config, &root).unwrap(), native_engine::SWITCH), None);
        config.launch.advanced = "LEONIDA_NATIVE_PRELOAD_JOBS=4".into();
        let shaders = |config: &Config| prepare_env(config, &root, Kind::Shaders).unwrap();
        assert!(native_engine::is_asked(&shaders(&config)));
        assert_eq!(env_value(&shaders(&config), "LEONIDA_NATIVE_PRELOAD_JOBS").as_deref(), Some("4"));
        // What is typed goes over it.
        config.launch.advanced = "LEONIDA_NATIVE=0".into();
        assert!(!native_engine::is_asked(&shaders(&config)));
        assert!(!native_engine::is_asked(&prepare_command(&config, &root, Kind::Play).unwrap()));
        config.launch.engine = "another".into();
        assert!(config.validate().is_err());
    }

    /// A Compile only run that finds the list made before marks the record (the check line).
    #[test]
    fn a_compile_only_run_with_nothing_to_make_marks_the_pipelines_made() {
        let (got, _) = played(Kind::Shaders, &["pipelines: the list was made before, nothing to make (12 ms)"]);
        assert!(got[0].2);
    }

    /// A Compile only run whose precompile failed or was stopped before the list was made marks nothing.
    #[test]
    fn a_compile_only_run_failed_or_stopped_marks_nothing() {
        for note in NOT_MADE {
            let (got, _) = played(Kind::Shaders, &cut_short(note));
            assert!(got.iter().all(|(_, _, marked, _)| !marked), "{note}");
        }
    }

    /// A run whose leonida.exe exited with `code` (nothing else said).
    fn exited(code: u32) -> RunReport {
        #[cfg(windows)]
        let exit = std::os::windows::process::ExitStatusExt::from_raw(code);
        #[cfg(unix)]
        let exit = std::os::unix::process::ExitStatusExt::from_raw((code as i32) << 8);
        RunReport { exit, unknown_prepare: false, compatibility_mode: false, panic: None, panic_said: None, fault: Vec::new(), removed: None, raised_clocks: None, card_lost: false, memory_refused: false, memory_damaged: false, damaged_file: None, unlocker: false, frames: Vec::new(), words: Vec::new(), chance: None, error: None, causes: Vec::new(), mods: Vec::new(), vendor: None, native: None }
    }

    /// A pool that ran full where Windows gave no memory is not the settings' fault, and one that ran full by itself is not Windows'.
    #[test]
    fn a_full_pool_without_memory_from_windows_names_the_page_file() {
        let temp = tempfile::tempdir().unwrap();
        let said = |code, at: &str, memory_refused| {
            let fault = vec![format!("unhandled exception 0x80000003 at game+{at} in thread 1")];
            diagnose_exit(Kind::Play, &RunReport { memory_refused, fault, ..exited(code) }, temp.path(), temp.path())
        };
        #[cfg(windows)]
        assert_eq!(said(0x8000_0003, "0x2219650", true), NO_MEMORY_LEFT);
        assert!(NO_MEMORY_LEFT.contains(if cfg!(target_os = "linux") { "Swap" } else { "PC Setup" }));
        assert_ne!(said(0x8000_0003, "0x2219650", false), NO_MEMORY_LEFT);
        assert_ne!(said(0x8000_0003, "0x1ce6e13", true), NO_MEMORY_LEFT);
        assert_ne!(said(0xC000_0005, "0x2219650", true), NO_MEMORY_LEFT);
    }

    /// Wine keeps eight bits of a crash's code: what the game said before it ended tells which crash it was, and a
    /// code that agrees with nothing it said stays as it is.
    #[test]
    fn a_crash_keeps_its_whole_code_under_wine() {
        let fault = |code: &str| format!("unhandled exception {code} at leonida-image-1.dll+0x10");
        let whole = |code: i32, fault: Option<&str>, card_lost| whole_code(code, fault, card_lost) as u32;
        assert_eq!(whole(5, Some(&fault("0xc0000005")), false), 0xC000_0005);
        assert_eq!(whole(5, None, true), 0x887A_0005);
        assert_eq!(whole(3, Some(&fault("0x80000003")), false), 0x8000_0003);
        assert_eq!(whole(0x63, Some(&fault("0xe06d7363")), false), 0xE06D_7363);
        assert_eq!(whole(9, None, false), 0xC000_0409);
        for code in [0, 1, 5, 41, 78, 101] {
            assert_eq!(whole(code, None, false), code as u32);
        }
        assert_eq!(whole(1, Some(&fault("0xc0000005")), true), 1);
    }

    /// The same for a real run's end: its exit status has eight bits on Linux and all of them on Windows.
    #[test]
    fn a_runs_crash_is_named_from_its_end_on_every_system() {
        let temp = tempfile::tempdir().unwrap();
        let end = |report: RunReport| {
            let mut status = active(Kind::Play);
            let message = run_end(Kind::Play, false, Ok(report), None, &mut status, temp.path(), temp.path());
            (message, status.reason.unwrap())
        };
        let fault = vec!["unhandled exception 0xc0000005 at a.dll+0x1".to_owned()];
        let (message, reason) = end(RunReport { fault, ..exited(0xC000_0005) });
        assert_eq!(reason, CrashReason::AccessViolation);
        assert!(message.contains("0xC0000005"), "{message}");
        let (message, reason) = end(RunReport { card_lost: true, ..exited(0x887A_0005) });
        assert_eq!(reason, CrashReason::DeviceLost);
        assert!(message.contains("0x887A0005"), "{message}");
        let (message, reason) = end(exited(0xC000_0409));
        assert_eq!(reason, CrashReason::FailFast);
        assert!(message.contains("0xC0000409"), "{message}");
        #[cfg(target_os = "linux")]
        assert!(message.contains("vm.max_map_count") && !message.contains("Windows"), "{message}");
    }

    /// What the game gave up with is what the player is told, on the exit codes it gives up with, whole and with its
    /// causes; a crash keeps the words of its own code.
    #[test]
    fn the_games_own_last_words_are_told_when_it_gave_up() {
        let temp = tempfile::tempdir().unwrap();
        let end = |report: RunReport| {
            let mut status = active(Kind::Play);
            let message = run_end(Kind::Play, false, Ok(report), None, &mut status, temp.path(), temp.path());
            (message, status.said, status.reason)
        };
        let card = "the graphics card of this PC cannot run the game: it has no mesh shaders (SM 6.6). This PC: A card, driver 1.2.";
        for (code, reason) in [(78, CrashReason::UnsupportedGpu), (1, CrashReason::Other)] {
            let (message, said, why) = end(RunReport { error: Some(format!("Error: {card}")), ..exited(code) });
            assert_eq!((said.as_deref(), why), (Some(card), Some(reason)));
            assert!(message.contains(card) && !message.contains("Ray Tracing"), "{message}");
        }
        let causes = vec!["Access is denied.".to_owned()];
        let (_, said, _) = end(RunReport { error: Some("Error: the file could not be read".into()), causes, ..exited(1) });
        assert_eq!(said.as_deref(), Some("the file could not be read: Access is denied."));
        // An older game says nothing: its code's sentence, as before.
        let (message, said, _) = end(exited(78));
        assert!(said.is_none() && message.contains("Ray Tracing"), "{message}");
        // A crash after an error the game went on from.
        for report in [
            RunReport { error: Some("Error: a sound was not found".into()), ..exited(0xC000_0005) },
            RunReport { error: Some("Error: a sound was not found".into()), panic: Some("panicked at a.rs:1:2:".into()), ..exited(101) },
        ] {
            let (message, said, _) = end(report);
            assert!(said.is_none() && !message.contains("sound"), "{message}");
        }
    }

    /// Raised clocks are told where the card was lost, and only there.
    #[test]
    fn an_overclocked_card_that_was_lost_is_told_so() {
        let temp = tempfile::tempdir().unwrap();
        let end = |code: u32| {
            let mut status = active(Kind::Play);
            // (The exit code keeps eight bits on Linux: what the game said tells there that the card was lost.)
            let card_lost = code == 0x887A_0005;
            let report = RunReport { raised_clocks: Some("+250 / +1000 MHz".into()), card_lost, ..exited(code) };
            (run_end(Kind::Play, false, Ok(report), None, &mut status, temp.path(), temp.path()), status.raised_clocks)
        };
        let (message, clocks) = end(0x887A_0005);
        assert!(message.ends_with("The card is overclocked (+250 / +1000 MHz, core and memory): set it back to 0 before anything else."), "{message}");
        assert_eq!(clocks.as_deref(), Some("+250 / +1000 MHz"));
        let (message, clocks) = end(0xC000_0005);
        assert!(clocks.is_none() && !message.contains("overclocked"), "{message}");
    }

    /// The reason a first start gives for its list not made, whole, as the four lines of first_start.rs write it.
    #[test]
    fn why_the_list_was_not_made_is_kept() {
        let room = "drive C: lacks 3.2 GB for the shaders";
        for (line, why) in [
            (format!("The pipeline list's precompile could not be set up ({room}): the game starts without it and makes some pipelines while playing. Free 3.2 GB on drive C:, then start the game again: they are then made before it."), Some(room)),
            (format!("The pipeline list's precompile failed ({room}): what is made is kept. Free 3.2 GB on drive C:, then start the game again: it goes on from there."), Some(room)),
            ("The pipeline list's precompile failed (no card (os error 5)); the next start tries again.".into(), Some("no card (os error 5)")),
            (NOT_STARTED[0].into(), Some("no sample device")),
            (NOT_STARTED[1].into(), Some("sample error")),
            (GAVE_UP.into(), None),
            ("The pipeline list's precompile was stopped: the next start goes on.".into(), None),
            ("The pipeline list is made: later starts make only what is missing.".into(), None),
        ] {
            assert_eq!(unmade_why(&line), why, "{line}");
            for kind in [Kind::Play, Kind::Shaders] {
                let mut status = active(kind);
                let temp = tempfile::tempdir().unwrap();
                Taken::new(kind, temp.path(), Instant::now()).line(&mut status, Instant::now(), &line);
                assert_eq!(status.unmade_why.as_deref(), why, "{line}");
            }
        }
    }

    /// The causes under an error, as anyhow prints them: numbered when there are several.
    #[test]
    fn the_causes_under_an_error_are_kept() {
        let read = |lines: &[&str]| {
            let mut causes = None;
            lines.iter().for_each(|line| take_cause(&mut causes, line));
            causes.unwrap_or_default()
        };
        assert_eq!(read(&["", "Caused by:", "    0: no table: of it", "    1: Access is denied."]), ["no table: of it", "Access is denied."]);
        assert_eq!(read(&["", "Caused by:", "    Access is denied."]), ["Access is denied."]);
        assert!(read(&["    an indented line", "at the end"]).is_empty());
    }

    /// What a run of `kind` whose leonida.exe said `lines` then exited with code 0 says at its end (`cancelled`: the
    /// player stopped it), and whether the run is a failed one.
    fn end_after(kind: Kind, lines: &[&str], cancelled: bool) -> (String, bool) {
        let (_, taken) = played(kind, lines);
        let temp = tempfile::tempdir().unwrap();
        let mut status = active(kind);
        let message = run_end(kind, cancelled, Ok(exited(0)), taken.unmade, &mut status, temp.path(), temp.path());
        (message, status.failed)
    }

    /// first_start.rs's note when the list failed twice before: no precompile runs.
    const GAVE_UP: &str = "The pipeline list's precompile failed twice on this PC: the game starts without it (some pipelines are made while playing).";

    /// first_start.rs's notes when the list's precompile could not be set up (`ensure`) or its process not started
    /// (`start_and_wait`, PLAY's own), with made-up reasons: no precompile ran, the game starts without it.
    const NOT_STARTED: [&str; 2] = [
        "The pipeline list's precompile could not be set up (no sample device); the game starts without it.",
        "The pipeline list's precompile could not be started (sample error); the game starts without it.",
    ];

    /// Compile only and Compile now whose first start left the list unmade: leonida.exe exits well all the same, and
    /// the end says how (failed, stopped, given up) in place of "finished". It is not a failed run: nothing crashed,
    /// and a stop is not a failure.
    #[test]
    fn a_compile_only_run_that_left_the_list_unmade_ends_saying_how() {
        assert_eq!(end_after(Kind::Shaders, &cut_short(NOT_MADE[0]), false), (SHADERS_FAILED.to_owned(), false));
        assert_eq!(end_after(Kind::Shaders, &cut_short(NOT_MADE[1]), false), (SHADERS_STOPPED.to_owned(), false));
        // Given up: it says what makes the game try again (first_start.rs returns before any precompile until the list's
        // id changes: the driver, the pipeline list; or the note goes with the shader cache).
        let gave_up = "Prepare Shaders ended: the pipeline list's precompile failed twice on this PC; it is not tried \
                       again until the driver or the pipeline list changes, or the shader cache is cleared";
        assert_eq!(end_after(Kind::Shaders, &[GAVE_UP], false), (gave_up.to_owned(), false));
        let not_started = "Prepare Shaders ended: the pipeline list's precompile could not start";
        for note in NOT_STARTED {
            assert_eq!(end_after(Kind::Shaders, &[note], false), (not_started.to_owned(), false), "{note}");
        }
    }

    /// A Compile only run that made the list still says it finished, and one the player stopped says so first.
    #[test]
    fn a_compile_only_run_that_made_the_list_or_that_the_player_stopped_ends_as_before() {
        let finished = ("Prepare Shaders finished".to_owned(), false);
        assert_eq!(end_after(Kind::Shaders, &FIRST_START_TO_ITS_END, false), finished);
        assert_eq!(end_after(Kind::Shaders, &cut_short(NOT_MADE[0]), true), ("Operation canceled".to_owned(), false));
    }

    /// PLAY keeps its own end: after the note the game ran (the precompile's word stays in the Output panel).
    #[test]
    fn a_play_run_whose_first_start_left_the_list_unmade_ends_as_play() {
        for lines in [&cut_short(NOT_MADE[0])[..], &[GAVE_UP], &NOT_STARTED[..1], &NOT_STARTED[1..]] {
            assert_eq!(end_after(Kind::Play, lines, false), ("Play finished".to_owned(), false));
        }
    }

    /// A Compile only run starts no game: PLAY's times (the game's start and end) are not taken.
    #[test]
    fn a_compile_only_run_never_takes_plays_times() {
        let (_, mut taken) = played(Kind::Shaders, &MADE_UP_FIRST_START);
        assert!(!taken.time(true, 1_000));
        assert!(!taken.time(false, 2_000));
        let record = taken.record.map(|(_, record)| record).unwrap_or_default();
        assert_eq!((record.last_start_at, record.last_stop_at), (None, None));
        // PLAY takes them.
        let (_, mut taken) = played(Kind::Play, &MADE_UP_FIRST_START);
        assert!(taken.time(true, 1_000));
        let record = taken.record.map(|(_, record)| record).unwrap_or_default();
        assert_eq!(record.last_start_at, Some(1_000));
    }

    /// A first start to its end, with made-up counts: 61234 pipelines made in 845 s, their blobs kept in 21 s.
    const MADE_UP_FIRST_START: [&str; 7] = [
        "First start with this pipeline list: every pipeline is made now.",
        "@progress shaders 3000 3000 0",
        "61234 pipelines known, 0 made before (a list), 0 bad; 61234 to make, 8 processes",
        "@progress pipelines 61234 61234 0",
        "61234 made in 845 s (2 have no host pipeline, 0 ended their process); ms each: median 3.0",
        "61234 of 61234 kept as pipeline blobs, in 21 s",
        "The pipeline list is made: later starts make only what is missing.",
    ];

    /// An older record, with made-up counts and times: 1234 pipelines, a first preparation of 1000 s that ended at 100,
    /// a game from 500 to 600.
    fn older_record() -> stats::Stats {
        stats::Stats {
            known: Some(1234),
            made_before: Some(1234),
            bad: Some(0),
            ready: Some(1234),
            last_check_secs: Some(3.0),
            last_full_precompile_secs: Some(1000.0),
            last_full_precompile_at: Some(100),
            last_full_precompile_made: Some(1234),
            last_start_at: Some(500),
            last_stop_at: Some(600),
            last_pictures: None,
            video_memory: None,
            prepared_for: None,
        }
    }

    /// A Compile only run records the precompile it ran, as a PLAY whose first start said the same lines does: the
    /// pipelines known and ready, how long the whole precompile took and when it ended. An older record's counts and
    /// first preparation are replaced (PC SETUP's Shaders row reads them); PLAY's times, from an earlier game, stay.
    #[test]
    fn a_compile_only_run_records_the_precompile_it_ran() {
        let older = older_record();
        let record = |kind| played_over(kind, &older, &MADE_UP_FIRST_START).1.record.map(|(_, record)| record);
        let compiled = record(Kind::Shaders).unwrap_or_default();
        assert_eq!((compiled.known, compiled.made_before, compiled.ready), (Some(61234), Some(0), Some(61234)));
        assert_eq!((compiled.last_full_precompile_secs, compiled.last_full_precompile_made), (Some(845.0), Some(61234)));
        assert!(compiled.last_full_precompile_at.is_some_and(|at| at > 100), "{compiled:?}");
        assert_eq!((compiled.last_start_at, compiled.last_stop_at), (Some(500), Some(600)));
        assert!(compiled.prepared_for.is_some());
        // The same as PLAY's first start over the same lines (its game's times come later, from `time`); the ends'
        // Unix times are left out (the two runs may straddle a second).
        let without_end = |record: stats::Stats| stats::Stats { last_full_precompile_at: None, ..record };
        assert_eq!(without_end(compiled), without_end(record(Kind::Play).unwrap_or_default()));
    }

    /// A first start cut short prints its summary ("6200 made in 700 s") before its failed or stopped note: the summary
    /// is not the full precompile, and its count is not the pipelines ready. PLAY and Compile only keep the older
    /// record's pipelines ready and first preparation (PC SETUP's Shaders row reads them), whichever note started the
    /// precompile (the first with this list, a new driver's, one for pipelines met while playing); a whole first start
    /// records them when its list is made, not at its summary (nothing is saved or told there).
    #[test]
    fn a_first_start_cut_short_keeps_the_older_pipelines_ready_and_first_preparation() {
        let older = older_record();
        let kept = |record: &stats::Stats| {
            let full = (record.last_full_precompile_secs, record.last_full_precompile_at, record.last_full_precompile_made);
            (record.ready, full)
        };
        for kind in [Kind::Play, Kind::Shaders] {
            for (first, note) in PRECOMPILE_NOTES.iter().flat_map(|first| NOT_MADE.map(|note| (*first, note))) {
                let (_, taken) = played_over(kind, &older, &cut_short_after(first, note));
                let record = taken.record.map(|(_, record)| record).unwrap_or_default();
                assert_eq!(kept(&record), kept(&older), "{kind:?}: {first} / {note}");
            }
            let (got, taken) = played_over(kind, &older, &MADE_UP_FIRST_START);
            assert!(!got[4].1, "{kind:?}: the summary is saved");
            let record = taken.record.map(|(_, record)| record).unwrap_or_default();
            assert_eq!((record.ready, record.last_full_precompile_secs), (Some(61234), Some(845.0)), "{kind:?}");
            assert_eq!(record.last_full_precompile_made, Some(61234), "{kind:?}");
            assert!(record.last_full_precompile_at.is_some_and(|at| at > 100), "{kind:?}: {record:?}");
        }
    }

    /// first_start.rs `ensure`'s notes after which no precompile runs (nothing to make, given up, not set up, not
    /// started), or none yet (another first start is making the folder's pipelines: this one waits for it).
    const NO_PRECOMPILE_NOTES: [&str; 5] = [
        "pipelines: the list was made before, nothing to make (12 ms)",
        GAVE_UP,
        NOT_STARTED[0],
        NOT_STARTED[1],
        "Another first start is making this folder's pipelines: this one waits for it.",
    ];

    /// The record after a run of `kind`'s `lines` over [`older_record`].
    fn record_after(kind: Kind, lines: &[&str]) -> stats::Stats {
        played_over(kind, &older_record(), lines).1.record.map(|(_, record)| record).unwrap_or_default()
    }

    /// A note after which no precompile runs holds nothing: a precompile's line after it (none comes today) is taken at
    /// once, not held for an end that never comes. One that waits for another first start still lets the first start
    /// that may follow hold its values.
    #[test]
    fn a_note_that_starts_no_precompile_holds_nothing() {
        let known = "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes";
        let summary = "6200 made in 700 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0";
        for kind in [Kind::Play, Kind::Shaders] {
            for note in NO_PRECOMPILE_NOTES {
                let record = record_after(kind, &[note, known, summary]);
                assert_eq!((record.known, record.ready), (Some(12345), Some(6200)), "{kind:?}: {note}");
            }
            let waited = [NO_PRECOMPILE_NOTES[4]].into_iter().chain(cut_short(NOT_MADE[0])).collect::<Vec<_>>();
            assert_eq!(record_after(kind, &waited).ready, older_record().ready, "{kind:?}: waited");
        }
    }

    /// Once the run's precompile reached its end, nothing is held again: a line after "The pipeline list is made" is
    /// taken at once, also after a repeated first-start note.
    #[test]
    fn after_its_end_a_first_start_holds_nothing_again() {
        let summary = "6200 made in 700 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0";
        for kind in [Kind::Play, Kind::Shaders] {
            let lines = [
                PRECOMPILE_NOTES[0],
                "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
                "The pipeline list is made: later starts make only what is missing.",
                PRECOMPILE_NOTES[0],
                summary,
            ];
            assert_eq!(record_after(kind, &lines).ready, Some(6200), "{kind:?}");
        }
    }

    /// What `prepare_state` says after a run of `kind`'s `lines` over the launcher's record `record`, for the identity
    /// the run read; a PLAY run has taken the game's start time first, as a real one does.
    fn prepared_after(kind: Kind, record: &stats::Stats, lines: &[&str]) -> stats::PrepareState {
        let (_, taken) = played_from(kind, record, lines, true);
        stats::prepare_state(&taken.record.map(|(_, record)| record).unwrap_or_default(), &identity())
    }

    /// On a fresh install (no record yet), a first start that never reported its list made leaves no count behind, so
    /// PLAY and PC SETUP still say the pipelines are not compiled (and offer Compile only): whether it was cancelled
    /// (its process ended after the known line or after its summary, with no note), failed or was stopped, whichever
    /// note started it, for PLAY and Compile only alike. One that made its list is prepared. An older launcher's record
    /// (counts and a game's start, nothing on what they were made for) stays unknown, also after a first start cut
    /// short.
    #[test]
    fn a_first_start_that_never_made_its_list_leaves_a_fresh_install_not_compiled() {
        use stats::PrepareState::{NotPrepared, Prepared, Unknown};
        let empty = stats::Stats::default();
        for kind in [Kind::Play, Kind::Shaders] {
            for first in PRECOMPILE_NOTES {
                let (failed, stopped) = (cut_short_after(first, NOT_MADE[0]), cut_short_after(first, NOT_MADE[1]));
                for lines in [&failed[..2], &failed[..4], &failed[..], &stopped[..]] {
                    assert_eq!(prepared_after(kind, &empty, lines), NotPrepared, "{kind:?}: {lines:?}");
                }
            }
            let failed = cut_short(NOT_MADE[0]);
            assert_eq!(prepared_after(kind, &empty, &MADE_UP_FIRST_START), Prepared, "{kind:?}");
            assert_eq!(prepared_after(kind, &older_record(), &failed), Unknown, "{kind:?}");
        }
        assert_eq!(stats::prepare_state(&older_record(), &identity()), Unknown);
    }

    /// A first start that finds nothing to make (its list made here for another driver, every blob still there) still
    /// has its summary and pipeline-blob step: "0 to make" is not its end either.
    #[test]
    fn a_first_start_with_nothing_to_make_ends_when_the_list_is_made() {
        let run = [
            "The pipeline list's precompile runs again (made here for another driver).",
            "@progress shaders 54321 54321 0",
            "12345 pipelines known, 12345 made before (a list), 0 bad; 0 to make, 14 processes",
            "0 made in 0 s (0 have no host pipeline, 0 ended their process); ms each: median 0.0",
            "12345 pipelines through the pipeline blobs (kept there, or passed over: kept already)",
            "The pipeline list is made: later starts make only what is missing.",
        ];
        let shown = statuses(Kind::Play, &run);
        assert_eq!(
            shown[2..],
            [
                Some(("@pipelines 0".to_owned(), Some(0), Some(0))),
                Some(("@pipelines 0".to_owned(), Some(0), Some(0))),
                None,
                Some((String::new(), None, None)),
            ]
        );
        assert_eq!(marks(&run), [false, false, false, false, false, true]);
    }

    #[test]
    fn outside_a_first_start_the_summary_still_ends_the_precompile_and_marks_it() {
        let warm = [
            "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
            "@progress pipelines 12345 12345 0",
            "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
            "12345 pipelines through the pipeline blobs (kept there, or passed over: kept already)",
        ];
        assert_eq!(
            statuses(Kind::Play, &warm),
            vec![
                Some(("@pipelines 0".to_owned(), Some(0), Some(12345))),
                Some(("@pipelines 0".to_owned(), Some(12345), Some(12345))),
                Some((String::new(), None, None)),
                None,
            ]
        );
        assert_eq!(marks(&warm), [false, false, true, false]);
        // Prepare shaders without a first-start note (an older build): its summary stays the end.
        assert_eq!(statuses(Kind::Shaders, &warm)[2], Some((String::new(), None, None)));
    }

    /// Outside a first start the summary ends the precompile, but it marks the pipelines made only when its counts
    /// make the list as the game counts it (warm.rs `ended`: no planned pipeline left unanswered; one with no host
    /// pipeline is among those made, one that ended its process is answered too): what was made plus what ended its
    /// process reaches the known line's "to make". A summary short of it (a round whose processes ended early, an
    /// interrupted precompile: both print their summary) marks nothing, and neither does one with no known line before
    /// it (nothing to compare with). "Nothing to make" and the check line still mark.
    #[test]
    fn outside_a_first_start_a_summary_marks_made_only_when_its_count_makes_the_list() {
        let known = "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes";
        let short = "6200 made in 700 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0";
        let whole = "12343 made in 700 s (3 have no host pipeline, 2 ended their process); ms each: median 4.0";
        assert_eq!(statuses(Kind::Play, &[known, short])[1], Some((String::new(), None, None)), "still the end");
        assert_eq!(marks(&[known, short]), [false, false], "a short count");
        assert_eq!(marks(&[known, whole]), [false, true], "made and ended their process: the list");
        assert_eq!(marks(&[short]), [false], "no known line");
        assert_eq!(marks(&[whole]), [false], "no known line");
        let nothing = "12345 pipelines known, 12345 made before (a list), 0 bad; 0 to make, 14 processes";
        assert_eq!(marks(&[nothing]), [true], "nothing to make");
        assert_eq!(marks(&["pipelines: the list was made before, nothing to make (12 ms)"]), [true], "checked");
        // The loop's step: the short summary still begins play, and the record is not marked made.
        let (got, _) = played(Kind::Play, &[known, short]);
        assert_eq!(marked_and_from(&got), (vec![false, false], vec![0, 2]));
    }

    /// A recorded first start (beta 01d606c54): leonida.exe writes the shaders' full
    /// line three times (its last tick, its last file, then "the bar full"), then its pipeline list. Between them the
    /// bar stays full on the shaders: no "" (to the interface: the game is playing) before the pipelines start.
    #[test]
    fn a_full_shader_bar_stays_on_the_shaders_until_the_pipelines_start() {
        let got = statuses(
            Kind::Play,
            &[
                "First start with this pipeline list: every pipeline is made now.",
                "@progress shaders 53000 54321 2",
                "@progress shaders 54321 54321 0",
                "@progress shaders 54321 54321 0",
                "@progress shaders 54321 54321 0",
                "25689 shaders in the cache, 200 do not translate, 106 s",
                "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
            ],
        );
        let full = Some(("@shaders 0".to_owned(), Some(54321), Some(54321)));
        assert_eq!(
            got,
            vec![
                Some((
                    "@note First start with this pipeline list: every pipeline is made now.".to_owned(),
                    None,
                    None
                )),
                Some(("@shaders 2".to_owned(), Some(53000), Some(54321))),
                full.clone(),
                full.clone(),
                full,
                None,
                Some(("@pipelines 0".to_owned(), Some(0), Some(12345))),
            ]
        );
    }

    #[test]
    fn a_full_pipeline_bar_stays_on_the_pipelines_until_the_summary() {
        let got = statuses(
            Kind::Play,
            &[
                "@progress pipelines 12344 12345 1",
                "@progress pipelines 12345 12345 0",
                "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
            ],
        );
        assert_eq!(
            got,
            vec![
                Some(("@pipelines 1".to_owned(), Some(12344), Some(12345))),
                Some(("@pipelines 0".to_owned(), Some(12345), Some(12345))),
                Some((String::new(), None, None)),
            ]
        );
    }

    #[test]
    fn the_precompiles_end_still_says_the_preparation_is_over() {
        for end in [
            "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
            "The pipeline list is made: later starts make only what is missing.",
            "12345 pipelines known, 12345 made before (a list), 0 bad; 0 to make, 14 processes",
        ] {
            let got = statuses(Kind::Play, &["@progress pipelines 120 12345 340", end]);
            assert_eq!(got[1], Some((String::new(), None, None)), "{end}");
        }
    }

    /// A full bar is not the list made: the summary after it is (its count compared with the known line's).
    #[test]
    fn a_full_progress_line_does_not_mark_the_pipelines_made() {
        assert_eq!(
            marks(&[
                "12345 pipelines known, 0 made before (a list), 0 bad; 12345 to make, 14 processes",
                "@progress shaders 54321 54321 0",
                "@progress pipelines 12345 12345 0",
                "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0",
            ]),
            [false, false, false, true]
        );
    }

    #[test]
    fn a_shader_preparation_shows_its_own_lines_and_play_does_not() {
        let lines = ["PROGRESS 4/12 compiling", "containers   10 (1 duplicates skipped)", "57 fps"];
        assert_eq!(
            statuses(Kind::Shaders, &lines),
            vec![
                Some(("PROGRESS 4/12 compiling".to_owned(), Some(4), Some(12))),
                Some(("containers   10 (1 duplicates skipped)".to_owned(), Some(4), Some(12))),
                None,
            ]
        );
        assert_eq!(statuses(Kind::Play, &lines), vec![None, None, None]);
    }

    #[test]
        fn precompile_start_end_and_notes() {
        let start = "12400 pipelines known, 4000 made before (a list), 0 bad; 12400 to make, 14 processes";
        assert_eq!(precompile_start(start), Some(12400));
        assert!(!precompile_end(start));
        assert!(precompile_end("12400 pipelines known, 12400 made before (a list), 0 bad; 0 to make, 14 processes"));
        assert!(precompile_end("12400 made in 91 s (3 have no host pipeline, 0 ended their process); ms each: 4"));
        assert!(precompile_end("The pipeline list is made: later starts make only what is missing."));
        assert!(!precompile_end("made in heaven"));
        assert!(!precompile_end("12 made in a hurry"));
        assert!(first_start_note("First start with this pipeline list: every pipeline is made now, before the game (x)"));
        assert!(first_start_note("The pipeline list's precompile failed (x); the next start tries again."));
        assert!(first_start_note("Another first start is making this folder's pipelines: this one waits for it."));
        assert!(!first_start_note("shipped pipelines: 93505"));
        assert!(first_start_note("pipelines: the game met pipelines while playing that are not made yet: 12"));
    }

    #[test]
    fn precompile_progress_reads_mandys_lines() {
        assert_eq!(
            precompile_progress("@progress pipelines 120 93505 340"),
            Some(("pipelines", 120, 93505, 340))
        );
        assert_eq!(
            precompile_progress("  @progress shaders 2048 65536 12 "),
            Some(("shaders", 2048, 65536, 12))
        );
        assert_eq!(precompile_progress("@progress pipelines 10 5 0"), Some(("pipelines", 5, 5, 0)));
        assert_eq!(precompile_progress("@progress other 1 2 3"), None);
        assert_eq!(precompile_progress("@progress pipelines 1 2"), None);
        // On a Mac: how much of the time is over, in thousandths.
        assert_eq!(precompile_progress("@progress pipelines 1 2 3 4"), Some(("pipelines", 1, 2, 3)));
        assert_eq!(precompile_share("@progress pipelines 1 2 3 4"), Some(4));
        for none in ["@progress pipelines 1 2 3", "@progress pipelines 1 2 3 1001", "@progress shaders 1 2 3 4", "@progress pipelines 1 2 3 x"] {
            assert_eq!(precompile_share(none), None, "{none}");
        }
        assert_eq!(precompile_progress("@progress pipelines 1 2 3 4 5"), None);
        assert_eq!(precompile_progress("@progress shaders 1 2 3 4"), None);
        assert_eq!(precompile_progress("progress pipelines 1 2 3"), None);
    }

    #[test]
    fn shader_progress_accepts_both_cli_formats() {
        assert_eq!(progress("PROGRESS 4/12 compiling"), Some((4, 12)));
        assert_eq!(
            progress("programs     59 translated of 60 (600 IR instructions)"),
            Some((59, 60))
        );
        assert_eq!(progress("PROGRESS 0/0"), None);
        assert_eq!(progress("containers   10 (1 duplicates skipped)"), None);
    }

    #[test]
    fn play_passes_the_launcher_language_unless_the_game_has_its_own() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("launcher");
        let game = temp.path().join("game");
        let data = temp.path().join("data");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                leonida_exe: root.join("leonida.exe"),
                data_dir: data.clone(),
                cache_dir: temp.path().join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };
        let language = |config: &Config| {
            let child = prepare_command(config, &root, Kind::Play).unwrap();
            child
                .get_envs()
                .find(|(key, _)| key.to_str() == Some("LEONIDA_LANGUAGE"))
                .and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        };

        assert_eq!(
            language(&config),
            None,
            "Auto: the game reads Windows' language itself"
        );
        config.language = "pt".into();
        assert_eq!(language(&config).as_deref(), Some("pt"));
        let ini = settings::path(&data);
        fs::create_dir_all(ini.parent().unwrap()).unwrap();
        fs::write(&ini, "language=fr\r\n").unwrap();
        assert_eq!(language(&config), None, "the game's own Language wins");
        fs::write(&ini, "language=default\r\n").unwrap();
        assert_eq!(language(&config).as_deref(), Some("pt"));
    }

    /// The texture sharpness and the 16x filtering are the game's own settings, read in settings.ini: a variable would
    /// win over F1. LEONIDA_MIP_BIAS only goes when it is typed in the advanced options; nothing the game does not read
    /// is passed.
    #[test]
    fn play_leaves_the_texture_sharpness_to_the_games_settings() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        let bias = |config: &Config| {
            let child = prepare_command(config, &root, Kind::Play).unwrap();
            let env: std::collections::HashMap<_, _> = child
                .get_envs()
                .filter_map(|(key, value)| Some((key.to_string_lossy().into_owned(), value?.to_string_lossy().into_owned())))
                .collect();
            for dead in [
                "LEONIDA_RT",
                "LEONIDA_ULTRAWIDE",
                "LEONIDA_OWNED",
                "LEONIDA_DLSS_INT8",
                "LEONIDA_OVERLAY_THEME",
                "LEONIDA_SECONDARY_MIP_BIAS",
                "LEONIDA_ANISO_16",
            ] {
                assert!(!env.contains_key(dead), "{dead}");
            }
            env.get("LEONIDA_MIP_BIAS").cloned()
        };
        assert_eq!(bias(&config), None);
        let chosen = [("texture_sharpness", "full"), ("anisotropic_16", "off")];
        let chosen = chosen.map(|(key, value)| (key.to_owned(), value.to_owned()));
        settings::save(&config.paths.data_dir, &settings::Values::from(chosen)).unwrap();
        assert_eq!(bias(&config), None);
        config.launch.advanced = "LEONIDA_MIP_BIAS=-0.5".into();
        assert_eq!(bias(&config).as_deref(), Some("-0.5"));
    }

    /// "Play without mods" is said to the game, by PLAY alone, and only while it is on.
    #[test]
    fn play_says_when_the_player_wants_no_mods() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        let said = |config: &Config| {
            let child = prepare_command(config, &root, Kind::Play).unwrap();
            let said = child.get_envs().find(|(key, _)| *key == NO_MODS);
            said.and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        };
        assert_eq!(said(&config), None);
        config.launch.without_mods = true;
        assert_eq!(said(&config).as_deref(), Some("1"));
    }

    /// At their default the game is told nothing of its recording threads, and takes what the processor has room for.
    #[test]
    fn play_passes_the_recording_threads_only_when_chosen() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        let workers = |config: &Config| {
            let child = prepare_command(config, &root, Kind::Play).unwrap();
            let said = child.get_envs().find(|(key, _)| key.to_str() == Some("LEONIDA_SUBRENDER_WORKERS"));
            said.and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        };
        assert_eq!(workers(&config), None);
        config.launch.subrender_workers = 6;
        assert_eq!(workers(&config).as_deref(), Some("6"));
        config.launch.subrender_workers = 8;
        assert_eq!(workers(&config), None);
        config.launch.advanced = "LEONIDA_SUBRENDER_WORKERS=8".into();
        assert_eq!(workers(&config).as_deref(), Some("8"), "typed in the advanced options, it is passed");
    }

    /// The game is asked to read its memory the quick way in a session, unless the player says no: in Windows' own
    /// variables, or in the advanced options, which go over them.
    #[test]
    fn play_asks_for_the_quick_reads_of_a_session_unless_the_player_says_no() {
        assert_eq!(online_reads(None), "1");
        assert_eq!(online_reads(Some("".into())), "1", "an empty variable says nothing");
        assert_eq!(online_reads(Some("0".into())), "0", "set in Windows, it is kept");

        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        let said = |config: &Config| env_value(&prepare_command(config, &root, Kind::Play).unwrap(), ONLINE_READS);
        // Whatever this PC has set, the launcher's own word is that of `online_reads`.
        assert_eq!(said(&config), Some(online_reads(std::env::var_os(ONLINE_READS)).to_string_lossy().into_owned()));
        config.launch.advanced = "LEONIDA_ONLINE_READS=0".into();
        assert_eq!(said(&config).as_deref(), Some("0"), "typed in the advanced options, it wins");

        // Only the game is told: the shader step has no session.
        config.launch.advanced = String::new();
        // (On a Mac that step is a start of the game's that ends before it: `on_a_mac_compiling_is_a_start_that_ends_before_the_game`.)
        let shaders = prepare_command(&config, &root, Kind::Shaders).unwrap();
        assert!(cfg!(target_os = "macos") || env_value(&shaders, ONLINE_READS).is_none());
    }

    /// The thread more for the lighting's lists is left to the game on an NVIDIA or an AMD card, and turned off on the others,
    /// unless the player says otherwise: in Windows' own variables, or in the advanced options, which go over them.
    #[test]
    fn play_leaves_the_lightings_thread_to_the_game_on_nvidia_and_amd_cards() {
        for card in [0x10de, 0x1002] {
            assert_eq!(lists_noted(None, card), None, "{card:#x}");
            assert_eq!(lists_noted(Some("0".into()), card), Some("0".into()), "{card:#x}");
        }
        for other in [0x8086, 0x1414, 0] {
            assert_eq!(lists_noted(None, other), Some("0".into()), "{other:#x}");
            assert_eq!(lists_noted(Some("".into()), other), Some("0".into()), "an empty variable says nothing");
            assert_eq!(lists_noted(Some("1".into()), other), Some("1".into()), "set in Windows, it is kept");
        }

        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        config.launch.advanced = "LEONIDA_LISTS_NOTED=1".into();
        let play = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&play, LISTS_NOTED).as_deref(), Some("1"), "typed in the advanced options, it wins");
        config.launch.advanced = String::new();
        let shaders = prepare_command(&config, &root, Kind::Shaders).unwrap();
        assert!(cfg!(target_os = "macos") || env_value(&shaders, LISTS_NOTED).is_none());
    }

    /// A PLAY config on a temporary game folder, and the launcher folder to start it from.
    fn play_config(temp: &Path) -> (Config, PathBuf) {
        let root = temp.join("launcher");
        let game = temp.join("game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        let config = Config {
            paths: config::Paths {
                game_dir: game,
                leonida_exe: root.join("leonida.exe"),
                data_dir: temp.join("data"),
                cache_dir: temp.join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };
        (config, root)
    }

    /// The value PLAY gives the game for `name`; None when it gives none (never set, or the launcher's own cleared).
    fn passed(config: &Config, root: &Path, name: &str) -> Option<String> {
        prepare_command(config, root, Kind::Play)
            .unwrap()
            .get_envs()
            .find(|(key, _)| key.to_str() == Some(name))
            .and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
    }

    /// A launcher folder (`bin`), a game folder with its executable and a data folder under
    /// `temp`, and the config naming them.
    fn fixture(temp: &Path) -> (PathBuf, PathBuf, PathBuf, Config) {
        let root = temp.join("bin");
        let game = temp.join("game");
        let data = temp.join("data");
        for dir in [&game, &data, &root] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        let config = Config {
            paths: config::Paths {
                game_dir: game.clone(),
                leonida_exe: root.join("leonida.exe"),
                data_dir: data.clone(),
                cache_dir: temp.join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };
        (root, game, data, config)
    }

    fn args(child: &Command) -> Vec<String> {
        child.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect()
    }

    fn env_value(child: &Command, name: &str) -> Option<String> {
        child
            .get_envs()
            .find(|(key, _)| key.to_str() == Some(name))
            .and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
    }

    /// The output size chosen in the game's F1 menu survives the next PLAY: F1 writes settings.ini's `resolution` (as
    /// `leonida_hle::settings::file::File::set` does), the launcher's row reads it back from there, and PLAY no longer
    /// passes LEONIDA_RESOLUTION, which would win over the file and lock the F1 row. An older file without the line gets
    /// the launcher's choice once, so the game still starts at it.
    #[test]
    fn an_f1_resolution_survives_the_next_play_and_shows_in_the_launcher() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        let data = config.paths.data_dir.clone();
        let ini = settings::path(&data);

        // Nothing chosen anywhere: nothing passed, nothing written.
        assert_eq!(passed(&config, &root, "LEONIDA_RESOLUTION"), None);
        assert!(!ini.exists());

        // A launcher config from before the size was kept in settings.ini: PLAY writes it there and passes no variable.
        config.launch.resolution = "2560x1440".into();
        assert_eq!(passed(&config, &root, "LEONIDA_RESOLUTION"), None);
        assert_eq!(settings::load(&data).unwrap()["resolution"], "2560x1440");
        // The question run (recommend, fg-tools) writes nothing: the variable carries it there.
        fs::remove_file(&ini).unwrap();
        let question = question_env(&config, &root).unwrap();
        assert_eq!(env_value(&question, "LEONIDA_RESOLUTION").as_deref(), Some("2560x1440"));
        assert!(!ini.exists());
        assert_eq!(passed(&config, &root, "LEONIDA_RESOLUTION"), None);

        // In the game, F1 picks 1920x1080 and writes it at once (the game's own line, its section kept).
        let text = fs::read_to_string(&ini).unwrap().replace("2560x1440", "1920x1080");
        fs::write(&ini, text).unwrap();
        // The run ends: the launcher reads settings.ini again (`SettingsStore.loadValues`), its row follows the file.
        assert_eq!(settings::load(&data).unwrap()["resolution"], "1920x1080");
        // Next PLAY, even before the row caught up: the F1 choice is not overridden, the game reads it from the file.
        assert_eq!(passed(&config, &root, "LEONIDA_RESOLUTION"), None);
        assert_eq!(settings::load(&data).unwrap()["resolution"], "1920x1080");

        // F1 back to the title's own size: `default` stays written, and the launcher's older choice does not come back.
        let text = fs::read_to_string(&ini).unwrap().replace("1920x1080", "default");
        fs::write(&ini, text).unwrap();
        assert_eq!(passed(&config, &root, "LEONIDA_RESOLUTION"), None);
        assert_eq!(settings::load(&data).unwrap()["resolution"], DEFAULT);
    }

    /// The usual engine's step (`first-start`) knows nothing of the native one's pipelines, and a Mac has no other engine.
    #[cfg(target_os = "macos")]
    #[test]
    fn on_a_mac_compiling_is_a_start_that_ends_before_the_game() {
        let temp = tempfile::tempdir().unwrap();
        let (config, root) = play_config(temp.path());
        let mut child = prepare_command(&config, &root, Kind::Shaders).unwrap();
        shader_args(&mut child, &config);
        let args: Vec<_> = child.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert_eq!(args.first().map(String::as_str), Some("run"), "{args:?}");
        assert!(args.contains(&"--execute".to_owned()) && !args.contains(&"first-start".to_owned()));
        let of = |child: &Command, name: &str| child.get_envs().find(|(key, _)| *key == name).and_then(|(_, value)| Some(value?.to_string_lossy().into_owned()));
        assert_eq!((of(&child, PREPARES).as_deref(), of(&child, "LEONIDA_NATIVE").as_deref()), (Some("only"), Some("1")));
        // PLAY prepares what is missing and goes on.
        assert_eq!(of(&prepare_command(&config, &root, Kind::Play).unwrap(), PREPARES), None);
    }

    #[test]
    fn display_mode_is_passed_only_when_chosen_in_the_launcher() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        // Game default: no variable, so the choice made in the game (F1, Alt+Enter) is kept.
        assert_eq!(config.launch.display_mode, "default");
        assert_eq!(passed(&config, &root, "LEONIDA_DISPLAY_MODE"), None);
        // The display the game was last on is the game's own choice.
        assert_eq!(passed(&config, &root, "LEONIDA_DISPLAY"), None);
        config.launch.game_display = "primary".into();
        assert_eq!(passed(&config, &root, "LEONIDA_DISPLAY").as_deref(), Some("primary"));
        for mode in ["borderless", "windowed"] {
            config.launch.display_mode = mode.into();
            assert_eq!(passed(&config, &root, "LEONIDA_DISPLAY_MODE").as_deref(), Some(mode));
        }
        // A value the launcher does not offer (a hand-edited file) is not passed.
        config.launch.display_mode = "fullscreen".into();
        assert_eq!(passed(&config, &root, "LEONIDA_DISPLAY_MODE"), None);
    }

    #[test]
    fn the_total_cap_is_passed_only_when_chosen_and_the_raw_options_win() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        assert_eq!(config.launch.total_frame_rate, "default");
        assert_eq!(passed(&config, &root, "LEONIDA_FG_FRAME_CAP"), None);
        for cap in ["auto", "120"] {
            config.launch.total_frame_rate = cap.into();
            config.validate().unwrap();
            assert_eq!(passed(&config, &root, "LEONIDA_FG_FRAME_CAP").as_deref(), Some(cap));
        }
        config.launch.advanced = "LEONIDA_FG_FRAME_CAP=off".into();
        assert_eq!(passed(&config, &root, "LEONIDA_FG_FRAME_CAP").as_deref(), Some("off"));
        config.launch.total_frame_rate = "fast".into();
        assert_eq!(config.validate().unwrap_err().to_string(), "Choose a total frame-rate cap");
    }

    /// HDR is the game's own setting, in settings.ini: passed, it would hold F1's row.
    #[test]
    fn hdr_is_passed_only_when_it_is_typed() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        settings::save(&config.paths.data_dir, &Values::from([("hdr".into(), "on".into())])).unwrap();
        assert_eq!(passed(&config, &root, "LEONIDA_HDR"), None);
        config.launch.advanced = "LEONIDA_HDR=0".into();
        assert_eq!(passed(&config, &root, "LEONIDA_HDR").as_deref(), Some("0"));
    }

    #[test]
    fn the_players_raw_options_win_over_the_display_mode() {
        let temp = tempfile::tempdir().unwrap();
        let (mut config, root) = play_config(temp.path());
        config.launch.advanced = "LEONIDA_DISPLAY_MODE=borderless".into();
        for mode in ["windowed", "default"] {
            config.launch.display_mode = mode.into();
            assert_eq!(passed(&config, &root, "LEONIDA_DISPLAY_MODE").as_deref(), Some("borderless"), "{mode}");
        }
    }

    #[test]
    fn play_arguments_are_exactly_runs() {
        let temp = tempfile::tempdir().unwrap();
        let (root, game, _, mut config) = fixture(temp.path());
        let exe = game.join(GAME_EXE).to_string_lossy().into_owned();

        config.launch.console = "series-x".into();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(args(&child), ["run", exe.as_str(), "--execute", "--console", "series-x", "--"]);

        config.launch.stream_budget = Some(3000);
        config.launch.card_budget = Some(1200);
        let skip = Values::from([(settings::SKIP_INTRO.into(), "1".into())]);
        settings::save_menu(&config.paths.data_dir, &skip).unwrap();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(
            args(&child),
            [
                "run", exe.as_str(), "--execute", "--console", "series-x", "--stream-budget", "3000", "--card-budget", "1200",
                "--", "-skipToIIS",
            ]
        );
    }

    /// DLSS 5 (Neural Rendering): LEONIDA_DLSS_NR is never passed (settings.ini's `neural_rendering` says on or off,
    /// for the launcher and F1 alike), whatever settings.ini holds; nor are the strengths. Without the DLL, nothing.
    #[test]
    fn dlss_nr_switch_is_never_passed() {
        const STRENGTHS: [&str; 4] =
            ["LEONIDA_DLSS_NR_INTENSITY", "LEONIDA_DLSS_NR_TONE", "LEONIDA_DLSS_NR_STRUCTURE", "LEONIDA_DLSS_NR_SKIN"];
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, config) = fixture(temp.path());
        // DLL not installed: nothing of it is passed, with DLSS 5 off or on in settings.ini.
        assert!(dlss_nr_env(&root, &config.paths.game_dir).is_empty());
        for value in ["off", "on"] {
            settings::save(&config.paths.data_dir, &Values::from([(settings::NEURAL_RENDERING.into(), value.into())]))
                .unwrap();
            for kind in [Kind::Play, Kind::Shaders] {
                let child = prepare_command(&config, &root, kind).unwrap();
                for name in
                    ["LEONIDA_DLSS_NR", "LEONIDA_DLSS_NR_DIR", "LEONIDA_DLSS_NR_COMPAT_DIR", "LEONIDA_DLSS_NR_STYLE"]
                        .into_iter()
                        .chain(STRENGTHS)
                {
                    assert_eq!(env_value(&child, name), None, "{value} {name}");
                }
            }
        }
    }

    /// The frame generation's folder is the one given, wherever the upscaler's file is: XeFG looks nowhere else, and the
    /// game looks beside leonida.exe too for the upscaler's.
    #[test]
    fn the_xess_folder_is_the_one_with_the_frame_generation_or_with_the_upscaler_alone() {
        let (root, game) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        assert_eq!(xess_dir(root.path(), game.path()), None);
        let (ours, theirs) = (root.path().join("xess"), game.path().join("bin").join("xess"));
        for dir in [&ours, &theirs] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(ours.join("libxess.dll"), b"x").unwrap();
        assert_eq!(xess_dir(root.path(), game.path()), Some(ours.clone()));
        fs::write(theirs.join("libxess_fg.dll"), b"x").unwrap();
        assert_eq!(xess_dir(root.path(), game.path()), Some(theirs));
        fs::write(ours.join("libxess_fg.dll"), b"x").unwrap();
        assert_eq!(xess_dir(root.path(), game.path()), Some(ours));
    }

    /// Once NVIDIA's DLL is installed, the game is told where it is, DLSS 5 on or off in settings.ini (F1 can turn it
    /// on), always as an absolute path, and never LEONIDA_DLSS_NR.
    #[test]
    fn dlss_nr_dir_is_passed_once_the_dll_is_installed() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, config) = fixture(temp.path());
        fs::create_dir_all(root.join("dlssnr")).unwrap();
        fs::write(root.join("dlssnr").join("nvngx_dlssnr.dll"), b"dll").unwrap();
        for value in ["off", "on"] {
            settings::save(&config.paths.data_dir, &Values::from([(settings::NEURAL_RENDERING.into(), value.into())]))
                .unwrap();
            let child = prepare_command(&config, &root, Kind::Play).unwrap();
            assert_eq!(env_value(&child, "LEONIDA_DLSS_NR"), None, "{value}");
            let dir = PathBuf::from(env_value(&child, "LEONIDA_DLSS_NR_DIR").expect("the DLL's folder"));
            assert!(dir.is_absolute(), "{}", dir.display());
            assert_eq!(dir, root.join("dlssnr"));
        }
        let env = dlss_nr_env(&root, &config.paths.game_dir);
        assert_eq!(env.iter().map(|(name, _)| *name).collect::<Vec<_>>(), ["LEONIDA_DLSS_NR_DIR"]);

        // leonida.exe named by a relative path: absolute still.
        let relative = temp.path().join("rel");
        fs::create_dir_all(relative.join("dlssnr")).unwrap();
        fs::write(relative.join("dlssnr").join("nvngx_dlssnr.dll"), b"dll").unwrap();
        let cwd_relative = pathdiff_from_cwd(&relative);
        let env = dlss_nr_env(&cwd_relative, Path::new("game"));
        assert_eq!(env.len(), 1);
        assert_eq!(env[0].0, "LEONIDA_DLSS_NR_DIR");
        assert!(PathBuf::from(&env[0].1).is_absolute());
    }

    /// The compatibility build (RTX 20/30/40) is said in a variable of its own, never in the folder NGX searches.
    #[test]
    fn dlss_nr_compat_dir_is_passed_on_its_own_once_installed() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, config) = fixture(temp.path());
        fs::create_dir_all(root.join("dlss-nr-compat")).unwrap();
        fs::write(root.join("dlss-nr-compat").join("nvngx_dlssnr.dll"), b"dll").unwrap();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_DLSS_NR"), None);
        assert_eq!(env_value(&child, "LEONIDA_DLSS_NR_DIR"), None);
        let dir = PathBuf::from(env_value(&child, "LEONIDA_DLSS_NR_COMPAT_DIR").expect("the compatibility DLL's folder"));
        assert!(dir.is_absolute(), "{}", dir.display());
        assert_eq!(dir, root.join("dlss-nr-compat"));
        // With NVIDIA's DLL as well: each in its own variable.
        fs::create_dir_all(root.join("dlssnr")).unwrap();
        fs::write(root.join("dlssnr").join("nvngx_dlssnr.dll"), b"dll").unwrap();
        let env = dlss_nr_env(&root, &config.paths.game_dir);
        assert_eq!(
            env.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            ["LEONIDA_DLSS_NR_DIR", "LEONIDA_DLSS_NR_COMPAT_DIR"]
        );
        assert_ne!(env[0].1, env[1].1);
    }

    /// `path` relative to the current folder when it can be (same drive), else as it is.
    fn pathdiff_from_cwd(path: &Path) -> PathBuf {
        let cwd = std::env::current_dir().unwrap();
        let (mut base, mut target) = (cwd.components().peekable(), path.components().peekable());
        while let (Some(a), Some(b)) = (base.peek(), target.peek()) {
            if a != b {
                break;
            }
            base.next();
            target.next();
        }
        if path.components().next() != cwd.components().next() {
            return path.to_owned();
        }
        let mut out: PathBuf = base.map(|_| "..").collect();
        out.extend(target);
        out
    }

    #[test]
    fn mfg_unlocker_off_is_said_to_the_game() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, mut config) = fixture(temp.path());
        config.launch.use_mfg_unlocker = false;
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_MFG_UNLOCKER").as_deref(), Some("0"));

        // On without a file (no Streamline here, or an RTX 40, whose unlocker is built into the game): said too.
        config.launch.use_mfg_unlocker = true;
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_MFG_UNLOCKER").as_deref(), Some("1"));

        // Off in the launcher, on in the game's F1 menu: the F1 choice stands, nothing is said over it.
        config.launch.use_mfg_unlocker = false;
        let data = config::data_dir(&config.paths.data_dir).unwrap();
        settings::save_menu(&data, &Values::from([("mfg_unlocker".into(), "1".into())])).unwrap();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_MFG_UNLOCKER"), None);
        // The launcher's switch turned off takes the F1 line out: said again.
        settings::save_menu(&data, &Values::from([("mfg_unlocker".into(), DEFAULT.into())])).unwrap();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_MFG_UNLOCKER").as_deref(), Some("0"));
    }

    /// For the advice on a crash: PLAY's word, the menu's where PLAY says none, and what is typed over both.
    #[test]
    fn whether_mfg_unlocker_is_on_is_read_from_what_play_says() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, mut config) = fixture(temp.path());
        let data = config::data_dir(&config.paths.data_dir).unwrap();
        let on = |config: &Config| unlocker_on(&prepare_command(config, &root, Kind::Play).unwrap(), &settings::load_menu(&data));
        config.launch.use_mfg_unlocker = false;
        assert!(!on(&config));
        config.launch.use_mfg_unlocker = true;
        assert!(on(&config));
        config.launch.advanced = "LEONIDA_FRAME_GENERATION=off".into();
        assert!(!on(&config), "nothing in the run needs it");
        config.launch.advanced = "LEONIDA_MFG_UNLOCKER=0".into();
        assert!(!on(&config), "typed over the switch");
        config.launch.use_mfg_unlocker = false;
        config.launch.advanced = "LEONIDA_MFG_UNLOCKER=1".into();
        assert!(on(&config), "typed over the switch");
        config.launch.advanced.clear();
        settings::save_menu(&data, &Values::from([("mfg_unlocker".into(), "1".into())])).unwrap();
        assert!(on(&config), "the menu's choice stands");
        settings::save_menu(&data, &Values::from([("mfg_unlocker".into(), "0".into())])).unwrap();
        assert!(!on(&config), "the menu's choice stands");
        let said = |value: &str| unlocker_on(Command::new("leonida.exe").env("LEONIDA_MFG_UNLOCKER", value), &Values::new());
        assert!(said("a folder/MFGUnlocker.dll") && said("on") && !said(" Off ") && !said("") && !said("no") && !said("false"));
        assert!(!unlocker_on(&Command::new("leonida.exe"), &Values::new()));
    }

    /// The unlocker is left out only where the run holds frame generation off; settings.ini's "off", which F1 can change
    /// while the game runs, leaves it as before.
    #[test]
    fn mfg_unlocker_is_not_passed_where_frame_generation_is_held_off() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, mut config) = fixture(temp.path());
        for file in [root.join("mfg").join("MFGUnlocker.dll"), root.join("streamline").join("sl.interposer.dll")] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, b"dll").unwrap();
        }
        config.launch.use_mfg_unlocker = true;
        let data = config::data_dir(&config.paths.data_dir).unwrap();
        settings::save(&data, &Values::from([("frame_generation".into(), "off".into())])).unwrap();
        let said = |config: &Config| {
            env_value(&prepare_command(config, &root, Kind::Play).unwrap(), "LEONIDA_MFG_UNLOCKER").unwrap()
        };
        assert!(said(&config).ends_with("MFGUnlocker.dll"), "F1 can still turn frame generation on");
        for (advanced, passed) in [
            ("LEONIDA_FRAME_GENERATION=off", false),
            ("LEONIDA_FRAME_GENERATION=0", false),
            ("LEONIDA_FRAME_GENERATION=2x", true),
            ("LEONIDA_FRAME_GENERATION=", true),
        ] {
            config.launch.advanced = advanced.into();
            assert_eq!(said(&config).ends_with("MFGUnlocker.dll"), passed, "{advanced}");
        }
        config.launch.advanced = "LEONIDA_FRAME_GENERATION=off;LEONIDA_MFG_UNLOCKER=1".into();
        assert_eq!(said(&config), "1", "what is typed wins");
    }

    /// The display mode and the budgets the game's F1 menu keeps are not passed over it while the launcher leaves
    /// them at their default (the window shows them, `settings::with_menu`).
    #[test]
    fn f1_menu_choices_are_not_passed_over_at_the_launchers_default() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, config) = fixture(temp.path());
        let data = config::data_dir(&config.paths.data_dir).unwrap();
        settings::save_menu(
            &data,
            &Values::from([
                ("display_mode".into(), "windowed".into()),
                ("stream_budget".into(), "4000".into()),
                ("card_budget".into(), "6144".into()),
            ]),
        )
        .unwrap();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_DISPLAY_MODE"), None);
        let args: Vec<String> = child.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(!args.iter().any(|a| a == "--stream-budget" || a == "--card-budget"), "{args:?}");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn prepare_shaders_runs_first_start_with_plays_data_folder() {
        let temp = tempfile::tempdir().unwrap();
        let (root, game, _, mut config) = fixture(temp.path());
        let custom = temp.path().join("custom-data");
        config.paths.data_dir = custom.clone();
        let mut child = prepare_command(&config, &root, Kind::Shaders).unwrap();
        shader_args(&mut child, &config);
        assert_eq!(args(&child), ["first-start".to_owned(), game.join(GAME_EXE).to_string_lossy().into_owned()]);
        let play = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_DATA_DIR"), Some(custom.to_string_lossy().into_owned()));
        assert_eq!(env_value(&child, "LEONIDA_DATA_DIR"), env_value(&play, "LEONIDA_DATA_DIR"));
    }

    #[test]
    fn an_older_build_without_first_start_is_recognised() {
        for line in [
            "error: unrecognized subcommand 'first-start'",
            "error: unexpected argument 'first-start' found",
            "unknown command: first-start",
            "error: unknown subcommand 'prepare-shaders'",
        ] {
            assert!(unknown_prepare_line(&line.to_ascii_lowercase()), "{line}");
        }
        for line in [
            "error: unrecognized subcommand 'fg-tools'",
            "first-start: 1200 pipelines ready",
            "pipelines 10/20 (first-start)",
        ] {
            assert!(!unknown_prepare_line(&line.to_ascii_lowercase()), "{line}");
        }
    }

    /// Every file and folder under `dir`, for a before/after comparison.
    fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut stack = vec![dir.to_owned()];
        while let Some(at) = stack.pop() {
            for entry in fs::read_dir(&at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    found.push((path.clone(), Vec::new()));
                    stack.push(path);
                } else {
                    found.push((path.clone(), fs::read(&path).unwrap()));
                }
            }
        }
        found.sort();
        found
    }

    /// PLAY and the shader step name no folder of replacement shaders, with the release's beside leonida.exe (which
    /// the game reads by itself) or without it, unless the player chose another.
    #[test]
    fn only_a_chosen_folder_of_replacement_shaders_is_named() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, mut config) = fixture(temp.path());
        let said = |config: &Config, kind| env_value(&prepare_command(config, &root, kind).unwrap(), "LEONIDA_SHADER_REPLACE");
        assert_eq!(said(&config, Kind::Play), None, "no folder");
        let left = root.join("shader-replace");
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("0011.compute.dxil"), b"dxil").unwrap();
        for chosen in [PathBuf::new(), left] {
            config.paths.shader_replace = chosen;
            assert_eq!(said(&config, Kind::Play), None);
            assert_eq!(said(&config, Kind::Shaders), None);
        }
        let own = temp.path().join("mine");
        config.paths.shader_replace = own.clone();
        assert!(prepare_command(&config, &root, Kind::Play).is_err(), "a chosen folder that is not there is said");
        fs::create_dir_all(&own).unwrap();
        assert_eq!(said(&config, Kind::Play), Some(own.to_string_lossy().into_owned()));
        assert_eq!(said(&config, Kind::Shaders), Some(own.to_string_lossy().into_owned()));
    }

    #[test]
    fn questions_write_nothing_play_does() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        let data = temp.path().join("data");
        for dir in [&game, &data, &root.join("mfg"), &root.join("streamline")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        fs::write(root.join("mfg").join("MFGUnlocker.dll"), b"dll").unwrap();
        fs::write(root.join("streamline").join("sl.interposer.dll"), b"dll").unwrap();
        let mut config = Config {
            paths: config::Paths {
                game_dir: game.clone(),
                leonida_exe: root.join("leonida.exe"),
                data_dir: data.clone(),
                cache_dir: temp.path().join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };
        config.launch.use_mfg_unlocker = true;

        let before = tree(temp.path());
        let child = question_env(&config, &root).unwrap();
        assert_eq!(tree(temp.path()), before, "a question leaves the folders as they were");
        // env_value, not get_envs: a LEONIDA_ variable of this machine's own is listed there too, as removed.
        assert_eq!(
            env_value(&child, "LEONIDA_MFG_UNLOCKER"),
            Some(root.join("mfg").join("MFGUnlocker.dll").to_string_lossy().into_owned()),
            "the same unlocker as PLAY"
        );

        // PLAY itself still makes what the game needs.
        prepare_env(&config, &root, Kind::Play).unwrap();
        assert!(root.join(MFG_UI_INI).is_file());
        assert!(temp.path().join("cache").is_dir());
    }

    /// The keys are set in the game's own menu (F1), which keeps them in controls.ini: PLAY and the questions make no
    /// bindings.ini and name none, not even one that is there from an older launcher.
    #[test]
    fn play_makes_and_names_no_bindings_file() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        let data = temp.path().join("data");
        for dir in [&game, &data, &root] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        let config = Config {
            paths: config::Paths {
                game_dir: game.clone(),
                leonida_exe: root.join("leonida.exe"),
                data_dir: data.clone(),
                cache_dir: temp.path().join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };

        let play = prepare_env(&config, &root, Kind::Play).unwrap();
        assert!(!game.join("bindings.ini").exists(), "PLAY makes no bindings.ini");
        assert!(!data.join("bindings.ini").exists(), "PLAY makes no bindings.ini");
        assert_eq!(env_value(&play, "LEONIDA_MNK_BINDINGS"), None);

        fs::write(data.join("bindings.ini"), b"").unwrap();
        fs::write(game.join("bindings.ini"), b"").unwrap();
        assert_eq!(env_value(&prepare_env(&config, &root, Kind::Play).unwrap(), "LEONIDA_MNK_BINDINGS"), None);
        assert_eq!(env_value(&question_env(&config, &root).unwrap(), "LEONIDA_MNK_BINDINGS"), None);
    }

    /// A LEONIDA_CACHE_DIR typed in the advanced options wins over the configured cache folder, as PLAY passes them
    /// last: it is the folder the run uses, the one its record is marked for and the one the pipelines' state is read
    /// in. A name PLAY would not pass (not upper case) changes nothing.
    #[test]
    fn the_cache_folder_of_a_run_is_the_one_typed_in_the_advanced_options() {
        let mut config = Config::default();
        config.paths.cache_dir = PathBuf::from(r"C:\cache");
        assert_eq!(run_cache_dir(&config), PathBuf::from(r"C:\cache"));
        config.launch.advanced = r"LEONIDA_X=1; LEONIDA_CACHE_DIR=D:\other cache".to_owned();
        assert_eq!(run_cache_dir(&config), PathBuf::from(r"D:\other cache"));
        config.launch.advanced = r"leonida_cache_dir=D:\wrong".to_owned();
        assert_eq!(run_cache_dir(&config), PathBuf::from(r"C:\cache"));
    }

    /// An empty LEONIDA_CACHE_DIR typed in the advanced options counts as unset: the run uses the configured folder,
    /// PLAY passes that one (not an empty value, with which the game would pick its own default folder), and the
    /// pipelines' state is read there.
    #[test]
    fn an_empty_cache_folder_in_the_advanced_options_counts_as_unset() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        let data = temp.path().join("data");
        for dir in [&game, &data, &root] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        let cache = temp.path().join("cache");
        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                leonida_exe: root.join("leonida.exe"),
                data_dir: data,
                cache_dir: cache.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        for typed in ["LEONIDA_CACHE_DIR=", "LEONIDA_CACHE_DIR=D:\\x; LEONIDA_CACHE_DIR=\"\""] {
            config.launch.advanced = typed.to_owned();
            assert_eq!(run_cache_dir(&config), cache, "{typed}");
            for kind in [Kind::Play, Kind::Shaders] {
                let child = prepare_env(&config, &root, kind).unwrap();
                assert_eq!(
                    env_value(&child, "LEONIDA_CACHE_DIR"),
                    Some(cache.to_string_lossy().into_owned()),
                    "{typed} {kind:?}"
                );
            }
        }
    }

    /// Compile only fills the cache PLAY reads: with a LEONIDA_CACHE_DIR typed in the advanced options, both runs get it.
    #[test]
    fn compile_only_uses_the_cache_folder_play_uses() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        let data = temp.path().join("data");
        let other = temp.path().join("other cache");
        for dir in [&game, &data, &root] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                leonida_exe: root.join("leonida.exe"),
                data_dir: data,
                cache_dir: temp.path().join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };
        config.launch.advanced = format!("LEONIDA_CACHE_DIR={}", other.display());
        for kind in [Kind::Play, Kind::Shaders] {
            let child = prepare_env(&config, &root, kind).unwrap();
            assert_eq!(env_value(&child, "LEONIDA_CACHE_DIR"), Some(other.to_string_lossy().into_owned()), "{kind:?}");
        }
    }

    #[test]
    fn mfg_first_launch_menu_is_marked_seen() {
        assert_eq!(mfg_menu_marked_seen("").unwrap(), "[Overlay]\r\nFirstLaunchMenuShown=1\r\n");
        assert_eq!(
            mfg_menu_marked_seen("[Overlay]\nLayoutScale=1.5\n[Diagnostics]\nLogging=0\n").unwrap(),
            "[Overlay]\r\nLayoutScale=1.5\r\nFirstLaunchMenuShown=1\r\n[Diagnostics]\r\nLogging=0\r\n"
        );
        assert_eq!(
            mfg_menu_marked_seen("[Overlay]\r\nFirstLaunchMenuShown=0\r\n").unwrap(),
            "[Overlay]\r\nFirstLaunchMenuShown=1\r\n"
        );
        assert_eq!(mfg_menu_marked_seen("[overlay]\nFirstLaunchMenuShown = 1\n"), None);
        assert_eq!(
            mfg_menu_marked_seen("[Diagnostics]\nLogging=0").unwrap(),
            "[Diagnostics]\r\nLogging=0\r\n\r\n[Overlay]\r\nFirstLaunchMenuShown=1\r\n"
        );
    }

    #[test]
    fn mfg_unlocker_auto_resolves_and_requires_streamline() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        let mfg = root.join("mfg").join("MFGUnlocker.dll");
        fs::create_dir_all(mfg.parent().unwrap()).unwrap();
        fs::write(&mfg, b"dll").unwrap();

        // Off by default (only an RTX 20/30 turns it on, in the launcher's first start): on for this test.
        let mut launch = config::LaunchOptions::default();
        assert!(!launch.use_mfg_unlocker);
        launch.use_mfg_unlocker = true;
        assert_eq!(
            resolve_mfg_unlocker(&root, &game, &launch, false).unwrap(),
            None
        );
        assert_eq!(
            resolve_mfg_unlocker(&root, &game, &launch, true).unwrap(),
            Some(mfg.clone())
        );

        launch.use_mfg_unlocker = false;
        assert_eq!(
            resolve_mfg_unlocker(&root, &game, &launch, true).unwrap(),
            None
        );
    }
}

/// The other side of the contract: the lines `apps/leonida` writes, fed to
/// the parsers here. `apps/leonida/src/launcher_contract.rs` fixes the same
/// text on its side; who changes one line changes both, or one of the two
/// tests fails.
#[cfg(test)]
mod launcher_contract {
    use super::{
        Unmade, first_start_note, list_not_made, precompile_end, precompile_progress, precompile_start, unmade, unmade_why,
    };

    #[test]
    fn the_progress_line_is_read() {
        assert_eq!(
            precompile_progress("@progress pipelines 120 93505 340"),
            Some(("pipelines", 120, 93505, 340))
        );
        assert_eq!(
            precompile_progress("@progress shaders 2048 65536 0"),
            Some(("shaders", 2048, 65536, 0))
        );
    }

    #[test]
    fn the_known_line_is_read_and_counts_what_is_left() {
        let line = "12400 pipelines known, 4000 made before (a list), 0 bad; 8400 to make, 14 processes";
        assert_eq!(precompile_start(line), Some(8400));
        let done = "12400 pipelines known, 12400 made before (a list), 0 bad; 0 to make, 14 processes";
        assert_eq!(precompile_start(done), Some(0));
    }

    #[test]
    fn the_summary_line_ends_a_precompile() {
        assert!(precompile_end(
            "12400 made in 91 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0"
        ));
        // Written by warm.rs, but no launcher parser reads it today: kept
        // false here so that adding a reader is a visible change on both sides.
        assert!(!precompile_end(
            "12000 of 12400 kept as pipeline blobs, in 36 s"
        ));
        assert!(precompile_end(
            "The pipeline list is made: later starts make only what is missing."
        ));
    }

    #[test]
    fn the_first_start_notes_are_read() {
        assert!(first_start_note(
            "pipelines: the game met pipelines while playing that are not made yet: 12"
        ));
        assert!(first_start_note(
            "pipelines: the list was made before, nothing to make (605 ms)"
        ));
    }

    /// The first start's notes when its precompile failed or was stopped
    /// (first_start.rs `note_end`, pinned by `the_failed_note_is_the_one_the_launcher_reads`
    /// and `the_stopped_note_is_the_one_the_launcher_reads`): `list_not_made`
    /// reads both. The gave-up note and the "runs again" note are not ends.
    #[test]
    fn the_failed_and_stopped_notes_are_read() {
        assert!(list_not_made(
            "The pipeline list's precompile failed (3 pipelines not made); the next start tries again."
        ));
        assert!(list_not_made(
            "The pipeline list's precompile was stopped: the next start goes on."
        ));
        assert!(!list_not_made(
            "The pipeline list's precompile failed twice on this PC: the game starts without it."
        ));
        assert!(!list_not_made(
            "The pipeline list's precompile runs again (made here for another driver)."
        ));
    }

    /// The first start's notes that leave the list unmade (the failed and
    /// stopped notes, and the gave-up note pinned by
    /// `the_other_first_start_notes_are_the_ones_the_launcher_reads`): `unmade`
    /// reads each, and a Prepare shaders run ends saying which.
    #[test]
    fn the_notes_that_leave_the_list_unmade_are_read() {
        assert_eq!(
            unmade("The pipeline list's precompile failed (3 pipelines not made); the next start tries again."),
            Some(Unmade::Failed)
        );
        // For the second time: this one ran and has ended, and no other is begun. That is not to be told as one the
        // next start tries again. (Where the PC was short of memory it is, however often.)
        // And where it found no memory at three starts in a row, or failed twice behind a list that is made, it is tried again some day, but not by the next start.
        for (next, how) in [
            ("begins the game without it, for that was the second time.", Unmade::LastTry),
            ("does not try it again for now, for that was the second time: it waits until the game meets another pipeline or a week has passed.", Unmade::Rests),
            ("begins the game without it for now, until clearly more memory is free or a week has passed.", Unmade::Rests),
        ] {
            let note = format!("The pipeline list's precompile failed (3 pipelines not made); the next start {next}");
            assert_eq!((unmade(&note), list_not_made(&note)), (Some(how), true), "{note}");
            assert_eq!(unmade_why(&note), Some("3 pipelines not made"), "{note}");
        }
        assert_eq!(Unmade::Rests.message(), "Prepare Shaders ended: the pipeline list's precompile failed; it is not tried again right away, but later");
        assert!(Unmade::LastTry.message().ends_with("it is not tried again until the driver or the pipeline list changes, or the shader cache is cleared"));
        assert_ne!(Unmade::LastTry.message(), Unmade::GaveUp.message(), "that one did not run");
        assert_eq!(
            unmade("The pipeline list's precompile failed (the PC ran out of memory, so close other programs before the next start: 900 planned pipelines were not made and 0 were not kept as blobs); the next start goes on from there."),
            Some(Unmade::Failed)
        );
        assert_eq!(
            unmade("The pipeline list's precompile was stopped: the next start goes on."),
            Some(Unmade::Stopped)
        );
        assert_eq!(
            unmade("The pipeline list's precompile failed twice on this PC: the game starts without it (some pipelines are made while playing)."),
            Some(Unmade::GaveUp)
        );
        assert_eq!(unmade("The pipeline list's precompile runs again (made here for another driver)."), None);
        assert_eq!(unmade("The pipeline list is made: later starts make only what is missing."), None);
    }

    /// The first start's notes when no precompile ran because it could not
    /// be set up (first_start.rs `ensure`) or its process not started
    /// (`start_and_wait`), with made-up reasons (pinned by
    /// `the_could_not_be_set_up_note_is_the_one_the_launcher_reads` and
    /// `the_could_not_be_started_note_is_the_one_the_launcher_reads`):
    /// `unmade` reads both (a Prepare shaders run ends saying it could not
    /// start), and neither is the end of a precompile.
    #[test]
    fn the_not_set_up_and_not_started_notes_are_read() {
        for note in [
            "The pipeline list's precompile could not be set up (no sample device); the game starts without it.",
            "The pipeline list's precompile could not be started (sample error); the game starts without it.",
            "The pipeline list's precompile could not be set up (the PC had no memory for it at the last 3 starts, so close other programs before the next one); the game starts without it.",
        ] {
            assert_eq!(unmade(note), Some(Unmade::NotStarted), "{note}");
            assert!(!list_not_made(note), "{note}");
        }
    }
}

/// The launcher's own run of leonida.exe under Proton, without its window: the config of the launcher folder
/// MANDY_TEST_BASE, for MANDY_TEST_KIND (`play` or `shaders`). Its output goes to this test's.
#[cfg(all(test, target_os = "linux"))]
mod real_run {
    use super::*;

    #[test]
    #[ignore = "starts leonida.exe with the player's game; set MANDY_TEST_BASE and MANDY_TEST_KIND"]
    fn leonida_runs_as_the_launcher_starts_it() {
        let base = PathBuf::from(std::env::var_os("MANDY_TEST_BASE").unwrap());
        let config = Config::load(&base).unwrap();
        config.validate().unwrap();
        crate::proton_setup::ensure_ready(&config, &base, &mut |s| println!("{}", s.message), &|| false).unwrap();
        let root = runtime_dir(&config.paths.leonida_exe).unwrap();
        let kind = if std::env::var("MANDY_TEST_KIND").unwrap() == "play" { Kind::Play } else { Kind::Shaders };
        let mut first = prepare_command(&config, &root, kind).unwrap();
        if kind == Kind::Shaders {
            shader_args(&mut first, &config);
        }
        let mut run = wrap_prepared(&first, &config, &base, &root, &[], false).unwrap();
        for (key, value) in run.get_envs() {
            println!("env {}={}", key.display(), value.map(|v| v.display().to_string()).unwrap_or("(unset)".into()));
        }
        println!("{run:?}");
        let exit = run.stdin(Stdio::null()).stdout(Stdio::inherit()).stderr(Stdio::inherit()).status().unwrap();
        assert!(exit.success(), "{exit}");
    }
}

/// How a run's end is told (`run_end`) and where its precompile ends (`precompile_end`, `first_start_note`): rules
/// a test in the module above does not reach.
#[cfg(all(test, windows))]
mod run_end_and_precompile_lines {
    use std::os::windows::process::ExitStatusExt;

    use super::*;

    /// A run that ended with the exit code `code`, with the panic `panic` in its output.
    fn ended(code: u32, panic: Option<&str>) -> Result<RunReport> {
        Ok(RunReport {
            exit: ExitStatus::from_raw(code),
            unknown_prepare: false,
            compatibility_mode: false,
            panic: panic.map(str::to_owned),
            panic_said: None,
            fault: Vec::new(),
            frames: Vec::new(),
            words: Vec::new(),
            chance: None,
            removed: None,
            raised_clocks: None,
            card_lost: false,
            memory_refused: false, memory_damaged: false, damaged_file: None, unlocker: false,
            error: None,
            causes: Vec::new(),
            mods: Vec::new(),
            vendor: None, native: None,
        })
    }

    /// The status of a run of `kind`, `active` or not, before anything set it.
    fn fresh(kind: Kind, active: bool) -> Status {
        Status {
            kind,
            active,
            message: String::new(),
            done: None,
            total: None,
            share: None,
            failed: false,
            diagnostic: false,
            reason: None,
            played_secs: None,
            mods: Vec::new(),
            mod_at_fault: None,
            short_file: None,
            damaged_file: None,
            reportable: false,
            said: None,
            unmade_why: None,
            removed: None,
            raised_clocks: None,
            nvidia_compiler: false,
            smooth_motion: false,
            driver: None,
            generated_none: false, native: false, native_unused: None,
        }
    }

    /// The status `run_end` leaves for a run of `kind` that ended with `code` and `panic`.
    fn after(kind: Kind, code: u32, panic: Option<&str>) -> Status {
        let temp = tempfile::tempdir().unwrap();
        let mut status = fresh(kind, false);
        run_end(kind, false, ended(code, panic), None, &mut status, temp.path(), temp.path());
        status
    }

    /// A Rust panic in the run's output wins over its exit code: the reason is the internal error.
    #[test]
    fn a_failed_run_that_panicked_ends_as_an_internal_error() {
        let panic = Some("panicked at src/main.rs:1:1: boom");
        for kind in [Kind::Play, Kind::Shaders] {
            let status = after(kind, 0xC000_0005, panic);
            assert!(status.failed, "{kind:?}");
            assert_eq!(status.reason, Some(CrashReason::InternalError), "{kind:?}");
            assert_eq!(after(kind, 0xC000_0005, None).reason, Some(CrashReason::AccessViolation), "{kind:?}");
        }
    }

    /// The NVIDIA profile step's failures are worded from its message: failed, with no reason.
    #[test]
    fn a_failed_profile_step_has_no_reason() {
        for code in [1, 2, 0xC000_0005] {
            let status = after(Kind::Profile, code, None);
            assert!(status.failed, "{code:#x}");
            assert_eq!(status.reason, None, "{code:#x}");
        }
    }

    /// A PLAY run's end gives the seconds played, counted from the precompile's end (from the start when it had
    /// none); a Compile only run gives none.
    #[test]
    fn a_play_runs_end_counts_the_time_played_from_the_precompiles_end() {
        let folder = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut status = fresh(Kind::Play, true);
        let mut precompiled = Taken::new(Kind::Play, folder.path(), start);
        let summary = "12345 made in 678 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0";
        precompiled.line(&mut status, at(5), summary);
        assert_eq!(precompiled.played_secs(at(65)), Some(60));
        assert_eq!(Taken::new(Kind::Play, folder.path(), start).played_secs(at(30)), Some(30));
        assert_eq!(Taken::new(Kind::Shaders, folder.path(), start).played_secs(at(30)), None);
    }

    /// warm.rs writes the summary as `"{} made in {:.0} s ("` (a count, then whole seconds; the launcher contract on
    /// the game's side pins it): a line without the count, or with seconds that are not whole, is not that summary.
    #[test]
    fn the_summary_needs_its_count_and_whole_seconds() {
        assert!(precompile_end("12 made in 3 s (0 have no host pipeline, 0 ended their process); ms each: median 4.0"));
        assert!(!precompile_end("pipelines made in 3 s (0 have no host pipeline, 0 ended their process)"));
        assert!(!precompile_end("12 made in 3.5 s (0 have no host pipeline, 0 ended their process)"));
    }

    /// A first start's note is read at the start of the line (after its blanks), not anywhere in it.
    #[test]
    fn a_first_start_note_is_read_at_the_start_of_the_line_only() {
        assert!(first_start_note("  The pipeline list is made: later starts make only what is missing."));
        assert!(!first_start_note("INFO The pipeline list is made: later starts make only what is missing."));
        assert!(!first_start_note("title said: First start with this pipeline list"));
    }
}
