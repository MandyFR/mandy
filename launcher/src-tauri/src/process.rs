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
    config::{self, Config, GAME_EXE},
    settings::{self, DEFAULT, SETTINGS, Values},
    stats,
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Play,
    Shaders,
    Profile,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Shaders => "Prepare Shaders",
            Self::Profile => "NVIDIA Shader Profile",
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    kind: Kind,
    active: bool,
    message: String,
    done: Option<u64>,
    total: Option<u64>,
    failed: bool,
    /// PLAY in diagnostic mode (device-removed data on; the logs folder opens at the end).
    diagnostic: bool,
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
}

#[derive(Clone, Default)]
pub struct Runner {
    active: Arc<Mutex<Active>>,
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

fn ps_single_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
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

fn resolve_runtime_dir(root: &Path, game_dir: &Path, subdir: &str, marker: &str) -> Option<PathBuf> {
    [root.join(subdir), game_dir.join("bin").join(subdir)]
        .into_iter()
        .find(|dir| dir.join(marker).is_file())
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
            if let Some((key, value)) = trimmed.split_once('=') {
                if key.trim().eq_ignore_ascii_case("FirstLaunchMenuShown") {
                    if value.trim() == "1" {
                        return None;
                    }
                    *line = "FirstLaunchMenuShown=1".to_owned();
                    return Some(lines.join("\r\n") + "\r\n");
                }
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

fn overlay_theme_env(theme: &config::Theme) -> String {
    let mut parts = Vec::with_capacity(1 + theme.colors.len());
    parts.push(theme.preset.clone());
    for (key, value) in &theme.colors {
        parts.push(format!("{key}={value}"));
    }
    parts.join(";")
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

fn prepare_command(config: &Config, root: &Path, kind: Kind) -> Result<Command> {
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
    if launch.skip_intro {
        child.arg("-skipToIIS");
    }
    Ok(child)
}

/// "Prepare shaders"' arguments: `first-start <game exe>`, the precompile PLAY runs before the title.
fn shader_args(child: &mut Command, config: &Config) {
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

/// The child with what PLAY says to the game in its environment (and, for the shader and profile tools, their
/// arguments too); `prepare_command` adds PLAY's own arguments.
fn prepare_env(config: &Config, root: &Path, kind: Kind) -> Result<Command> {
    env_for(config, root, kind, true)
}

/// PLAY's environment for a question asked of leonida.exe (`fg-tools`, `recommend`), with nothing written: no shader
/// cache folder made, no bindings.ini created when it is missing (only an existing one is named), the MFG Unlocker's
/// first-launch menu left as it is.
fn question_env(config: &Config, root: &Path) -> Result<Command> {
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
    config::validate_path("shaderReplace", &paths.shader_replace)?;

    if writes {
        fs::create_dir_all(&paths.cache_dir).context("Creating the shader cache directory")?;
    }
    child
        .env("LEONIDA_GAME_DIR", &paths.game_dir)
        .env("LEONIDA_CACHE_DIR", &paths.cache_dir);
    let source_shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    let shader_replace = if !paths.shader_replace.as_os_str().is_empty() {
        if !paths.shader_replace.is_dir() {
            anyhow::bail!(
                "The configured shader-replace folder does not exist: {}. Extract the full mandy-win64.zip archive or fix Shader Replacements in Settings -> Advanced.",
                paths.shader_replace.display()
            );
        }
        Some(paths.shader_replace.clone())
    } else {
        [root.join("shader-replace"), source_shaders]
            .into_iter()
            .find(|path| path.is_dir())
    };
    let Some(dir) = shader_replace else {
        anyhow::bail!(
            "Missing 'shader-replace' folder next to leonida.exe ({}). Extract the full mandy-win64.zip archive (including the shader-replace folder) into one folder, not just the .exe files.",
            root.join("shader-replace").display()
        );
    };
    child.env("LEONIDA_SHADER_REPLACE", dir);
    // The data folder for the shader step too: a custom one holds the pipeline cache PLAY reads, so first-start
    // must fill that one, not the default.
    let data = config::data_dir(&paths.data_dir)?;
    child.env("LEONIDA_DATA_DIR", &data);
    if kind == Kind::Shaders {
        return Ok(child);
    }

    config::validate_path("bindings", &paths.bindings)?;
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
    let bindings_file = if !paths.bindings.as_os_str().is_empty() {
        Some(paths.bindings.clone())
    } else {
        let candidate = paths.game_dir.join("bindings.ini");
        let fallback = paths.data_dir.join("bindings.ini");
        if candidate.is_file() {
            Some(candidate)
        } else if !writes {
            fallback.is_file().then_some(fallback)
        } else if crate::bindings::save(&candidate, crate::bindings::Bindings::default()).is_ok() {
            Some(candidate)
        } else if fallback.is_file()
            || crate::bindings::save(&fallback, crate::bindings::Bindings::default()).is_ok()
        {
            Some(fallback)
        } else {
            None
        }
    };
    if let Some(bindings) = bindings_file {
        child.env("LEONIDA_MNK_BINDINGS", bindings);
    }
    child.env("LEONIDA_OVERLAY_THEME", overlay_theme_env(&config.theme));

    let launch = &config.launch;
    if let Some(mfg) = resolve_mfg_unlocker(root, &paths.game_dir, launch, streamline_dir.is_some())?
    {
        child.env("LEONIDA_MFG_UNLOCKER", mfg);
        // Mandy already configures the unlocker: keep its first-launch menu closed.
        let ini = root.join(MFG_UI_INI);
        let text = fs::read_to_string(&ini).unwrap_or_default();
        if let Some(seen) = mfg_menu_marked_seen(&text).filter(|_| writes) {
            if let Err(error) = fs::write(&ini, seen) {
                eprintln!("could not write {}: {error}", ini.display());
            }
        }
    } else if !launch.use_mfg_unlocker {
        // The player's "off" is said to the game: it finds an unlocker in `mfg\` by itself and would turn it on
        // for an RTX 20/30 otherwise. (Left unset when it is on but not found: the game reports that.)
        child.env("LEONIDA_MFG_UNLOCKER", "0");
    }
    if launch.resolution != DEFAULT {
        let resolution = SETTINGS.iter().find(|def| def.key == "resolution").unwrap();
        child.env(resolution.env.unwrap(), &launch.resolution);
    }
    if launch.dlss_preset != DEFAULT {
        child.env("LEONIDA_DLSS_PRESET", &launch.dlss_preset);
    }
    if launch.dlss_int8 != "off" {
        let dir = resolve_runtime_dir(root, &paths.game_dir, "dlss-int8", "dlssg_sm86.dll")
            .unwrap_or_else(|| root.join("dlss-int8"));
        child
            .env("LEONIDA_DLSS_INT8", &launch.dlss_int8)
            .env("LEONIDA_DLSS_INT8_DIR", dir);
    }
    let owned = [
        (launch.ultimate_edition, "9PN4LLBR8RCH"),
        (launch.vice_city_pack, "9PLVSSH8849X"),
    ]
    .into_iter()
    .filter_map(|(owned, id)| owned.then_some(id))
    .collect::<Vec<_>>();
    if !owned.is_empty() {
        child.env("LEONIDA_OWNED", owned.join(","));
    }

    child
        .env("LEONIDA_RT", &launch.rt)
        .env(
            "LEONIDA_SUBRENDER_WORKERS",
            launch.subrender_workers.to_string(),
        )
        .env(
            "LEONIDA_LAZY_PIPELINES",
            if launch.lazy_pipelines { "1" } else { "0" },
        )
        .env("LEONIDA_ULTRAWIDE", if launch.ultrawide { "1" } else { "0" });
    if let Some(bias) = launch.mip_bias {
        child.env("LEONIDA_MIP_BIAS", bias.to_string());
    }
    if let Some(cap) = launch.dstorage_cache_gb {
        child.env("LEONIDA_DSTORAGE_CACHE_GB", cap.to_string());
    }
    if let Some(language) = language {
        child.env("LEONIDA_LANGUAGE", language);
    }
    // The advanced options last, so a variable typed there wins over the launcher's own (as in Mandy).
    for (name, value) in parse_advanced(&launch.advanced).0 {
        child.env(name, value);
    }

    Ok(child)
}

/// How long the launcher waits for a question it asks leonida.exe (`fg-tools`, `recommend`) before it gives up.
const ASK_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

/// The child's output, or None when it has not ended within `limit` (it is then stopped): a question that hangs
/// leaves its card unshown instead of holding a thread. The pipes are read only until the same limit too: a child
/// that ended while a process it started still holds them gives what was read by then.
fn output_within(child: &mut Command, limit: Duration) -> std::io::Result<Option<std::process::Output>> {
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
                let _ = running.kill();
                let _ = running.wait();
                return Err(error);
            }
        }
        if Instant::now() >= deadline {
            let _ = running.kill();
            let _ = running.wait();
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

/// What the game would find for frame generation with PLAY's settings: `leonida.exe fg-tools --json` run with
/// the same environment (the card, an MFG Unlocker or OptiScaler found beside it, what is chosen and why). None
/// when this leonida.exe has no such command (an older build) or its answer is not JSON.
pub fn fg_tools(config: &Config, root: &Path) -> Result<Option<serde_json::Value>> {
    let mut child = question_env(config, root)?;
    child.current_dir(root).env("NO_COLOR", "1").arg("fg-tools").arg("--json");
    let Some(out) = output_within(&mut child, ASK_LIMIT).context("Starting leonida.exe fg-tools")? else {
        return Ok(None);
    };
    if !out.status.success() {
        return Ok(None);
    }
    Ok(parse_fg_tools(&String::from_utf8_lossy(&out.stdout)))
}

/// `leonida.exe recommend <game exe>`: the settings that work best on this PC beside what is set now (JSON), with
/// PLAY's environment so it reads the same settings file. `action` "apply" writes the proposed lines, "decline"
/// notes the player's no; anything else only reads. None when this leonida.exe has no such command. An answer
/// (apply or decline) that fails or does not end is an error (leonida.exe's last stderr line, or the limit), so the
/// launcher does not report it as done. It is not proof that nothing was written: an answer stopped at the limit
/// may have written part of the file, which the launcher reads again.
pub fn recommend(config: &Config, root: &Path, action: &str) -> Result<Option<serde_json::Value>> {
    let mut child = question_env(config, root)?;
    child.current_dir(root).env("NO_COLOR", "1").arg("recommend").arg(config.paths.game_dir.join(GAME_EXE));
    let answer = match action {
        "apply" => Some("--apply"),
        "decline" => Some("--decline"),
        _ => None,
    };
    if let Some(flag) = answer {
        child.arg(flag);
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

/// Mandy's advanced options (`parse_advanced`): `NAME=value` pairs separated by `;` or new lines, each NAME a
/// LEONIDA_* variable (`LEONIDA_` then 1 to 64 of A-Z, 0-9, _). A value in matching quotes loses them; a value with a
/// double quote or a NUL is not passed. Returns the pairs in order (a later one of the same name wins), and the
/// parts that are not such a pair (shown, not passed).
pub(crate) fn parse_advanced(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut values: Vec<(String, String)> = Vec::new();
    let mut wrong = Vec::new();
    for part in text.split([';', '\r', '\n']) {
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
    name.strip_prefix("LEONIDA_").is_some_and(|rest| {
        (1..=64).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    })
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
    if parts.next().is_some() {
        return None;
    }
    Some((phase, done.min(total), total, left))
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

/// The precompile's end: its summary ("<n> made in <s> s (...)"), the first start's "The pipeline list is made",
/// or a start with nothing to make.
fn precompile_end(text: &str) -> bool {
    let text = text.trim();
    if text.contains("The pipeline list is made") || precompile_start(text) == Some(0) {
        return true;
    }
    let Some((made, rest)) = text.split_once(" made in ") else { return false };
    let seconds = rest.split_once(" s").map(|(s, _)| s);
    made.rsplit(' ').next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && seconds.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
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

struct RunReport {
    exit: ExitStatus,
    unknown_prepare: bool,
    compatibility_mode: bool,
    /// The first Rust panic Mandy printed (`panicked at <file>:<line>`), if any.
    panic: Option<String>,
    /// Mandy's own crash report lines (`leonida: unhandled exception …` and the
    /// `title said:` lines after it), when the run ended on a fault.
    fault: Vec<String>,
}

struct Output {
    app: AppHandle,
    log: File,
    status: Status,
    /// PLAY only: the launcher's record of the runs (stats.rs), with its folder and this run's state.
    stats: Option<(PathBuf, stats::Stats, stats::Run)>,
}

impl Output {
    fn message(&mut self, message: impl Into<String>) {
        self.status.message = message.into();
        let _ = self.app.emit("process-status", &self.status);
    }

    fn lines(&mut self, lines: &[Line]) {
        for line in lines {
            let _ = writeln!(self.log, "[{}] {}", line.source, line.text);
        }
        let _ = self.app.emit("process-log", lines);
    }

    /// Takes a line of leonida.exe into the record (PLAY only) and tells the interface when it changed.
    fn record(&mut self, text: &str) {
        let Some((base, record, run)) = self.stats.as_mut() else { return };
        let Some(event) = stats::parse(text) else { return };
        if record.apply(run, event, stats::now()) {
            let _ = stats::save(base, record);
            let _ = self.app.emit("launcher-stats", &*record);
        }
    }

    /// The game's start or end (PLAY only), as Unix time.
    fn record_time(&mut self, start: bool) {
        let Some((base, record, _)) = self.stats.as_mut() else { return };
        let now = Some(stats::now());
        if start {
            record.last_start_at = now;
        } else {
            record.last_stop_at = now;
        }
        let _ = stats::save(base, record);
        let _ = self.app.emit("launcher-stats", &*record);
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

    pub fn stop(&self) -> Result<()> {
        let mut active = self.active.lock().unwrap();
        if active.kind.is_some() {
            active.cancelled = true;
            if let Some(child) = active.child.as_mut()
                && child.try_wait()?.is_none()
            {
                child.kill().context("Stopping leonida.exe")?;
            }
        }
        Ok(())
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
        // PLAY checks the game folder against the manifest's sizes first (Mandy's LAUNCHER-FILE-CHECK): a folder that
        // lacks a file starts, then stops at the title's own breakpoint while loading, with nothing to say why.
        let files_note = if kind == Kind::Play {
            Some(crate::diagnostics::play_gate(&config.paths.game_dir, &config.launch.advanced)?)
        } else {
            None
        };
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
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs.join("launcher.log"))?;
        let mut output = Output {
            app,
            log,
            status: Status {
                kind,
                active: true,
                message: String::new(),
                done: None,
                total: None,
                failed: false,
                diagnostic,
            },
            stats: (kind == Kind::Play).then(|| (base.to_owned(), stats::load(base), stats::Run::default())),
        };
        *active = Active {
            kind: Some(kind),
            child: None,
            cancelled: false,
        };
        drop(active);
        let runner = self.clone();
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
            let result = runner.run(first, &config, &root, &mut output);
            let mut active = runner.active.lock().unwrap();
            output.status.active = false;
            let message = if active.cancelled {
                if kind == Kind::Play {
                    "Game stopped".into()
                } else {
                    "Operation canceled".into()
                }
            } else {
                match result {
                    Ok(report) if report.exit.success() && report.compatibility_mode => {
                        "Shader translation finished in compatibility mode".into()
                    }
                    Ok(report) if report.exit.success() => format!("{} finished", kind.label()),
                    Ok(report) if kind == Kind::Profile && report.exit.code() == Some(3) => {
                        "NVIDIA shader profile needs no changes".into()
                    }
                    Ok(report) => {
                        output.status.failed = true;
                        if kind == Kind::Profile && report.exit.code() == Some(2) {
                            "NVIDIA shader profile requires administrator rights".into()
                        } else {
                            diagnose_exit(kind, &report, &root, &config.paths.data_dir)
                        }
                    }
                    Err(error) => {
                        output.status.failed = true;
                        format!("{error:#}")
                    }
                }
            };
            output.note(&message);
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
        output: &mut Output,
    ) -> Result<RunReport> {
        let kind = output.status.kind;
        match kind {
            Kind::Play => {
                if crate::pcsetup::ensure_gpu_preference(&config.paths.leonida_exe) {
                    output.note("leonida.exe now runs on the High performance GPU (Windows graphics preference).");
                }
                ensure_nvprofile(&config.paths.leonida_exe, root, output);
            }
            Kind::Shaders => {
                // The real precompile: the game's shaders translated and every pipeline of the shipped list made,
                // as PLAY does before the title (`run` calls the same step). An older build without it falls back
                // below.
                shader_args(&mut first, config);
            }
            Kind::Profile => {
                first.args([NV_PROFILE, "--check"]);
            }
        };
        let report = self.execute(first, output)?;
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
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        active.child = Some(child);
        drop(active);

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
        let mut fault: Vec<String> = Vec::new();
        let mut exit = None;
        let mut disconnected = false;
        let mut exited_at = None;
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
            let mut update = None;
            for line in &lines {
                output.record(&line.text);
                let lower = line.text.to_ascii_lowercase();
                if panic.is_none()
                    && let Some(at) = lower.find("panicked at ")
                {
                    panic = Some(line.text[at..].trim().to_owned());
                }
                if (fault.is_empty() && lower.contains("leonida: unhandled exception"))
                    || (!fault.is_empty() && fault.len() < 4 && lower.trim_start().starts_with("title said:"))
                {
                    fault.push(line.text.trim().trim_start_matches("leonida: ").to_owned());
                }
                unknown_prepare |= unknown_prepare_line(&lower);
                if first_start_note(&line.text) && !precompile_end(&line.text) {
                    update = Some(format!("@note {}", line.text.trim()));
                } else if precompile_end(&line.text) {
                    output.status.done = None;
                    output.status.total = None;
                    update = Some(String::new());
                } else if let Some(total) = precompile_start(&line.text) {
                    output.status.done = Some(0);
                    output.status.total = Some(total);
                    update = Some("@pipelines 0".to_owned());
                } else if let Some((phase, done, total, left)) = precompile_progress(&line.text) {
                    // The bar under PLAY: "@<phase> <seconds left>" for the interface to word; done = total ends it.
                    if done >= total {
                        output.status.done = None;
                        output.status.total = None;
                        update = Some(String::new());
                    } else {
                        output.status.done = Some(done);
                        output.status.total = Some(total);
                        update = Some(format!("@{phase} {left}"));
                    }
                } else if output.status.kind == Kind::Shaders {
                    if let Some((done, total)) = progress(&line.text) {
                        output.status.done = Some(done);
                        output.status.total = Some(total);
                        update = Some(line.text.clone());
                    } else if lower.starts_with("containers ") || lower.starts_with("programs ") {
                        update = Some(line.text.clone());
                    }
                }
            }
            // The progress lines feed the bar only, never the Output panel (one per pipeline: tens of thousands).
            lines.retain(|line| precompile_progress(&line.text).is_none());
            if !lines.is_empty() {
                output.lines(&lines);
            }
            if let Some(message) = update {
                output.message(message);
            }
            if exit.is_none() {
                exit = self
                    .active
                    .lock()
                    .unwrap()
                    .child
                    .as_mut()
                    .unwrap()
                    .try_wait()?;
                if exit.is_some() {
                    exited_at = Some(Instant::now());
                }
            }
            if exited_at.is_some_and(|time| time.elapsed() > Duration::from_secs(1)) {
                break;
            }
            if disconnected && exit.is_none() {
                thread::sleep(Duration::from_millis(60));
            }
        }
        self.active.lock().unwrap().child = None;
        Ok(RunReport {
            exit: exit.unwrap(),
            unknown_prepare,
            compatibility_mode: false,
            panic,
            fault,
        })
    }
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

fn diagnose_exit(kind: Kind, report: &RunReport, root: &Path, data_dir: &Path) -> String {
    if let Some(panic) = &report.panic {
        return diagnose_panic(kind, report.exit.code(), panic);
    }
    let mut tail = read_recent_crash_tail(root, data_dir);
    for line in &report.fault {
        tail.push('\n');
        tail.push_str(line);
    }
    diagnose_exit_code(kind, report.exit.code(), &tail)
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
        "{} stopped on an internal Mandy error{code}: {at}. Update Mandy to the latest version; if it still happens, report it on Mandy's Forgejo with your logs (Console → Open Logs Folder).",
        kind.label()
    )
}

fn diagnose_exit_code(kind: Kind, code: Option<i32>, crash_tail: &str) -> String {
    let Some(raw) = code else {
        return format!("{} ended unexpectedly", kind.label());
    };
    let hex = raw as u32;
    let lower = crash_tail.to_ascii_lowercase();
    match hex {
        0xC000_0005 if kind == Kind::Shaders => {
            "Shader preparation crashed (0xC0000005). Click Prepare Shaders again: finished shaders are kept, so it continues where it stopped. If it keeps crashing, update your GPU driver, set your Windows pagefile to System Managed, and close other heavy apps.".into()
        }
        0xC000_0005 => {
            if lower.contains("amdxc64.dll") {
                "Crash (0xC0000005 in AMD shader compiler): Update your AMD Radeon driver, delete the cache folder, and try Series S.".into()
            } else if lower.contains("nvwgf2umx.dll") || lower.contains("sl.interposer") || lower.contains("mfgunlocker") {
                "Crash (0xC0000005 in NVIDIA / Frame Gen driver): Try turning off Built-in MFG-Unlocker or Frame Generation, and update your NVIDIA driver.".into()
            } else if lower.contains("leonida-image-") {
                "Crash (0xC0000005 inside game code): Check that your Windows pagefile is System Managed (at least 2x RAM) and verify your game .rpf files are not corrupted.".into()
            } else {
                "Crash (0xC0000005 access violation): Try disabling Built-in MFG-Unlocker in Settings -> Upscaling, ensure Windows pagefile is System Managed, and check crashes.log in Open Logs Folder.".into()
            }
        }
        0x887A_0005 | 0x887A_0006 => {
            "GPU Driver Reset / Device Removed (0x887A0005): On NVIDIA, raise the NVIDIA shader heap in Prepare the PC (PLAY asks for it once). On 8 GB GPUs, use Series S and close browsers/overlays.".into()
        }
        0xC000_0409 => {
            "Out of VRAM / Pagefile or Integrated GPU selected (0xC0000409): Set leonida.exe to High Performance GPU in Windows Graphics Settings, use Series S, and ensure Windows Virtual Memory (pagefile) is System Managed.".into()
        }
        0x8000_0003 => {
            if lower.contains("+0x3e42541") {
                "Game Assertion (0x80000003): Missing data\\ttdb\\graphics\\ttdb_graphics.ttpf in your game folder. Re-verify your game dump.".into()
            } else if lower.contains("+0x2237178") || lower.contains("+0x2237320") {
                "Game Assertion (0x80000003): Missing or corrupted appdata0.rpf. Ensure game_scarlett_master.exe is in the same folder as your .rpf files.".into()
            } else if lower.contains("+0x2219650") {
                "Game Assertion (0x80000003): Series S does not support Native/DLAA upscaler mode. Set Upscaler Mode to Quality or Performance.".into()
            } else if lower.contains("+0x1ce6e13") || lower.contains("+0x29defb1") {
                "Game Assertion (0x80000003): Corrupted or truncated .rpf archive in your game folder. Re-copy your game files.".into()
            } else if lower.contains("+0x2215c35") || lower.contains("+0x23cf683") {
                "30-Second Hang Watchdog (0x80000003): First-time shader/pipeline compile took over 30s. Simply click Play again — compiled shaders are already saved!".into()
            } else {
                "Game Assertion / Breakpoint (0x80000003): Check data\\7952987A\\crashes.log for the +0x offset, or verify your game files.".into()
            }
        }
        0xE06D_7363 => diagnose_cpp_exception(kind, crash_tail),
        78 => {
            "Unsupported GPU (exit 78): Your GPU does not support DirectX 12 Hardware Ray Tracing (DXR), which GTA VI requires (RTX 20-series / RX 6000-series or newer).".into()
        }
        _ => format!("{} ended with exit code {raw} ({hex:#010x})", kind.label()),
    }
}

/// An unhandled C++ exception (0xE06D7363): thrown by the game or by a graphics
/// component (driver, Streamline, frame generation). Mandy's crash line names
/// what was thrown; it is shown, with a hint for the causes it points to.
fn diagnose_cpp_exception(kind: Kind, crash_tail: &str) -> String {
    let lower = crash_tail.to_ascii_lowercase();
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
    let hint = if lower.contains("887a0005") || lower.contains("887a0006") || lower.contains("887a0007") {
        "The GPU driver reset: raise the NVIDIA shader heap in Prepare the PC, use Series S on 8 GB cards, and close browsers and overlays."
    } else if lower.contains("8007000e") || lower.contains("bad_alloc") || lower.contains("out of memory") {
        "Windows ran out of memory: set your pagefile to System Managed and close other heavy apps."
    } else if lower.contains("sl.") || lower.contains("mfgunlocker") || lower.contains("nvngx") {
        "It came from DLSS / Frame Generation: turn off Built-in MFG-Unlocker or Frame Generation and update your NVIDIA driver."
    } else {
        "Update your GPU driver, try with Frame Generation and Built-in MFG-Unlocker off, and click Play again. If it keeps happening, report it on Mandy's Forgejo with your logs (Console -> Open Logs Folder)."
    };
    message.push_str(hint);
    message
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn a_process_left_holding_the_pipes_does_not_hold_the_answer_past_the_limit() {
        // The shell ends at once; the sleeper it starts in the background keeps its stdout and stderr open.
        #[cfg(windows)]
        let mut child = {
            let mut child = Command::new("cmd");
            child.args(["/C", "echo hello & start /B ping -n 11 127.0.0.1 >nul"]);
            child
        };
        #[cfg(not(windows))]
        let mut child = {
            let mut child = Command::new("sh");
            child.args(["-c", "echo hello; sleep 10 &"]);
            child
        };
        let start = Instant::now();
        let out = output_within(&mut child, Duration::from_secs(1)).unwrap().expect("the shell ended");
        assert!(start.elapsed() < Duration::from_secs(5), "held until the sleeper ended: {:?}", start.elapsed());
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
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
        let message = diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), tail);
        assert!(message.contains("0xE06D7363"), "{message}");
        assert!(message.contains("D3D12 XDXR Error:"), "{message}");
        let message = diagnose_exit_code(Kind::Play, Some(0xE06D_7363_u32 as i32), "");
        assert!(message.contains("Update your GPU driver"), "{message}");
        assert!(!message.contains("exit code"), "{message}");
    }

    #[test]
    fn shader_prepare_crashes_get_their_own_advice() {
        let message = diagnose_exit_code(Kind::Shaders, Some(0xC000_0005_u32 as i32), "");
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
    }

    #[test]
    fn nv_heap_size_is_mandys() {
        assert_eq!(nv_heap_mb_for(Some(8 << 30)), 1024);
        assert_eq!(nv_heap_mb_for(Some((8 << 30) - 1)), 1024);
        assert_eq!(nv_heap_mb_for(Some((12usize) << 30)), 2048);
        assert_eq!(nv_heap_mb_for(None), 1024);
    }

    #[test]
        fn precompile_start_end_and_notes() {
        let start = "94112 pipelines known, 36709 made before (a list), 0 bad; 94112 to make, 14 processes";
        assert_eq!(precompile_start(start), Some(94112));
        assert!(!precompile_end(start));
        assert!(precompile_end("94112 pipelines known, 94112 made before (a list), 0 bad; 0 to make, 14 processes"));
        assert!(precompile_end("94112 made in 377 s (3 have no host pipeline, 0 ended their process); ms each: 4"));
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
        assert_eq!(precompile_progress("@progress pipelines 1 2 3 4"), None);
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

    #[test]
    fn play_sets_dlss_int8_environment_only_when_enabled() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("launcher");
        let game = temp.path().join("game");
        let runtime = game.join("bin").join("dlss-int8");
        fs::create_dir_all(&runtime).unwrap();
        fs::write(runtime.join("dlssg_sm86.dll"), b"marker").unwrap();
        fs::write(game.join(GAME_EXE), b"exe").unwrap();
        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                leonida_exe: root.join("leonida.exe"),
                data_dir: temp.path().join("data"),
                cache_dir: temp.path().join("cache"),
                ..Default::default()
            },
            ..Default::default()
        };

        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(child.get_envs().all(|(key, value)| {
            !key.to_string_lossy().starts_with("LEONIDA_DLSS_INT8") || value.is_none()
        }));

        config.launch.dlss_int8 = "m-int8".into();
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        let env: std::collections::HashMap<_, _> = child.get_envs().collect();
        assert_eq!(
            env[std::ffi::OsStr::new("LEONIDA_DLSS_INT8")],
            Some(std::ffi::OsStr::new("m-int8"))
        );
        assert_eq!(
            env[std::ffi::OsStr::new("LEONIDA_DLSS_INT8_DIR")],
            Some(runtime.as_os_str())
        );
    }

    /// A launcher folder (`bin`, with shader-replace), a game folder with its executable and a data folder under
    /// `temp`, and the config naming them.
    fn fixture(temp: &Path) -> (PathBuf, PathBuf, PathBuf, Config) {
        let root = temp.join("bin");
        let game = temp.join("game");
        let data = temp.join("data");
        for dir in [&game, &data, &root.join("shader-replace")] {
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

    #[test]
    fn play_arguments_are_exactly_runs() {
        let temp = tempfile::tempdir().unwrap();
        let (root, game, _, mut config) = fixture(temp.path());
        let exe = game.join(GAME_EXE).to_string_lossy().into_owned();

        config.launch.console = "series-x".into();
        config.launch.skip_intro = false;
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(args(&child), ["run", exe.as_str(), "--execute", "--console", "series-x", "--"]);

        config.launch.stream_budget = Some(3000);
        config.launch.card_budget = Some(1200);
        config.launch.skip_intro = true;
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(
            args(&child),
            [
                "run", exe.as_str(), "--execute", "--console", "series-x", "--stream-budget", "3000", "--card-budget", "1200",
                "--", "-skipToIIS",
            ]
        );
    }

    #[test]
    fn mfg_unlocker_off_is_said_to_the_game() {
        let temp = tempfile::tempdir().unwrap();
        let (root, _, _, mut config) = fixture(temp.path());
        config.launch.use_mfg_unlocker = false;
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_MFG_UNLOCKER").as_deref(), Some("0"));

        // On but not found (no Streamline here): left unset, the game reports it.
        config.launch.use_mfg_unlocker = true;
        let child = prepare_command(&config, &root, Kind::Play).unwrap();
        assert_eq!(env_value(&child, "LEONIDA_MFG_UNLOCKER"), None);
    }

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

    #[test]
    fn questions_write_nothing_play_does() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        let data = temp.path().join("data");
        for dir in [&game, &data, &root.join("shader-replace"), &root.join("mfg"), &root.join("streamline")] {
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
        let env: std::collections::HashMap<_, _> = child.get_envs().collect();
        assert!(!env.contains_key(std::ffi::OsStr::new("LEONIDA_MNK_BINDINGS")), "no bindings.ini to name");
        assert_eq!(
            env[std::ffi::OsStr::new("LEONIDA_MFG_UNLOCKER")],
            Some(root.join("mfg").join("MFGUnlocker.dll").as_os_str()),
            "the same unlocker as PLAY"
        );

        // An existing bindings.ini is named, as PLAY names it.
        fs::write(data.join("bindings.ini"), b"").unwrap();
        let child = question_env(&config, &root).unwrap();
        let env: std::collections::HashMap<_, _> = child.get_envs().collect();
        assert_eq!(
            env[std::ffi::OsStr::new("LEONIDA_MNK_BINDINGS")],
            Some(data.join("bindings.ini").as_os_str())
        );
        fs::remove_file(data.join("bindings.ini")).unwrap();

        // PLAY itself still makes what the game needs.
        prepare_env(&config, &root, Kind::Play).unwrap();
        assert!(game.join("bindings.ini").is_file());
        assert!(root.join(MFG_UI_INI).is_file());
        assert!(temp.path().join("cache").is_dir());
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
    use super::{first_start_note, precompile_end, precompile_progress, precompile_start};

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
        let line = "94112 pipelines known, 36709 made before (a list), 0 bad; 57403 to make, 14 processes";
        assert_eq!(precompile_start(line), Some(57403));
        let done = "94112 pipelines known, 94112 made before (a list), 0 bad; 0 to make, 14 processes";
        assert_eq!(precompile_start(done), Some(0));
    }

    #[test]
    fn the_summary_line_ends_a_precompile() {
        assert!(precompile_end(
            "94112 made in 377 s (3 have no host pipeline, 0 ended their process); ms each: median 4.0"
        ));
        // Written by warm.rs, but no launcher parser reads it today: kept
        // false here so that adding a reader is a visible change on both sides.
        assert!(!precompile_end(
            "90000 of 94112 kept as pipeline blobs, in 36 s"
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
}
