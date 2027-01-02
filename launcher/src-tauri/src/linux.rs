//! Linux-native runtime integration for Mandy Launcher:
//! - Wine/Proton path translation (`Z:\...`) and runner detection (`umu-run`, Proton, Wine)
//! - Command wrapping (prefix isolation, `d3dcompiler_47=n,b`, `LEONIDA_AGILITY=0`, GameMode, PRIME offload, VKD3D)
//! - Hardware detection via sysfs (`/sys/class/drm`), `vulkaninfo` and `nvidia-smi`
//! - Virtual memory / swap + zram + `vm.max_map_count` inspection and `pkexec` fixes (Btrfs-aware swapfile)
//! - Native `d3dcompiler_47.dll` detection (`proton_setup.rs` installs it)
//! - `statvfs` disk space, `/proc/mounts` drives, and XDG desktop integration (`xdg-open` / FileManager1)

use std::{
    collections::{BTreeSet, HashSet},
    ffi::OsString,
    fs,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::PermissionsExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

use crate::{config::Config, selfinstall::Drive};

// ---------------------------------------------------------------------------
// Path translation (Linux <-> Wine Z:\)
// ---------------------------------------------------------------------------

/// Converts a Linux path (`/home/user/game`) to a Wine `Z:` path (`Z:\home\user\game`).
/// Existing Windows drive paths (`C:\...`) are returned as-is.
pub fn to_wine_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return raw.replace('/', "\\");
    }
    if raw == "/" {
        return "Z:\\".to_owned();
    }
    let trimmed = raw.trim_start_matches('/');
    format!("Z:\\{}", trimmed.replace('/', "\\"))
}

/// Converts a Wine path (`X:\...`, `C:\...`, `Z:\...`) back to a Linux path using the prefix's
/// `dosdevices` drive symlinks, falling back to `/` for `Z:` when no prefix link is present.
pub fn from_wine_path_in_prefix(prefix: &Path, text: &str) -> PathBuf {
    let trimmed = text.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = trimmed[2..].replace('\\', "/");
        let rel = rest.trim_start_matches('/');
        for dos_dir in [prefix.join("dosdevices"), prefix.join("pfx/dosdevices")] {
            let link = dos_dir.join(format!("{drive}:"));
            let target = fs::canonicalize(&link).ok().or_else(|| {
                fs::read_link(&link)
                    .ok()
                    .map(|t| if t.is_absolute() { t } else { dos_dir.join(t) })
            });
            if let Some(root) = target {
                return if rel.is_empty() { root } else { root.join(rel) };
            }
        }
        if drive == 'z' {
            return if rel.is_empty() {
                PathBuf::from("/")
            } else {
                PathBuf::from(format!("/{rel}"))
            };
        }
    }
    PathBuf::from(trimmed.replace('\\', "/"))
}

// ---------------------------------------------------------------------------
// Running games (`/proc`)
// ---------------------------------------------------------------------------

/// What the launcher asks leonida.exe itself, a few seconds each under Wine: no game runs, and nothing it holds open
/// is lost when its file is replaced.
const QUESTIONS: &[&[u8]] = &[b"config", b"displays", b"fg-tools", b"recommend", b"zip-logs"];

/// The path a leonida.exe was started with, from its `/proc/<pid>/cmdline`. Wine writes the Windows command line there
/// (`X:\Mandy\leonida.exe`, `run`, ...) while the process is named after its thread, and its file is Wine's own. The
/// wrappers around it (umu-run, Proton's script, `start.exe`) name leonida.exe too, further on.
fn leonida_started_as(cmdline: &[u8]) -> Option<String> {
    let mut words = cmdline.split(|byte| *byte == 0);
    let path = String::from_utf8_lossy(words.next()?).into_owned();
    let name = path.rsplit(['/', '\\']).next()?;
    // Its command may follow an option (`--lang en zip-logs`); what follows `--` is the game's.
    let question = words.take_while(|word| *word != b"--").any(|word| QUESTIONS.contains(&word));
    (name.eq_ignore_ascii_case("leonida.exe") && !question).then_some(path)
}

/// The folder of the leonida.exe that process `proc` (`/proc/<pid>`) started as `path`: through the drives of its own
/// prefix, else the folder it runs in, which the launcher makes leonida.exe's. None when Linux does not say it
/// (another user's).
fn game_folder(proc: &Path, path: &str) -> Option<PathBuf> {
    let environ = fs::read(proc.join("environ")).unwrap_or_default();
    let value = |key: &str| {
        environ.split(|byte| *byte == 0).find_map(|entry| {
            let value = entry.strip_prefix(key.as_bytes())?.strip_prefix(b"=")?;
            (!value.is_empty()).then(|| PathBuf::from(OsString::from_vec(value.to_vec())))
        })
    };
    // Wine's own default, for one started by hand.
    let prefix = value("WINEPREFIX")
        .or_else(|| value("STEAM_COMPAT_DATA_PATH"))
        .or_else(|| value("HOME").map(|home| home.join(".wine")))
        .unwrap_or_default();
    let exe = from_wine_path_in_prefix(&prefix, path);
    let folder = exe.parent().filter(|dir| dir.is_absolute() && dir.is_dir()).map(Path::to_owned);
    folder.or_else(|| fs::read_link(proc.join("cwd")).ok())
}

/// The folder of each leonida.exe that plays or prepares the game on this PC, whoever started it (none when Linux does
/// not say it).
pub fn running_games() -> Vec<Option<PathBuf>> {
    let mut games = Vec::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let is_process = entry.file_name().as_encoded_bytes().iter().all(u8::is_ascii_digit);
        let proc = entry.path();
        // One that has ended, waited for by nobody yet, has no command line.
        if is_process && let Some(path) = fs::read(proc.join("cmdline")).ok().and_then(|line| leonida_started_as(&line)) {
            games.push(game_folder(&proc, &path));
        }
    }
    games
}

// ---------------------------------------------------------------------------
// Compatibility runner detection (`umu-run`, Proton, Wine)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunnerKind {
    Umu,
    Proton,
    Wine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedRunner {
    pub kind: RunnerKind,
    pub binary: PathBuf,
    pub proton_dir: Option<PathBuf>,
    pub label: String,
}

/// Default Wine prefix used when the player has not chosen a custom prefix.
pub fn default_wine_prefix(base: &Path) -> PathBuf {
    base.join("prefix")
}

/// Effective Wine prefix for `config`: `config.paths.wine_prefix` when set, else `<base>/prefix`.
pub fn effective_wine_prefix(config: &Config, base: &Path) -> PathBuf {
    if !config.paths.wine_prefix.as_os_str().is_empty() {
        config.paths.wine_prefix.clone()
    } else {
        default_wine_prefix(base)
    }
}

pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

/// True when `dir` is an actual Valve/GE Proton installation directory (contains an executable `proton` script
/// alongside `files/` or `dist/`). This avoids matching unrelated executables named `proton` (e.g. Triton profiler).
pub fn is_valid_proton_dir(dir: &Path) -> bool {
    is_executable_file(&dir.join("proton"))
        && (dir.join("files").is_dir() || dir.join("dist").is_dir())
}

/// The oldest Proton taken by itself. The vkd3d-proton of Proton 10 knows nothing of the descriptor heap the game runs
/// with on NVIDIA ([`vkd3d_config`]); the game was played with GE-Proton11. A build chosen in Settings is used
/// whatever its version: PC Setup says so.
pub const MIN_PROTON: u64 = 11;

/// Searches standard Steam, Flatpak Steam, and system compatibility-tool directories for Proton installations of
/// [`MIN_PROTON`] or newer. One that does not say its version is left to the player's own choice.
pub fn find_proton_dirs() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![PathBuf::from("/usr/share/steam/compatibilitytools.d")];
    roots.extend(crate::proton_setup::compat_dir());
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.extend([
            home.join(".local/share/Steam/compatibilitytools.d"),
            home.join(".steam/root/compatibilitytools.d"),
            home.join(".var/app/com.valvesoftware.Steam/data/Steam/compatibilitytools.d"),
            home.join(".local/share/Steam/steamapps/common"),
            home.join(".var/app/com.valvesoftware.Steam/data/Steam/steamapps/common"),
        ]);
    }
    protons_in(&roots)
}

fn protons_in(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || !is_valid_proton_dir(&path) || proton_major(&path).is_none_or(|major| major < MIN_PROTON) {
                continue;
            }
            let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if seen.insert(key) {
                found.push(path);
            }
        }
    }
    newest_proton_first(&mut found);
    found
}

/// The version a Proton build is of (11 for `GE-Proton11-19` and `cachyos-11.0-…`): the first number in the name its
/// `version` file gives after the build's time, else in its folder's name. A date (`hotfix-20261201`) is no version.
fn proton_major(dir: &Path) -> Option<u64> {
    let number = |name: &str| {
        let from = name.find(|c: char| c.is_ascii_digit())?;
        let digits = &name[from..];
        digits[..digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len())].parse().ok().filter(|major| *major < 1000)
    };
    let version = fs::read_to_string(dir.join("version")).unwrap_or_default();
    version
        .split_whitespace()
        .nth(1)
        .and_then(number)
        .or_else(|| number(&dir.file_name()?.to_string_lossy()))
}

/// Whether `runner` is a Proton known to be older than [`MIN_PROTON`]: one chosen in Settings.
pub fn is_too_old(runner: &DetectedRunner) -> bool {
    runner.proton_dir.as_deref().and_then(proton_major).is_some_and(|major| major < MIN_PROTON)
}

/// The newest version first, GE-Proton before the others of the same one.
fn newest_proton_first(found: &mut [PathBuf]) {
    found.sort_by(|a, b| {
        let name = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let rank = |p: &Path| {
            let n = name(p).to_ascii_lowercase();
            if n.contains("ge-proton") {
                0u8
            } else if n.contains("experimental") {
                1
            } else if n.contains("cachyos") || n.contains("proton") {
                2
            } else {
                3
            }
        };
        proton_major(b)
            .cmp(&proton_major(a))
            .then_with(|| rank(a).cmp(&rank(b)))
            .then_with(|| natural_cmp(&name(b), &name(a)))
    });
}

/// Natural version comparison splitting numeric runs (`u64`) from text chunks so `11-19` > `11-9`.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn next_chunk(s: &str) -> Option<(Result<u64, &str>, &str)> {
        let first = s.as_bytes().first()?;
        let is_digit = first.is_ascii_digit();
        let end = s
            .char_indices()
            .find(|&(_, c)| c.is_ascii_digit() != is_digit)
            .map_or(s.len(), |(i, _)| i);
        let (head, tail) = s.split_at(end);
        let token = if is_digit {
            Ok(head.parse::<u64>().unwrap_or(0))
        } else {
            Err(head)
        };
        Some((token, tail))
    }

    let (mut ra, mut rb) = (a, b);
    loop {
        match (next_chunk(ra), next_chunk(rb)) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some((ta, na)), Some((tb, nb))) => {
                let ord = match (ta, tb) {
                    (Ok(va), Ok(vb)) => va.cmp(&vb),
                    (Err(sa), Err(sb)) => sa.cmp(sb),
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ra = na;
                rb = nb;
            }
        }
    }
}

/// Finds an executable binary on `$PATH`.
pub fn which(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn proton_dir_from_override(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    if path.is_dir() && is_valid_proton_dir(path) {
        return Some(path.to_owned());
    }
    if path.is_file()
        && path.file_name().and_then(|n| n.to_str()) == Some("proton")
        && let Some(parent) = path.parent()
        && is_valid_proton_dir(parent)
    {
        return Some(parent.to_owned());
    }
    None
}

fn wine_bin_from_override(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    if is_executable_file(path)
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("wine"))
    {
        return Some(path.to_owned());
    }
    if path.is_dir() {
        for sub in ["bin/wine", "bin/wine64", "files/bin/wine"] {
            let candidate = path.join(sub);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn steam_client_install_path() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for candidate in [
            home.join(".local/share/Steam"),
            home.join(".steam/root"),
            home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
        ] {
            if candidate.is_dir() {
                return candidate;
            }
        }
        return home.join(".local/share/Steam");
    }
    PathBuf::from("/tmp")
}

/// umu-launcher: the PC's own, else the one the launcher downloaded.
pub fn umu_run() -> Option<PathBuf> {
    which("umu-run").or_else(crate::proton_setup::own_umu)
}

/// Whether there is a Proton build to use: the one chosen in Settings, or one found on this PC.
pub fn has_proton(config: &Config) -> bool {
    proton_dir_from_override(&config.paths.proton_path).is_some() || !find_proton_dirs().is_empty()
}

/// Detects the active compatibility runner according to `config.launch.linux_runner` and `config.paths.proton_path`.
pub fn detect_runner(config: &Config) -> Option<DetectedRunner> {
    let custom = &config.paths.proton_path;
    let custom_proton = proton_dir_from_override(custom);
    let first_proton = custom_proton
        .clone()
        .or_else(|| find_proton_dirs().into_iter().next());

    let make_umu = |umu: PathBuf, proton: Option<PathBuf>| {
        let label = match &proton {
            Some(dir) => {
                let name = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("umu-run ({name})")
            }
            None => "umu-run (auto Proton)".to_owned(),
        };
        DetectedRunner {
            kind: RunnerKind::Umu,
            binary: umu,
            proton_dir: proton,
            label,
        }
    };

    let make_proton = |dir: PathBuf| {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Proton".into());
        DetectedRunner {
            kind: RunnerKind::Proton,
            binary: dir.join("proton"),
            proton_dir: Some(dir),
            label: name,
        }
    };

    let make_wine = |bin: PathBuf| DetectedRunner {
        kind: RunnerKind::Wine,
        binary: bin,
        proton_dir: None,
        label: "Wine".to_owned(),
    };

    match config.launch.linux_runner.as_str() {
        "umu" => umu_run().map(|umu| make_umu(umu, first_proton)),
        "proton" => first_proton.map(make_proton),
        "wine" => wine_bin_from_override(custom)
            .or_else(|| which("wine"))
            .or_else(|| which("wine64"))
            .map(make_wine),
        _ => {
            if let Some(umu) = umu_run() {
                return Some(make_umu(umu, first_proton));
            }
            if let Some(proton) = first_proton {
                return Some(make_proton(proton));
            }
            wine_bin_from_override(custom)
                .or_else(|| which("wine"))
                .or_else(|| which("wine64"))
                .map(make_wine)
        }
    }
}

/// Validates a custom runner path selected in Settings (`protonPath`).
pub fn validate_runner_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    ensure!(path.is_absolute(), "Choose an absolute path");
    if proton_dir_from_override(path).is_some() || wine_bin_from_override(path).is_some() {
        return Ok(());
    }
    bail!("Select a Proton folder (with proton and files/), a proton script, or a wine executable")
}

// ---------------------------------------------------------------------------
// Command wrapping & process-group termination
// ---------------------------------------------------------------------------

const PATH_ENV_VARS: &[&str] = &[
    "LEONIDA_GAME_DIR",
    "LEONIDA_CACHE_DIR",
    "LEONIDA_DATA_DIR",
    "LEONIDA_SHADER_REPLACE",
    "LEONIDA_DLSS_PATH",
    "LEONIDA_FSR_PATH",
    "LEONIDA_STREAMLINE_DIR",
    "LEONIDA_XESS_PATH",
    "LEONIDA_DLSS_NR_DIR",
    "LEONIDA_DLSS_NR_COMPAT_DIR",
    "LEONIDA_PIPELINE_CACHE_DIR",
];

fn should_translate_env_value(key: &str, value: &str) -> bool {
    if PATH_ENV_VARS.contains(&key) {
        return true;
    }
    key == "LEONIDA_MFG_UNLOCKER" && value != "0" && value != "1"
}

/// Merges comma/semicolon-separated environment tokens without duplicating entries.
pub fn merge_env_tokens(existing: Option<&str>, additions: &[&str], sep: char) -> String {
    let mut parts: Vec<String> = existing
        .unwrap_or("")
        .split(sep)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    for &add in additions {
        if !parts.iter().any(|p| p.eq_ignore_ascii_case(add)) {
            parts.push(add.to_owned());
        }
    }
    parts.join(&sep.to_string())
}

/// Reads the Proton build label from `<proton_dir>/version` (e.g. `"1797275376 GE-Proton11-19"` -> `"GE-Proton11-19"`).
fn proton_version_label(proton_dir: &Path) -> Option<String> {
    let text = fs::read_to_string(proton_dir.join("version")).ok()?;
    let line = text.lines().find(|l| !l.trim().is_empty())?.trim();
    let label = line.split_whitespace().nth(1).unwrap_or(line);
    (!label.is_empty()).then(|| label.to_owned())
}

/// The file in a prefix that says which Proton build last set it up. Proton's own `version` file cannot: it holds the
/// prefix format (`11.0-100`), which builds share, not the build.
const SETUP_MARK: &str = ".mandy-proton";

/// Has Proton put its CUDA library (`nvcuda.dll`, in GE-Proton) into the prefix it sets up. MFG Unlocker asks it which card
/// this is: without an answer it leaves out what an RTX 30 needs, and DLSS frame generation makes no frame. Proton takes
/// it only on an NVIDIA card, and a build without that library passes over this.
const PROTON_CUDA: (&str, &str) = ("PROTON_NVIDIA_NVCUDA", "1");
/// Has the game load that library, which `runinprefix` leaves out like every other choice of Proton's.
const CUDA_OVERRIDE: &str = "nvcuda=n,b";

/// Whether the game is started with MFG Unlocker, by the variables it gets.
fn starts_the_unlocker(envs: &[(String, OsString)]) -> bool {
    envs.iter().any(|(key, value)| key == "LEONIDA_MFG_UNLOCKER" && !value.is_empty() && value != "0")
}

/// What [`SETUP_MARK`] holds for `runner`: the build's folder and its version, as an update may keep the folder, and what
/// it was asked for beyond its own choice ([`PROTON_CUDA`]).
fn setup_mark(runner: &DetectedRunner) -> String {
    let dir = runner.proton_dir.as_deref();
    format!(
        "{}\n{}\n{}\n",
        dir.map(|d| fs::canonicalize(d).unwrap_or_else(|_| d.to_owned()).display().to_string()).unwrap_or_default(),
        dir.and_then(proton_version_label).unwrap_or_default(),
        PROTON_CUDA.0
    )
}

/// Whether `prefix` is still to be made, or was last set up by another Proton build than `runner`'s.
pub fn prefix_needs_sync(runner: &DetectedRunner, prefix: &Path) -> bool {
    !prefix_is_ready(runner, prefix)
        || (runner.kind != RunnerKind::Wine
            && fs::read_to_string(prefix.join(SETUP_MARK)).ok() != Some(setup_mark(runner)))
}

/// Notes that `runner` set `prefix` up ([`prefix_needs_sync`]).
pub fn mark_prefix(runner: &DetectedRunner, prefix: &Path) -> Result<()> {
    fs::write(prefix.join(SETUP_MARK), setup_mark(runner)).context("Writing in the Wine prefix")
}

/// The `drive_c` of a prefix: umu-run's and Wine's are the folder itself, Proton's is in `pfx`.
pub fn drive_c(prefix: &Path) -> Option<PathBuf> {
    [prefix.join("drive_c"), prefix.join("pfx/drive_c")].into_iter().find(|dir| dir.is_dir())
}

/// Whether leonida.exe can start in `prefix`: made, with vkd3d-proton in it when Proton runs it.
pub fn prefix_is_ready(runner: &DetectedRunner, prefix: &Path) -> bool {
    drive_c(prefix).is_some_and(|c| {
        c.join("windows/system32").is_dir()
            && (runner.kind == RunnerKind::Wine || c.join("windows/system32/d3d12core.dll").is_file())
    })
}

/// The command that makes `prefix`, or brings it to the runner's version: Proton copies DXVK, vkd3d-proton and, on an
/// NVIDIA card, NVAPI and NGX into it. `runinprefix`, which starts the game, leaves that step out.
pub fn prefix_command(runner: &DetectedRunner, prefix: &Path) -> Command {
    let mut init = Command::new(&runner.binary);
    init.env("WINEDEBUG", "-all");
    if runner.kind != RunnerKind::Wine {
        init.env(PROTON_CUDA.0, PROTON_CUDA.1);
    }
    match runner.kind {
        RunnerKind::Umu => {
            init.env("WINEPREFIX", prefix).env("GAMEID", "0").env_remove("PROTON_VERB");
            if let Some(dir) = &runner.proton_dir {
                init.env("PROTONPATH", dir);
            }
            init.arg("");
        }
        RunnerKind::Proton => {
            init.env("STEAM_COMPAT_DATA_PATH", prefix)
                .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam_client_install_path())
                .args(["waitforexitandrun", "wineboot"]);
        }
        RunnerKind::Wine => {
            // No Mono or Gecko question: nothing here uses them.
            init.env("WINEPREFIX", prefix)
                .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
                .args(["wineboot", "-u"]);
        }
    }
    init
}

/// vkd3d-proton's options for NVIDIA cards, against GPU faults (Xid 13, 31 and 109: the game stops on 0x887A0005) in
/// this title on an RTX 3060 with driver 620.85.02: one queue, and no `VK_NV_raw_access_chains`. Not
/// `no_descriptor_heap`: vkd3d-proton's older descriptor path, which that asks for, is the one that faults here. A
/// value the player sets, in the environment or in the advanced options, replaces these.
const NVIDIA_VKD3D_CONFIG: &str = "single_queue";
const NVIDIA_VKD3D_DISABLE_EXTENSIONS: &str = "VK_NV_raw_access_chains";

/// Whether vkd3d-proton is to use one queue ([`NVIDIA_VKD3D_CONFIG`]) on `card`: NVIDIA's, and an ASRock BC-250 (two
/// numbers). Mesa calls the compute queue of that chip broken and leaves it out. The RADV with DirectMesh, which the game
/// needs there, has it again, for a kernel with fixes of its own, and nothing here can see whether this is one.
/// vkd3d-proton puts copies on that queue too. Read in their source, not tried on the board.
fn wants_one_queue(card: &LinuxGpu) -> bool {
    card.vendor == 0x10de || is_bc_250(card)
}

/// An ASRock BC-250, by its chip's two numbers.
pub fn is_bc_250(card: &LinuxGpu) -> bool {
    matches!((card.vendor, card.device), (0x1002, 0x13fe | 0x143f))
}

/// What vkd3d-proton needs for the native engine. Its preparation is a process beside the game's and hands it what the card's
/// compiler made in a file of its own (`pipelines.bin`). Without this vkd3d puts next to nothing in there, 112 bytes to a
/// pipeline, and leaves it to the driver's cache, where NVIDIA's gives each process that runs a file of its own.
const NATIVE_VKD3D_CONFIG: &str = "pipeline_library_app_cache";

/// `VKD3D_CONFIG`: what the player has `chosen`, else ours for a card with `one_queue`. `native`: the native engine plays;
/// `diagnostic` adds vkd3d-proton's fault report. None: nothing to say.
fn vkd3d_config(chosen: Option<&str>, one_queue: bool, native: bool, diagnostic: bool) -> Option<String> {
    let base = chosen.or(one_queue.then_some(NVIDIA_VKD3D_CONFIG));
    let added: Vec<&str> = native.then_some(NATIVE_VKD3D_CONFIG).into_iter().chain(diagnostic.then_some("fault")).collect();
    (base.is_some() || !added.is_empty()).then(|| merge_env_tokens(base, &added, ','))
}

/// What the drivers are told for the card the game runs on, the first of `gpus`: which one it is when there are more
/// (by its ids for Mesa, whose `DRI_PRIME=1` is any card but the default one: the processor's graphics on a desktop
/// PC), and NVIDIA's own shader cache. A variable the player has `chosen`, in the environment or in the advanced options,
/// is left out: theirs stays.
fn card_variables(gpus: &[LinuxGpu], chosen: impl Fn(&str) -> bool) -> Vec<(&'static str, String)> {
    let mut variables = Vec::new();
    let Some(card) = gpus.first() else { return variables };
    match card.vendor {
        0x10de => {
            if gpus.len() >= 2 {
                variables.extend([
                    ("__NV_PRIME_RENDER_OFFLOAD", "1".to_owned()),
                    ("__GLX_VENDOR_LIBRARY_NAME", "nvidia".to_owned()),
                    ("__VK_LAYER_NV_optimus", "NVIDIA_only".to_owned()),
                ]);
            }
            variables.extend([
                ("VKD3D_DISABLE_EXTENSIONS", NVIDIA_VKD3D_DISABLE_EXTENSIONS.to_owned()),
                ("__GL_SHADER_DISK_CACHE", "1".to_owned()),
                ("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "1".to_owned()),
            ]);
        }
        0x1002 | 0x8086 if gpus.len() >= 2 && card.device != 0 => {
            variables.push(("DRI_PRIME", format!("{:04x}:{:04x}", card.vendor, card.device)));
        }
        _ => {}
    }
    variables.retain(|(name, _)| !chosen(name));
    variables
}

/// Mesa's option that lists sent to an AMD card wait until the memory they use is mapped. The native engine lays the game's own memory before the card
/// portion by portion there, and a list may read one before it is mapped otherwise; the engine does so only where it finds this set. Mesa reads it as
/// the driver is loaded, and takes no other word for yes than `true`.
pub const MESA_WAITS: (&str, &str) = ("radv_wait_for_vm_map_updates", "true");

/// [`MESA_WAITS`] for the native engine on `card`, unless the player has `chosen` a value themself.
fn mesa_waits(card: Option<&LinuxGpu>, native: bool, chosen: impl Fn(&str) -> bool) -> Option<(&'static str, &'static str)> {
    (native && card.is_some_and(|card| card.vendor == 0x1002) && !chosen(MESA_WAITS.0)).then_some(MESA_WAITS)
}

/// Whether a card is the processor's graphics, for a PC without `vulkaninfo`: Intel's are always at this PCI place, and
/// amdgpu's `gpu_metrics` starts with its size (two bytes) and its layout, 1 for a card of its own and 2 or 3 for a
/// processor (the kernel's `kgd_pp_interface.h`: they hold the temperatures of its cores).
fn processor_graphics(vendor: u32, slot: &str, gpu_metrics: &[u8]) -> bool {
    match vendor {
        0x8086 => slot.ends_with(":00:02.0"),
        0x1002 => matches!(gpu_metrics.get(2), Some(2 | 3)),
        _ => false,
    }
}

/// The card the game runs on first: one of its own before the processor's graphics, then the one with the most memory,
/// then NVIDIA's.
fn best_card_first(gpus: &mut [LinuxGpu]) {
    gpus.sort_by_key(|gpu| (gpu.integrated, std::cmp::Reverse(gpu.vram_bytes.unwrap_or(0)), gpu.vendor != 0x10de));
}

/// The folders to share with the Steam runtime's container, which sees the home folder but not other drives: those of
/// `dirs` that exist outside `home`, after what the player already shares.
fn container_shares(existing: Option<&str>, home: Option<&Path>, dirs: &[&Path]) -> Option<String> {
    let outside: Vec<String> = dirs
        .iter()
        .filter(|dir| dir.is_absolute() && dir.is_dir() && !home.is_some_and(|home| dir.starts_with(home)))
        .map(|dir| dir.to_string_lossy().into_owned())
        // The list is split at colons: such a path cannot be named in it.
        .filter(|dir| !dir.contains(':'))
        .collect();
    let outside: Vec<&str> = outside.iter().map(String::as_str).collect();
    let mut shares: Vec<&str> = existing.unwrap_or("").split(':').filter(|s| !s.is_empty()).collect();
    for dir in outside {
        if !shares.contains(&dir) {
            shares.push(dir);
        }
    }
    (!shares.is_empty()).then(|| shares.join(":"))
}

/// Wraps a Windows executable (`exe`, e.g. `leonida.exe`) into a Linux `Command` using `umu-run`, `proton`, or `wine`,
/// optionally chained under `gamemoderun`. Translates path arguments and `LEONIDA_*` path environment variables to `Z:\...`.
pub fn wrap_windows_command(
    config: &Config,
    base: &Path,
    exe: &Path,
    root: &Path,
    args: &[OsString],
    envs: &[(String, OsString)],
    diagnostic: bool,
) -> Result<Command> {
    let runner = detect_runner(config).context(
        "No Linux compatibility runner found (install umu-launcher, Steam Proton, or Wine).",
    )?;
    let prefix = effective_wine_prefix(config, base);
    // Made by `proton_setup::ensure_ready` before PLAY and the shader preparation. The questions the launcher asks
    // leonida.exe in between come here too, and must not start a download or a set-up of their own.
    // umu-run without a Proton would fetch one of its own choice.
    ensure!(
        prefix_is_ready(&runner, &prefix) && (runner.kind != RunnerKind::Umu || runner.proton_dir.is_some()),
        "Proton is not set up yet: PLAY or Prepare Shaders does it."
    );

    let use_gamemode = config
        .launch
        .use_gamemode
        .then(|| which("gamemoderun"))
        .flatten();
    let mut cmd = if let Some(gamemode) = use_gamemode {
        let mut c = Command::new(gamemode);
        c.arg(&runner.binary);
        c
    } else {
        Command::new(&runner.binary)
    };

    match runner.kind {
        RunnerKind::Umu => {
            cmd.env("WINEPREFIX", &prefix);
            cmd.env("GAMEID", "0");
            // `runinprefix` skips the `umu.exe` middleman so stdout/stderr pipes reach the launcher directly.
            cmd.env("PROTON_VERB", "runinprefix");
            if let Some(dir) = &runner.proton_dir {
                cmd.env("PROTONPATH", dir);
            }
            cmd.arg(exe);
        }
        RunnerKind::Proton => {
            cmd.env("STEAM_COMPAT_DATA_PATH", &prefix);
            cmd.env(
                "STEAM_COMPAT_CLIENT_INSTALL_PATH",
                steam_client_install_path(),
            );
            cmd.arg("runinprefix").arg(exe);
        }
        RunnerKind::Wine => {
            cmd.env("WINEPREFIX", &prefix);
            cmd.arg(exe);
        }
    }

    for arg in args {
        let text = arg.to_string_lossy();
        if text.starts_with('/') {
            cmd.arg(to_wine_path(Path::new(text.as_ref())));
        } else {
            cmd.arg(arg);
        }
    }

    cmd.current_dir(root);

    // Clear inherited LEONIDA_* variables before applying the clean set from `envs`.
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("LEONIDA_")
        {
            cmd.env_remove(key);
        }
    }

    let mut has_agility = false;
    let mut vkd3d_override: Option<String> = None;
    let mut wine_dll_override: Option<String> = None;

    for (key, val) in envs {
        if key == "LEONIDA_AGILITY" {
            has_agility = true;
        }
        let val_str = val.to_string_lossy();
        if key == "VKD3D_CONFIG" {
            vkd3d_override = Some(val_str.into_owned());
            continue;
        }
        if key == "WINEDLLOVERRIDES" {
            wine_dll_override = Some(val_str.into_owned());
            continue;
        }
        if should_translate_env_value(key, &val_str) && val_str.starts_with('/') {
            cmd.env(key, to_wine_path(Path::new(val_str.as_ref())));
        } else {
            cmd.env(key, val);
        }
    }

    // Under Wine/Proton, vkd3d-proton handles Direct3D 12; avoid loading Windows' D3D12Core.dll unless explicitly overridden.
    if !has_agility {
        cmd.env("LEONIDA_AGILITY", "0");
    }

    // Ensure native d3dcompiler_47 is used instead of Wine's stub (black world / RT shader compile issues).
    // Under `runinprefix`, Proton skips `setup_session` overrides, so we also force DXVK (`dxgi=n`) and vkd3d-proton (`d3d12=n;d3d12core=n`).
    // (DXVK's whole: a mod that draws with Direct3D 11 got Wine's `d3d11` on DXVK's `dxgi`, which has nothing for it, and the game ended.)
    let base_overrides = wine_dll_override.or_else(|| std::env::var("WINEDLLOVERRIDES").ok());
    let dll_tokens: &[&str] = match runner.kind {
        RunnerKind::Umu | RunnerKind::Proton => {
            &["dxgi=n", "d3d11=n,b", "d3d10core=n,b", "d3d12=n", "d3d12core=n", "d3dcompiler_47=n,b"]
        }
        RunnerKind::Wine => &["d3dcompiler_47=n,b"],
    };
    let mut merged_overrides = merge_env_tokens(base_overrides.as_deref(), dll_tokens, ';');
    if runner.kind != RunnerKind::Wine && starts_the_unlocker(envs) {
        merged_overrides = merge_env_tokens(Some(&merged_overrides), &[CUDA_OVERRIDE], ';');
    }
    cmd.env("WINEDLLOVERRIDES", merged_overrides);

    if diagnostic {
        cmd.env("VKD3D_DEBUG", "err");
    }

    if runner.kind == RunnerKind::Umu {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let paths = &config.paths;
        // (There on a BC-250 alone, and outside the home folder only when XDG_DATA_HOME is.)
        let driver = crate::bc250::folder().unwrap_or_default();
        let shares = container_shares(
            std::env::var("PRESSURE_VESSEL_FILESYSTEMS_RW").ok().as_deref(),
            home.as_deref(),
            &[&paths.game_dir, root, &paths.data_dir, &paths.cache_dir, &paths.shader_replace, &prefix, &driver],
        );
        if let Some(shares) = shares {
            cmd.env("PRESSURE_VESSEL_FILESYSTEMS_RW", shares);
        }
    }

    let gpus = detect_gpus();
    let vkd3d_chosen = vkd3d_override.or_else(|| std::env::var("VKD3D_CONFIG").ok());
    let one_queue = gpus.first().is_some_and(wants_one_queue);
    if let Some(options) = vkd3d_config(vkd3d_chosen.as_deref(), one_queue, crate::native_engine::chosen(config), diagnostic) {
        cmd.env("VKD3D_CONFIG", options);
    }
    let chosen = |name: &str| std::env::var_os(name).is_some() || envs.iter().any(|(key, _)| key == name);
    cmd.envs(card_variables(&gpus, chosen));
    cmd.envs(mesa_waits(gpus.first(), crate::native_engine::chosen(config), chosen));
    if let Some(driver) = gpus.first().and_then(|card| crate::bc250::driver(card, chosen)) {
        cmd.envs(crate::bc250::variables(driver, chosen));
    }

    // Put child in its own process group so stopping the launcher/run terminates Wine/wineserver children cleanly.
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setpgid(0, 0)` is async-signal-safe and called in the forked child before exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }
    }

    Ok(cmd)
}

/// Terminates `child` and its entire process group (`SIGTERM` followed by `SIGKILL` fallback).
pub fn kill_process_group(child: &mut Child) {
    let pid = child.id() as libc::pid_t;
    if pid > 0 {
        // SAFETY: sends SIGTERM to the child's process group `-pid`.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        // Up to two seconds, as `umu-run` must live to pass the signal on, on a PC that may be busy.
        for _ in 0..40 {
            // Proton's or Wine's own process may end before what it started: the group is gone when nobody is left in it.
            let ended = !matches!(child.try_wait(), Ok(None));
            // SAFETY: signal 0 only asks whether the group still has a process.
            if ended && unsafe { libc::kill(-pid, 0) } != 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // SAFETY: escalates to SIGKILL for the process group if still alive.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// Lets the next `set_focus` bring the window to the front on Wayland, with the `token` the desktop gave for a click
/// elsewhere (Mandy's icon, while it runs): without one, a compositor may only say that the window is ready. To be
/// called on the window's thread.
pub fn use_activation_token(token: &str) {
    use gtk::{gdk, glib::translate::ToGlibPtr, prelude::*};
    let Some(display) = gdk::Display::default() else { return };
    let (true, false, Ok(token)) = (display.backend().is_wayland(), token.is_empty(), std::ffi::CString::new(token)) else {
        return;
    };
    let display: *mut gdk::ffi::GdkDisplay = display.to_glib_none().0;
    // SAFETY: the display is a Wayland one, and GDK copies the text.
    unsafe { gdk_wayland_sys::gdk_wayland_display_set_startup_notification_id(display.cast(), token.as_ptr()) };
}

// ---------------------------------------------------------------------------
// Hardware, OS, GPU, Driver & Ray Tracing detection
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinuxGpu {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub vram_bytes: Option<usize>,
    pub driver: Option<String>,
    pub driver_id: u64,
    pub has_rt: Option<bool>,
    /// Whether its driver has `VK_EXT_mesh_shader`; none when nobody said.
    pub has_mesh: Option<bool>,
    /// Part of the processor: never picked before a card of its own.
    pub integrated: bool,
}

/// Parses `PRETTY_NAME` from `/etc/os-release` content.
pub fn parse_os_release_pretty(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
            let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
            if !unquoted.is_empty() {
                return Some(unquoted.to_owned());
            }
        }
    }
    None
}

/// Human-readable Linux distribution and kernel release (e.g. `"Fedora Linux 45 (Forty Five) · 6.18.0"`).
pub fn detect_os() -> String {
    let distro = fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| parse_os_release_pretty(&s))
        .unwrap_or_else(|| "Linux".to_owned());
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().split('-').next().unwrap_or(s.trim()).to_owned())
        .filter(|s| !s.is_empty());
    match kernel {
        Some(k) => format!("{distro} · {k}"),
        None => distro,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct VulkanDevice {
    vendor: u32,
    device: u32,
    name: String,
    driver_version: String,
    driver_info: String,
    is_cpu: bool,
    is_discrete: bool,
    /// Whether it has `VK_KHR_ray_tracing_pipeline` and `VK_KHR_ray_query`; none when the extensions were not listed.
    has_rt: Option<bool>,
    /// Whether it has `VK_EXT_mesh_shader`; none likewise.
    has_mesh: Option<bool>,
    /// Its largest memory of its own, in bytes; 0 when it was not said.
    local_memory: usize,
}

/// The cards in what `vulkaninfo` prints (the `GPU0:` blocks under "Device Properties and Extensions:"), or in its
/// `--summary` (those under "Devices:"), without the ones the processor stands in for.
fn parse_vulkaninfo(text: &str) -> Vec<VulkanDevice> {
    let mut found: Vec<VulkanDevice> = Vec::new();
    let mut in_devices = false;
    let (mut pipeline, mut query, mut heap) = (false, false, None::<usize>);
    for line in text.lines().map(str::trim) {
        if matches!(line, "Devices:" | "Device Properties and Extensions:") {
            in_devices = true;
            continue;
        }
        if !in_devices {
            continue;
        }
        if line.strip_prefix("GPU").and_then(|rest| rest.strip_suffix(':')).is_some_and(|n| n.parse::<u32>().is_ok()) {
            found.push(VulkanDevice::default());
            (pipeline, query, heap) = (false, false, None);
            continue;
        }
        let Some(dev) = found.last_mut() else { continue };
        if line.starts_with("Device Extensions:") {
            (dev.has_rt, dev.has_mesh) = (Some(false), Some(false));
        } else if line.starts_with("VK_EXT_mesh_shader ") {
            dev.has_mesh = Some(true);
        } else if line.starts_with("VK_KHR_ray_tracing_pipeline ") || line.starts_with("VK_KHR_ray_query ") {
            pipeline |= line.starts_with("VK_KHR_ray_tracing_pipeline ");
            query |= line.starts_with("VK_KHR_ray_query ");
            dev.has_rt = Some(pipeline && query);
        } else if line.starts_with("memoryHeaps[") {
            heap = Some(0);
        } else if line.starts_with("memoryTypes") {
            heap = None;
        } else if line == "MEMORY_HEAP_DEVICE_LOCAL_BIT" {
            dev.local_memory = dev.local_memory.max(heap.unwrap_or(0));
        }
        let Some((key, val)) = line.split_once('=') else { continue };
        let val = val.trim();
        // The full text gives a number again in brackets: `26.3.1 (109064193)`.
        let first = val.split_whitespace().next().unwrap_or_default();
        match key.trim() {
            "vendorID" => dev.vendor = parse_hex_u32(first).unwrap_or(0),
            "deviceID" => dev.device = parse_hex_u32(first).unwrap_or(0),
            "deviceName" => dev.name = val.to_owned(),
            "driverVersion" => dev.driver_version = first.to_owned(),
            "driverInfo" => dev.driver_info = val.to_owned(),
            "deviceType" => {
                dev.is_cpu = val.contains("CPU");
                dev.is_discrete = val.contains("DISCRETE");
            }
            "size" if heap.is_some() => heap = Some(first.parse().unwrap_or(0)),
            _ => {}
        }
    }
    found.retain(|dev| !dev.is_cpu && dev.vendor != 0);
    found
}

/// How long vulkaninfo and nvidia-smi are waited for, together: about two seconds on a PC whose driver works.
const CARD_ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// What `program` prints, when it is there and ends well before `deadline`.
fn ask_card(program: &str, args: &[&str], deadline: Instant) -> Option<String> {
    use std::os::unix::process::CommandExt;
    let left = deadline.checked_duration_since(Instant::now())?;
    let out = crate::process::output_within(Command::new(program).args(args).process_group(0), left).ok()??;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn parse_hex_u32(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
}

fn encode_driver_id(vendor: u32, driver_str: &str) -> u64 {
    let parts: Vec<u64> = driver_str
        .split('.')
        .filter_map(|p| p.trim().parse::<u64>().ok())
        .collect();
    if vendor == 0x10de && parts.len() >= 2 {
        // Synthetic monotonic driver integer for blob cache folder naming when needed.
        return (parts[0] << 16) | (parts[1] & 0xffff);
    }
    if parts.len() >= 3 {
        return (parts[0] << 32) | (parts[1] << 16) | (parts[2] & 0xffff);
    }
    parts.first().copied().unwrap_or(1)
}

fn read_nvidia_smi(deadline: Instant) -> Option<(String, String, usize)> {
    let text = ask_card("nvidia-smi", &["--query-gpu=name,driver_version,memory.total", "--format=csv,noheader,nounits"], deadline)?;
    let first = text.lines().next()?.trim();
    let mut cols = first.split(',').map(str::trim);
    let name = cols.next()?.to_owned();
    let driver = cols.next()?.to_owned();
    let mib: usize = cols.next()?.parse().ok()?;
    Some((name, driver, mib * 1024 * 1024))
}

/// This PC's cards, the one to play on first. Asking takes a second or two, and every page, check and start wants to
/// know: the answer is kept while the launcher runs, or for [`CARDS_AGAIN_AFTER`] when vulkaninfo said nothing (it may
/// have been installed meanwhile).
pub fn detect_gpus() -> Vec<LinuxGpu> {
    static KNOWN: Mutex<Option<(Instant, bool, Vec<LinuxGpu>)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((asked, complete, gpus)) = &*known
        && (*complete || asked.elapsed() < CARDS_AGAIN_AFTER)
    {
        return gpus.clone();
    }
    let (complete, gpus) = ask_gpus();
    *known = Some((Instant::now(), complete, gpus.clone()));
    gpus
}

const CARDS_AGAIN_AFTER: Duration = Duration::from_secs(30);

/// Detects real PCI GPUs on Linux (`/sys/class/drm`, enriched via `vulkaninfo` / `nvidia-smi`), and says whether
/// vulkaninfo answered.
fn ask_gpus() -> (bool, Vec<LinuxGpu>) {
    let mut sysfs_cards: Vec<(u32, u32, Option<usize>, bool)> = Vec::new();
    let mut seen_slots = HashSet::new();
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for card in paths {
            let Some(fname) = card.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !fname.starts_with("card") || fname.contains('-') {
                continue;
            }
            let dev_dir = card.join("device");
            let Some(vendor) = fs::read_to_string(dev_dir.join("vendor"))
                .ok()
                .and_then(|s| parse_hex_u32(&s))
            else {
                continue;
            };
            if !matches!(vendor, 0x10de | 0x1002 | 0x8086) {
                continue;
            }
            let device = fs::read_to_string(dev_dir.join("device"))
                .ok()
                .and_then(|s| parse_hex_u32(&s))
                .unwrap_or(0);
            let slot = fs::read_to_string(dev_dir.join("uevent"))
                .ok()
                .and_then(|u| {
                    u.lines()
                        .find_map(|l| l.strip_prefix("PCI_SLOT_NAME=").map(str::to_owned))
                })
                .unwrap_or_else(|| fname.to_owned());
            if !seen_slots.insert(slot.clone()) {
                continue;
            }
            let vram = fs::read_to_string(dev_dir.join("mem_info_vram_total"))
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok());
            let metrics = fs::read(dev_dir.join("gpu_metrics")).unwrap_or_default();
            sysfs_cards.push((vendor, device, vram, processor_graphics(vendor, &slot, &metrics)));
        }
    }

    let deadline = Instant::now() + CARD_ANSWER_LIMIT;
    // Once, for everything; its short form when the long one fails (it also asks the screen).
    let vk_devices = [&[][..], &["--summary"]]
        .into_iter()
        .filter_map(|args| ask_card("vulkaninfo", args, deadline))
        .map(|text| parse_vulkaninfo(&text))
        .find(|devices| !devices.is_empty())
        .unwrap_or_default();

    let nvidia_info = if sysfs_cards.iter().any(|(v, _, _, _)| *v == 0x10de) {
        read_nvidia_smi(deadline)
    } else {
        None
    };

    let nvidia_mod_ver = fs::read_to_string("/sys/module/nvidia/version")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let mut gpus: Vec<LinuxGpu> = Vec::new();
    for (vendor, device, mut vram_bytes, in_processor) in sysfs_cards {
        let vk = vk_devices
            .iter()
            .find(|v| v.vendor == vendor && (v.device == device || device == 0))
            .or_else(|| vk_devices.iter().find(|v| v.vendor == vendor));

        let mut name = vk.map(|v| v.name.clone()).unwrap_or_default();
        let mut driver = vk.map(|v| {
            if !v.driver_info.is_empty() {
                v.driver_info.clone()
            } else {
                v.driver_version.clone()
            }
        });
        let driver_ver_raw = vk.map(|v| v.driver_version.clone()).unwrap_or_default();

        if vendor == 0x10de {
            if let Some((nv_name, nv_drv, nv_vram)) = &nvidia_info {
                if name.is_empty() {
                    name = nv_name.clone();
                }
                driver = Some(nv_drv.clone());
                if vram_bytes.is_none() {
                    vram_bytes = Some(*nv_vram);
                }
            } else if driver.as_deref().is_none_or(str::is_empty) {
                driver = nvidia_mod_ver.clone();
            }
        }

        if name.is_empty() {
            name = match vendor {
                0x10de => format!("NVIDIA GPU ({device:#06x})"),
                0x1002 => format!("AMD Radeon GPU ({device:#06x})"),
                0x8086 => format!("Intel GPU ({device:#06x})"),
                _ => format!("GPU ({vendor:#06x}:{device:#06x})"),
            };
        }

        let itself = vk_devices.iter().find(|v| v.vendor == vendor && v.device == device);
        let integrated = itself.map_or(in_processor, |vk| !vk.is_discrete);
        // Only AMD's driver writes it in /sys: an Intel Arc's memory is known through Vulkan. A processor's graphics
        // have none of their own.
        let vram_bytes =
            vram_bytes.or_else(|| itself.filter(|vk| vk.is_discrete && vk.local_memory > 0).map(|vk| vk.local_memory));

        let driver_id = encode_driver_id(vendor, driver.as_deref().unwrap_or(&driver_ver_raw));
        gpus.push(LinuxGpu {
            name,
            vendor,
            device,
            vram_bytes,
            driver: driver.filter(|s| !s.is_empty()),
            driver_id,
            has_rt: vk.and_then(|vk| vk.has_rt),
            has_mesh: vk.and_then(|vk| vk.has_mesh),
            integrated,
        });
    }

    let complete = !vk_devices.is_empty();
    if gpus.is_empty() {
        for vk in vk_devices {
            let drv = if !vk.driver_info.is_empty() {
                vk.driver_info
            } else {
                vk.driver_version.clone()
            };
            gpus.push(LinuxGpu {
                name: vk.name,
                vendor: vk.vendor,
                device: vk.device,
                vram_bytes: (vk.is_discrete && vk.local_memory > 0).then_some(vk.local_memory),
                driver_id: encode_driver_id(vk.vendor, &vk.driver_version),
                driver: (!drv.is_empty()).then_some(drv),
                has_rt: vk.has_rt,
                has_mesh: vk.has_mesh,
                integrated: !vk.is_discrete,
            });
        }
    }

    best_card_first(&mut gpus);
    (complete, gpus)
}

/// Parses an NVIDIA Linux driver string like `"575.51.02"` or `"572.16"` into `(major, minor)`.
pub fn parse_nvidia_driver_tuple(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.trim().split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor_raw = parts.next()?;
    let minor: u32 = minor_raw.get(..2).unwrap_or(minor_raw).parse().ok()?;
    Some((major, minor))
}

// ---------------------------------------------------------------------------
// Linux Swap / zram / Memory / vm.max_map_count
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwapInfo {
    pub ram_bytes: u64,
    pub swap_total_bytes: u64,
    pub zram_bytes: u64,
    pub disk_swap_bytes: u64,
    pub overcommit_memory: Option<u32>,
}

/// Parses `MemTotal` and `SwapTotal` from `/proc/meminfo`. Returns `(ram_bytes, swap_total_bytes)`.
pub fn parse_meminfo(text: &str) -> (u64, u64) {
    let mut mem_kb = 0u64;
    let mut swap_kb = 0u64;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        match key {
            "MemTotal:" => mem_kb = val,
            "SwapTotal:" => swap_kb = val,
            _ => {}
        }
    }
    (mem_kb * 1024, swap_kb * 1024)
}

/// Parses `/proc/swaps` into `(zram_bytes, disk_swap_bytes)`.
pub fn parse_swaps(text: &str) -> (u64, u64) {
    let mut zram = 0u64;
    let mut disk = 0u64;
    for (i, line) in text.lines().enumerate() {
        if i == 0 && line.trim_start().starts_with("Filename") {
            continue;
        }
        let mut cols = line.split_whitespace();
        let Some(filename) = cols.next() else {
            continue;
        };
        let _kind = cols.next();
        let Some(size_kb) = cols.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        let bytes = size_kb * 1024;
        if filename.contains("zram") {
            zram += bytes;
        } else {
            disk += bytes;
        }
    }
    (zram, disk)
}

pub fn read_swap_info() -> SwapInfo {
    let (ram_bytes, swap_total_bytes) = fs::read_to_string("/proc/meminfo")
        .map(|s| parse_meminfo(&s))
        .unwrap_or((0, 0));
    let (zram_bytes, disk_swap_bytes) = fs::read_to_string("/proc/swaps")
        .map(|s| parse_swaps(&s))
        .unwrap_or((0, 0));
    let overcommit_memory = fs::read_to_string("/proc/sys/vm/overcommit_memory")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());
    SwapInfo {
        ram_bytes,
        swap_total_bytes,
        zram_bytes,
        disk_swap_bytes,
        overcommit_memory,
    }
}

pub fn read_max_map_count() -> Option<u64> {
    fs::read_to_string("/proc/sys/vm/max_map_count")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
}

pub fn read_running_comms() -> Vec<String> {
    let mut procs = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return procs;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str() else {
            continue;
        };
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
            let comm = comm.trim().to_ascii_lowercase();
            if !comm.is_empty() {
                procs.push(comm);
            }
        }
    }
    procs
}

fn run_pkexec(script: &str, action: &str) -> Result<()> {
    let pkexec = which("pkexec").context("pkexec (PolicyKit) is not installed on this system")?;
    // By its whole path: pkexec looks a bare name up in the player's own PATH, and would run what it finds there as root.
    let output = Command::new(pkexec)
        .args(["/bin/sh", "-c", script])
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("Running pkexec for {action}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        if msg.is_empty() {
            bail!("Administrator authorization was canceled or failed ({action}).");
        }
        bail!("{action} failed: {msg}");
    }
    Ok(())
}

const SWAP_DIR: &str = "/var/swap";
/// What a swapfile must leave free on its disk: a full system disk stops more than the game.
const SWAP_LEAVES_GB: u64 = 5;

/// Refuses a swapfile of `size_gb` GiB that its disk has no room for: `free` bytes, and the `old` file's, which the new
/// one replaces.
fn ensure_room_for_swap(free: u64, old: u64, size_gb: u64) -> Result<()> {
    let gb = |bytes: u64| bytes >> 30;
    ensure!(
        gb(free.saturating_add(old)) >= size_gb + SWAP_LEAVES_GB,
        "Not enough room for a {size_gb} GB swapfile: {} GB are free where /var is, and {} GB are needed. Nothing was changed.",
        gb(free.saturating_add(old)),
        size_gb + SWAP_LEAVES_GB
    );
    Ok(())
}

/// The script that makes the swapfile in `dir` and lists it in `fstab`. A file it could not finish is removed.
///
/// On Btrfs no snapshot can be taken of a subvolume that holds a swapfile in use, and `/var` is often in the system's:
/// `dir` is made a subvolume of its own (its number is always 256). With SELinux the start of the system may only use a
/// swapfile labelled as one: a rule keeps the label when the disk is relabelled.
fn swap_script(dir: &str, fstab: &str, size_gb: u64) -> String {
    format!(
        r#"set -e
DIR={dir}
SWAPFILE=$DIR/mandy.swap
if swapon --show=NAME --noheadings | grep -Fxq "$SWAPFILE"; then
  swapoff "$SWAPFILE"
fi
rm -f "$SWAPFILE"
trap 'rm -f "$SWAPFILE"; rmdir "$DIR" 2>/dev/null || true' EXIT
if [ "$(stat -f -c %T "${{DIR%/*}}")" = "btrfs" ] && [ "$(stat -c %i "$DIR" 2>/dev/null)" != 256 ]; then
  # A folder that holds something else stays as it is.
  if [ ! -e "$DIR" ] || rmdir "$DIR" 2>/dev/null; then
    btrfs subvolume create "$DIR"
  fi
fi
mkdir -p "$DIR"
FS_TYPE=$(stat -f -c %T "$DIR")
if [ "$FS_TYPE" = "btrfs" ]; then
  btrfs filesystem mkswapfile --size {size_gb}g "$SWAPFILE"
else
  fallocate -l {size_gb}G "$SWAPFILE" || dd if=/dev/zero of="$SWAPFILE" bs=1M count=$(({size_gb} * 1024))
  chmod 0600 "$SWAPFILE"
  mkswap "$SWAPFILE"
fi
if command -v selinuxenabled >/dev/null 2>&1 && selinuxenabled; then
  RULE=$(printf '%s' "$SWAPFILE" | sed 's/\./\\./g')
  semanage fcontext -a -t swapfile_t "$RULE" 2>/dev/null || semanage fcontext -m -t swapfile_t "$RULE" 2>/dev/null || true
  chcon -t swapfile_t "$SWAPFILE"
fi
swapon "$SWAPFILE"
trap - EXIT
if ! awk -v file="$SWAPFILE" '$1 == file {{ found = 1 }} END {{ exit !found }}' {fstab}; then
  printf '\n%s none swap defaults,nofail 0 0\n' "$SWAPFILE" >> {fstab}
fi"#
    )
}

/// Creates and enables a persistent `/var/swap/mandy.swap` file of `size_gb` GiB via `pkexec`.
/// Detects Btrfs and uses `btrfs filesystem mkswapfile` so Fedora Btrfs roots work without NOCOW errors.
pub fn apply_swap_fix(size_gb: u64) -> Result<String> {
    let size_gb = size_gb.clamp(4, 64);
    let dir = Path::new(SWAP_DIR);
    let (free, _) = statvfs_space(if dir.is_dir() { dir } else { Path::new("/var") })
        .context("The free space where /var is could not be read. Nothing was changed.")?;
    let old = fs::metadata(dir.join("mandy.swap")).map_or(0, |file| file.len());
    ensure_room_for_swap(free, old, size_gb)?;
    run_pkexec(&swap_script(SWAP_DIR, "/etc/fstab", size_gb), "Linux swapfile creation")?;
    Ok(format!(
        "Created and activated a {size_gb} GB swapfile at /var/swap/mandy.swap."
    ))
}

/// Sets `vm.max_map_count = 1048576` immediately and persists it in `/etc/sysctl.d/99-mandy-max-map-count.conf`.
pub fn apply_max_map_count_fix() -> Result<String> {
    let script = concat!(
        "set -e\n",
        "printf 'vm.max_map_count = 1048576\\n' > /etc/sysctl.d/99-mandy-max-map-count.conf\n",
        "sysctl -w vm.max_map_count=1048576\n",
    );
    run_pkexec(script, "vm.max_map_count configuration")?;
    Ok(
        "vm.max_map_count set to 1048576 and saved to /etc/sysctl.d/99-mandy-max-map-count.conf."
            .to_owned(),
    )
}

// ---------------------------------------------------------------------------
// Native d3dcompiler_47.dll check
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum D3dCompilerState {
    Native,
    StubOrMissing,
    NoPrefix,
}

/// Microsoft's real 64-bit `d3dcompiler_47.dll` is ~4.3 MiB; Wine/Proton's builtin vkd3d-shader stub is much smaller (~200–700 KiB).
const NATIVE_D3DCOMPILER_MIN_BYTES: u64 = 2 * 1024 * 1024;

pub fn check_d3dcompiler_47(prefix: &Path) -> D3dCompilerState {
    let candidates = [
        prefix.join("drive_c/windows/system32/d3dcompiler_47.dll"),
        prefix.join("pfx/drive_c/windows/system32/d3dcompiler_47.dll"),
    ];
    let has_drive_c = prefix.join("drive_c").is_dir() || prefix.join("pfx/drive_c").is_dir();
    if !has_drive_c {
        return D3dCompilerState::NoPrefix;
    }
    for path in candidates {
        if let Ok(meta) = fs::metadata(&path)
            && meta.is_file()
            && meta.len() >= NATIVE_D3DCOMPILER_MIN_BYTES
        {
            return D3dCompilerState::Native;
        }
    }
    D3dCompilerState::StubOrMissing
}

// ---------------------------------------------------------------------------
// Desktop, Filesystem & Drive helpers
// ---------------------------------------------------------------------------

pub fn open_url(url: &str) -> Result<()> {
    Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Opening link with xdg-open")?;
    Ok(())
}

pub fn open_dir(path: &Path) -> Result<()> {
    Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Opening {}", path.display()))?;
    Ok(())
}

/// The `file://` address of `path`. Every byte that means something in one is written in hexadecimal, and so is the
/// comma, where `dbus-send` would split it.
fn file_uri(path: &Path) -> String {
    path.as_os_str().as_bytes().iter().fold("file://".to_owned(), |mut uri, byte| {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(char::from(*byte)),
            _ if byte.is_ascii_alphanumeric() => uri.push(char::from(*byte)),
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
        uri
    })
}

pub fn reveal_path(path: &Path) -> Result<()> {
    if path.is_file() {
        if let Some(dbus) = which("dbus-send") {
            let uri = file_uri(path);
            let ok = Command::new(dbus)
                .args([
                    "--session",
                    "--dest=org.freedesktop.FileManager1",
                    "--type=method_call",
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1.ShowItems",
                    &format!("array:string:{uri}"),
                    "string:",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                return Ok(());
            }
        }
        if let Some(parent) = path.parent() {
            return open_dir(parent);
        }
    }
    open_dir(path)
}

/// Returns `(free_bytes_for_user, total_bytes)` on the filesystem containing `path` via `libc::statvfs`.
pub fn statvfs_space(path: &Path) -> Option<(u64, u64)> {
    use std::ffi::CString;
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `stat` is zeroed and filled by `libc::statvfs` for a valid NUL-terminated path.
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut stat) != 0 {
            return None;
        }
        let bsize = if stat.f_frsize > 0 {
            stat.f_frsize
        } else {
            stat.f_bsize
        } as u64;
        Some((stat.f_bavail * bsize, stat.f_blocks * bsize))
    }
}

fn is_dir_writable(path: &Path) -> bool {
    use std::ffi::CString;
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is NUL-terminated; `libc::access` inspects directory permissions without mutating state.
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 }
}

/// Whether `path` is on a share of another PC, by the mounts alone (`mounts` is `/proc/self/mounts`): asking the disk about
/// a share that is gone would wait for it.
pub fn on_network(mounts: &str, path: &Path) -> bool {
    const SHARES: &[&str] = &["nfs", "nfs4", "cifs", "smb3", "smbfs", "9p", "afs", "ceph", "davfs", "fuse.sshfs", "fuse.rclone", "fuse.davfs2"];
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ').skip(1);
            Some((PathBuf::from(fields.next()?.replace("\\040", " ")), fields.next()?))
        })
        .filter(|(mount, _)| path.starts_with(mount))
        // Of two mounts on one folder, the later one is seen.
        .max_by_key(|(mount, _)| mount.components().count())
        .is_some_and(|(_, kind)| SHARES.contains(&kind))
}

/// Whether a mounted filesystem is a place to install in: not the system's own, and not a folder the system empties by
/// itself (systemd: `/tmp` after 10 days, `/var/tmp` after 30), which CachyOS, among others, mounts as a volume of its own.
fn is_install_target(mount: &Path) -> bool {
    const SYSTEM: &[&str] = &["/", "/home", "/var", "/usr"];
    const SYSTEM_AND_BELOW: &[&str] = &["/boot", "/sys", "/proc", "/tmp", "/var/tmp"];
    !SYSTEM.iter().any(|dir| mount == Path::new(dir)) && !SYSTEM_AND_BELOW.iter().any(|dir| mount.starts_with(dir))
}

/// Where the player's other local drives are mounted, without the home folder: places to look for a game or for saves in.
pub fn other_drives() -> Vec<PathBuf> {
    fs::read_to_string("/proc/mounts").map(|mounts| drives_in(&mounts)).unwrap_or_default()
}

/// The mounts of `/proc/mounts` that are drives of this PC, each once: neither the system's own nor a share.
fn drives_in(mounts: &str) -> Vec<PathBuf> {
    let mut drives: Vec<PathBuf> = Vec::new();
    for line in mounts.lines() {
        let mut fields = line.split_whitespace().skip(1);
        let (Some(mount), Some(kind)) = (fields.next(), fields.next()) else { continue };
        let mount = PathBuf::from(mount.replace("\\040", " "));
        // (Some distributions mount folders of the system as volumes of their own: `/var/log`, `/srv`.)
        const SYSTEMS: &[&str] = &["/etc", "/gnu", "/nix", "/opt", "/root", "/snap", "/srv", "/usr", "/var"];
        let system = SYSTEMS.iter().any(|dir| mount.starts_with(dir)) || (mount.starts_with("/run") && !mount.starts_with("/run/media"));
        if LOCAL_FS.contains(&kind) && is_install_target(&mount) && !system && !drives.contains(&mount) {
            drives.push(mount);
        }
    }
    drives
}

/// The file systems of a PC's own drives.
const LOCAL_FS: &[&str] = &["ext4", "btrfs", "xfs", "ntfs", "ntfs3", "fuseblk", "exfat", "vfat", "zfs", "f2fs"];

/// Lists writable install targets: `$HOME` first, followed by writable mounted local filesystems from `/proc/mounts`.
pub fn mounted_drives() -> Vec<Drive> {
    let mut seen = BTreeSet::new();
    let mut drives = Vec::new();
    if let Some(home) = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        && let Some((free_bytes, total_bytes)) = statvfs_space(&home)
    {
        seen.insert(home.to_string_lossy().into_owned());
        drives.push(Drive {
            root: home,
            free_bytes,
            total_bytes,
        });
    }
    let Ok(text) = fs::read_to_string("/proc/mounts") else {
        return drives;
    };
    for line in text.lines() {
        let mut cols = line.split_whitespace();
        let (Some(_dev), Some(mount), Some(fstype)) = (cols.next(), cols.next(), cols.next())
        else {
            continue;
        };
        if !LOCAL_FS.contains(&fstype) {
            continue;
        }
        let decoded = mount.replace("\\040", " ");
        let root = PathBuf::from(&decoded);
        if !is_install_target(&root) || !is_dir_writable(&root) {
            continue;
        }
        if !seen.insert(decoded) {
            continue;
        }
        if let Some((free_bytes, total_bytes)) = statvfs_space(&root) {
            drives.push(Drive {
                root,
                free_bytes,
                total_bytes,
            });
        }
    }
    drives
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Whether process `pid` is gone within five seconds, or dead and not collected yet.
#[cfg(test)]
pub(crate) fn ended_soon(pid: &str) -> bool {
    let running = || {
        fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|stat| !stat.rsplit(')').next().unwrap_or("").trim_start().starts_with('Z'))
    };
    (0..250).any(|_| {
        let ended = !running();
        if !ended {
            std::thread::sleep(Duration::from_millis(20));
        }
        ended
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drives_beside_the_systems_are_looked_through() {
        let mounts = "/dev/nvme0n1p2 / btrfs rw 0 0\n\
                      /dev/nvme0n1p2 /home btrfs rw 0 0\n\
                      /dev/nvme0n1p2 /root btrfs rw 0 0\n\
                      /dev/nvme0n1p2 /srv btrfs rw 0 0\n\
                      /dev/nvme0n1p2 /var/log btrfs rw 0 0\n\
                      /dev/nvme0n1p2 /run/timeshift/1/backup btrfs rw 0 0\n\
                      /dev/nvme0n1p1 /boot/efi vfat rw 0 0\n\
                      tmpfs /tmp tmpfs rw 0 0\n\
                      /dev/sda1 /mnt/Games ext4 rw 0 0\n\
                      /dev/sda1 /mnt/Games ext4 rw 0 0\n\
                      /dev/sdb1 /run/media/ann/Old\\040disk ntfs ro 0 0\n\
                      /dev/sdc1 /data xfs rw 0 0\n\
                      nas:/films /mnt/films nfs4 rw 0 0\n";
        let drives = ["/mnt/Games", "/run/media/ann/Old disk", "/data"].map(PathBuf::from);
        assert_eq!(drives_in(mounts), drives);
    }

    #[test]
    fn wine_path_round_trips_linux_and_keeps_windows_drives() {
        assert_eq!(
            to_wine_path(Path::new("/home/player/Games/Title")),
            r"Z:\home\player\Games\Title"
        );
        assert_eq!(to_wine_path(Path::new("/")), r"Z:\");
        assert_eq!(
            to_wine_path(Path::new(r"C:\Mandy\leonida.exe")),
            r"C:\Mandy\leonida.exe"
        );
        let no_prefix = Path::new("/nonexistent");
        for (wine, linux) in [(r"Z:\home\player\logs\out.zip", "/home/player/logs/out.zip"), ("z:/tmp/a", "/tmp/a"), (r"Z:\", "/")] {
            assert_eq!(from_wine_path_in_prefix(no_prefix, wine), PathBuf::from(linux));
        }
    }

    /// The command lines of a real run under umu-run and GE-Proton11, and of what stands around it.
    #[test]
    fn a_game_is_told_from_its_wrappers_and_the_launchers_questions() {
        let told = |words: &[&str]| leonida_started_as(words.iter().flat_map(|w| [w.as_bytes(), b"\0"].concat()).collect::<Vec<_>>().as_slice());
        let exe = r"X:\Games\Mandy\leonida.exe";
        let xex = r"X:\Games\TheGame\default.exe";
        assert_eq!(told(&[exe, "run", xex, "--execute", "--console", "x", "--", "config", "", ""]).as_deref(), Some(exe));
        assert_eq!(told(&[exe, "first-start", xex]).as_deref(), Some(exe));
        assert_eq!(told(&[exe, "warm", "--part", "3"]).as_deref(), Some(exe));
        assert_eq!(told(&["/opt/Mandy/LEONIDA.EXE"]).as_deref(), Some("/opt/Mandy/LEONIDA.EXE"));
        assert_eq!(told(&["leonida.exe", "run"]).as_deref(), Some("leonida.exe"));
        for question in [&["fg-tools", "--json"][..], &["recommend", xex], &["config"], &["displays"], &["--lang", "en", "zip-logs"]] {
            assert_eq!(told(&[&[exe], question].concat()), None, "{question:?}");
        }
        for other in [
            &["python3", "/usr/bin/umu-run", "/home/player/Mandy/leonida.exe", "run"][..],
            &[r"C:\windows\system32\start.exe", "/exec", "/home/player/Mandy/leonida.exe", "run"],
            &["/home/player/Mandy/mandy-launcher"],
            &[r"X:\Games\Mandy\not-leonida.exe"],
            &[],
        ] {
            assert_eq!(told(other), None, "{other:?}");
        }
    }

    /// The same with Wine itself: its `cmd.exe` under the name of leonida.exe, in a prefix of its own.
    #[test]
    #[ignore = "makes a Wine prefix; set MANDY_TEST_WINE to a wine program"]
    fn a_game_under_a_real_wine_is_found() {
        let wine = PathBuf::from(std::env::var_os("MANDY_TEST_WINE").expect("MANDY_TEST_WINE"));
        let temp = tempfile::tempdir().unwrap();
        let (prefix, games) = (temp.path().join("prefix"), temp.path().join("My Games"));
        fs::create_dir_all(&games).unwrap();
        let command = |program: &Path| {
            let mut command = Command::new(program);
            command.env("WINEPREFIX", &prefix).env("WINEDEBUG", "-all").env("WINEDLLOVERRIDES", "mscoree,mshtml=");
            command.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            command
        };
        assert!(command(&wine).args(["wineboot", "-i"]).status().unwrap().success());
        let exe = games.join("leonida.exe");
        fs::copy(prefix.join("drive_c/windows/system32/cmd.exe"), &exe).unwrap();
        let found = || running_games().into_iter().flatten().any(|dir| crate::selfinstall::same_dir(&dir, &games));
        let soon = |running: bool| {
            (0..150).any(|_| {
                std::thread::sleep(Duration::from_millis(100));
                found() == running
            })
        };
        let before = found();
        // Started from another folder: its path says where it is.
        let mut game = command(&wine).arg(&exe).args(["/c", "pause"]).current_dir(temp.path()).stdin(Stdio::piped()).spawn().unwrap();
        let seen = soon(true);
        drop(game.stdin.take());
        let _ = command(&wine.with_file_name("wineserver")).arg("-k").status();
        let _ = game.wait();
        assert!(!before && seen, "found before: {before}, while it ran: {seen}");
        assert!(soon(false), "it is still found after its end");
    }

    /// The folder comes from the drives of the game's own prefix, or from where it runs.
    #[test]
    fn a_running_games_folder_is_found_through_its_prefix() {
        let temp = tempfile::tempdir().unwrap();
        let at = |rel: &str| temp.path().join(rel);
        for dir in ["proc", "home/Games/Mandy", "elsewhere", "compat/pfx/dosdevices"] {
            fs::create_dir_all(at(dir)).unwrap();
        }
        std::os::unix::fs::symlink(at("home"), at("compat/pfx/dosdevices/x:")).unwrap();
        std::os::unix::fs::symlink(at("elsewhere"), at("proc/cwd")).unwrap();
        let folder = |path: &str| game_folder(&at("proc"), path);
        let exe = r"X:\Games\Mandy\leonida.exe";
        for variable in ["WINEPREFIX", "STEAM_COMPAT_DATA_PATH"] {
            fs::write(at("proc/environ"), format!("LANG=C\0{variable}={}\0", at("compat").display())).unwrap();
            assert_eq!(folder(exe), Some(at("home/Games/Mandy")), "{variable}");
        }
        // A drive that is not in the prefix, a name alone, and a prefix that is not said.
        assert_eq!(folder(r"Q:\Mandy\leonida.exe"), Some(at("elsewhere")));
        assert_eq!(folder("leonida.exe"), Some(at("elsewhere")));
        fs::remove_file(at("proc/environ")).unwrap();
        assert_eq!(folder(exe), Some(at("elsewhere")));
        fs::remove_file(at("proc/cwd")).unwrap();
        assert_eq!(folder(exe), None);
    }

    #[test]
    fn a_folder_the_system_empties_is_no_place_to_install_in() {
        for mount in ["/tmp", "/var/tmp", "/var/tmp/portage", "/", "/home", "/var", "/usr", "/boot", "/boot/efi"] {
            assert!(!is_install_target(Path::new(mount)), "{mount}");
        }
        // A disk of the player's, wherever the system mounts it: by hand, by the desktop, on Bazzite.
        for mount in ["/mnt/Games", "/run/media/player/Games", "/var/mnt/games", "/games", "/tmpgames"] {
            assert!(is_install_target(Path::new(mount)), "{mount}");
        }
    }

    #[test]
    fn folders_outside_home_are_shared_with_the_container_once() {
        let home = tempfile::tempdir().unwrap();
        let drive = tempfile::tempdir().unwrap();
        let game = drive.path().join("Game");
        fs::create_dir(&game).unwrap();
        let text = game.to_string_lossy().into_owned();
        let missing = drive.path().join("missing");
        assert_eq!(
            container_shares(None, Some(home.path()), &[&game, home.path(), &missing, Path::new(""), &game]),
            Some(text.clone())
        );
        assert_eq!(
            container_shares(Some("/data"), Some(home.path()), &[&game]),
            Some(format!("/data:{text}"))
        );
        assert_eq!(container_shares(None, Some(home.path()), &[home.path()]), None);
    }

    #[test]
    fn mfg_unlocker_gets_protons_cuda_library() {
        let of = |value: &str| starts_the_unlocker(&[("LEONIDA_MFG_UNLOCKER".to_owned(), OsString::from(value))]);
        assert!(of("/opt/mandy/mfg/MFGUnlocker.dll") && of("1"));
        assert!(!of("0") && !of("") && !starts_the_unlocker(&[]));
        let asked = |kind| {
            let runner = DetectedRunner { kind, binary: PathBuf::from("runner"), proton_dir: None, label: String::new() };
            let command = prefix_command(&runner, Path::new("/prefix"));
            command.get_envs().any(|(key, value)| key == PROTON_CUDA.0 && value == Some(PROTON_CUDA.1.as_ref()))
        };
        assert!(asked(RunnerKind::Umu) && asked(RunnerKind::Proton) && !asked(RunnerKind::Wine));
        // A prefix from before Proton was asked for it is set up once more.
        let prefix = tempfile::tempdir().unwrap();
        fs::create_dir_all(prefix.path().join("drive_c/windows/system32")).unwrap();
        fs::write(prefix.path().join("drive_c/windows/system32/d3d12core.dll"), b"dll").unwrap();
        let runner = DetectedRunner { kind: RunnerKind::Umu, binary: PathBuf::from("umu-run"), proton_dir: None, label: String::new() };
        fs::write(prefix.path().join(SETUP_MARK), "\n\n").unwrap();
        assert!(prefix_needs_sync(&runner, prefix.path()));
        mark_prefix(&runner, prefix.path()).unwrap();
        assert!(!prefix_needs_sync(&runner, prefix.path()));
    }

    #[test]
    fn a_proton_prefix_is_ready_only_with_vkd3d_proton_in_it() {
        let prefix = tempfile::tempdir().unwrap();
        let mut runner = DetectedRunner {
            kind: RunnerKind::Umu,
            binary: PathBuf::from("umu-run"),
            proton_dir: None,
            label: String::new(),
        };
        assert!(!prefix_is_ready(&runner, prefix.path()));
        let system32 = prefix.path().join("drive_c/windows/system32");
        fs::create_dir_all(&system32).unwrap();
        assert!(!prefix_is_ready(&runner, prefix.path()));
        assert!(prefix_needs_sync(&runner, prefix.path()));
        fs::write(system32.join("d3d12core.dll"), b"dll").unwrap();
        assert!(prefix_is_ready(&runner, prefix.path()));
        assert!(prefix_needs_sync(&runner, prefix.path()), "nothing says which build made it");
        mark_prefix(&runner, prefix.path()).unwrap();
        assert!(!prefix_needs_sync(&runner, prefix.path()));
        // The same folder, updated in place.
        let build = tempfile::tempdir().unwrap();
        fs::write(build.path().join("version"), "1 GE-Proton11-16").unwrap();
        runner.proton_dir = Some(build.path().to_owned());
        mark_prefix(&runner, prefix.path()).unwrap();
        assert!(!prefix_needs_sync(&runner, prefix.path()));
        fs::write(build.path().join("version"), "2 GE-Proton11-19").unwrap();
        assert!(prefix_needs_sync(&runner, prefix.path()));
        fs::remove_file(system32.join("d3d12core.dll")).unwrap();
        runner.kind = RunnerKind::Wine;
        assert!(prefix_is_ready(&runner, prefix.path()));
    }

    #[test]
    fn os_release_pretty_name_is_parsed() {
        let sample = "NAME=\"Fedora Linux\"\nVERSION=\"45 (Forty Five)\"\nPRETTY_NAME=\"Fedora Linux 45 (Forty Five)\"\n";
        assert_eq!(
            parse_os_release_pretty(sample).as_deref(),
            Some("Fedora Linux 45 (Forty Five)")
        );
        assert_eq!(parse_os_release_pretty("NAME=Arch"), None);
    }

    #[test]
    fn meminfo_and_swaps_are_parsed_correctly() {
        let meminfo = "\
MemTotal:       32631196 kB
MemFree:         2800000 kB
SwapTotal:      60000000 kB
";
        assert_eq!(parse_meminfo(meminfo), (32631196 * 1024, 60000000 * 1024));

        let swaps = "\
Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority
/swap/swapfile                          file\t\t18874364\t0\t\t-1
/dev/zram0                              partition\t32767996\t500000\t\t100
";
        let (zram, disk) = parse_swaps(swaps);
        assert_eq!(zram, 32767996 * 1024);
        assert_eq!(disk, 18874364 * 1024);
    }

    #[test]
    fn vulkaninfo_tells_the_cards_from_the_processor() {
        let summary = "\
Devices:
========
GPU0:
\tapiVersion         = 1.4.363
\tdriverVersion      = 26.3.2
\tvendorID           = 0x1002
\tdeviceID           = 0x7550
\tdeviceType         = PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
\tdeviceName         = AMD Radeon RX 9070 XT (RADV GFX1201)
\tdriverName         = radv
\tdriverInfo         = Mesa 26.3.2
GPU1:
\tvendorID           = 0x10005
\tdeviceID           = 0x0000
\tdeviceType         = PHYSICAL_DEVICE_TYPE_CPU
\tdeviceName         = llvmpipe (LLVM 23.1.6, 256 bits)
";
        let radeon = VulkanDevice {
            vendor: 0x1002,
            device: 0x7550,
            name: "AMD Radeon RX 9070 XT (RADV GFX1201)".to_owned(),
            driver_version: "26.3.2".to_owned(),
            driver_info: "Mesa 26.3.2".to_owned(),
            is_discrete: true,
            ..VulkanDevice::default()
        };
        assert_eq!(parse_vulkaninfo(summary), [radeon]);
        assert_eq!(parse_vulkaninfo("ERROR: [Loader Message] no driver"), []);
    }

    /// The full text, cut to the lines around those that are read: an Arc says its memory nowhere else, and the
    /// part of it the processor sees comes after.
    #[test]
    fn the_full_vulkaninfo_gives_ray_tracing_and_the_memory_of_a_card() {
        let full = "\
Device Groups:
==============
Group 0:
\t\tphysicalDevices: count = 1
\t\t\tIntel(R) Arc(tm) B580 Graphics (BMG G21) (ID: 0)
Device Properties and Extensions:
=================================
GPU0:
VkPhysicalDeviceProperties:
---------------------------
\tdriverVersion     = 26.3.1 (109064193)
\tvendorID          = 0x8086
\tdeviceID          = 0xe20b
\tdeviceType        = PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
\tdeviceName        = Intel(R) Arc(tm) B580 Graphics (BMG G21)
VkPhysicalDeviceVulkan12Properties:
\tdriverInfo                                           = Mesa 26.3.1-arch3.5
Device Extensions: count = 4
\tVK_EXT_mesh_shader                            : extension revision 1
\tVK_KHR_ray_query                              : extension revision 1
\tVK_KHR_ray_tracing_pipeline                   : extension revision 1
\tVK_KHR_ray_tracing_position_fetch             : extension revision 1
VkPhysicalDeviceMemoryProperties:
memoryHeaps: count = 3
\tmemoryHeaps[0]:
\t\tsize   = 12733906944 (0x2f7000000) (11.86 GiB)
\t\tbudget = 11460516249 (0x2ab199999) (10.67 GiB)
\t\tflags: count = 1
\t\t\tMEMORY_HEAP_DEVICE_LOCAL_BIT
\tmemoryHeaps[1]:
\t\tsize   = 50477672448 (0xbc0b42800) (47.01 GiB)
\t\tflags:
\t\t\tNone
\tmemoryHeaps[2]:
\t\tsize   = 268435456 (0x10000000) (256.00 MiB)
\t\tflags: count = 1
\t\t\tMEMORY_HEAP_DEVICE_LOCAL_BIT
memoryTypes: count = 1
\tmemoryTypes[0]:
\t\theapIndex     = 0
GPU1:
VkPhysicalDeviceProperties:
\tvendorID          = 0x8086
\tdeviceID          = 0x4680
\tdeviceType        = PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU
\tdeviceName        = Intel(R) UHD Graphics 770 (ADL-S GT1)
Device Extensions: count = 1
\tVK_KHR_ray_query                              : extension revision 1
";
        let devices = parse_vulkaninfo(full);
        let facts: Vec<_> =
            devices.iter().map(|d| (d.device, d.driver_version.as_str(), d.is_discrete, d.has_rt, d.local_memory)).collect();
        assert_eq!(facts, [(0xe20b, "26.3.1", true, Some(true), 12_733_906_944), (0x4680, "", false, Some(false), 0)]);
        assert_eq!(devices[0].driver_info, "Mesa 26.3.1-arch3.5");
        assert_eq!([devices[0].has_mesh, devices[1].has_mesh], [Some(true), Some(false)]);
    }

    /// The real one of this PC: the card is not asked again, and what is told of it did not change.
    #[test]
    #[ignore = "reads this PC's card"]
    fn the_cards_of_this_pc() {
        let asked = Instant::now();
        let gpus = detect_gpus();
        let first = asked.elapsed();
        eprintln!("{gpus:#?}\nin {first:?}");
        let asked = Instant::now();
        assert_eq!(detect_gpus().len(), gpus.len());
        assert!(asked.elapsed() < Duration::from_millis(5));
    }

    #[test]
    fn a_card_that_does_not_answer_is_not_waited_for() {
        let started = Instant::now();
        assert_eq!(ask_card("sleep", &["30"], started + Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(ask_card("echo", &["late"], started), None, "no time is left");
        assert_eq!(ask_card("echo", &["in time"], Instant::now() + Duration::from_secs(5)).as_deref(), Some("in time\n"));
        assert_eq!(ask_card("mandy-no-such-program", &[], Instant::now() + Duration::from_secs(5)), None);
    }

    #[test]
    fn a_file_uri_escapes_what_means_something_in_it() {
        assert_eq!(file_uri(Path::new("/home/player/logs/a-1_2.zip")), "file:///home/player/logs/a-1_2.zip");
        assert_eq!(
            file_uri(Path::new("/home/player/Game, 100% & more #1?/é.zip")),
            "file:///home/player/Game%2C%20100%25%20%26%20more%20%231%3F/%C3%A9.zip"
        );
    }

    #[test]
    fn proton_dir_validation_rejects_bare_binaries_like_triton_proton() {
        let temp = tempfile::tempdir().unwrap();
        let fake_bin = temp.path().join("proton");
        fs::write(&fake_bin, "#!/usr/bin/env python3\n").unwrap();
        fs::set_permissions(&fake_bin, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!is_valid_proton_dir(temp.path()), "missing files/ or dist/");

        fs::create_dir(temp.path().join("files")).unwrap();
        assert!(is_valid_proton_dir(temp.path()));
    }

    #[test]
    fn d3dcompiler_47_distinguishes_missing_stub_and_native() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(
            check_d3dcompiler_47(temp.path()),
            D3dCompilerState::NoPrefix
        );

        let sys32 = temp.path().join("drive_c/windows/system32");
        fs::create_dir_all(&sys32).unwrap();
        assert_eq!(
            check_d3dcompiler_47(temp.path()),
            D3dCompilerState::StubOrMissing
        );

        let dll = sys32.join("d3dcompiler_47.dll");
        fs::write(&dll, vec![0u8; 512 * 1024]).unwrap();
        assert_eq!(
            check_d3dcompiler_47(temp.path()),
            D3dCompilerState::StubOrMissing
        );

        fs::write(&dll, vec![0u8; 4 * 1024 * 1024]).unwrap();
        assert_eq!(check_d3dcompiler_47(temp.path()), D3dCompilerState::Native);
    }

    #[test]
    fn merge_env_tokens_deduplicates_case_insensitively() {
        assert_eq!(
            merge_env_tokens(
                Some("xaudio2_7=n,b;d3dcompiler_47=n,b"),
                &["d3dcompiler_47=n,b"],
                ';'
            ),
            "xaudio2_7=n,b;d3dcompiler_47=n,b"
        );
        assert_eq!(
            merge_env_tokens(Some("breadcrumbs"), &["fault"], ','),
            "breadcrumbs,fault"
        );
        assert_eq!(merge_env_tokens(None, &["fault"], ','), "fault");
    }

    #[test]
    fn nvidia_cards_keep_vkd3d_protons_descriptor_heap() {
        for diagnostic in [false, true] {
            let config = vkd3d_config(None, true, false, diagnostic).unwrap();
            let options: Vec<&str> = config.split(',').collect();
            assert!(!options.contains(&"no_descriptor_heap"), "{config}");
            assert!(options.contains(&"single_queue"), "{config}");
            assert_eq!(options.contains(&"fault"), diagnostic, "{config}");
        }
    }

    #[test]
    fn the_native_engine_keeps_what_the_cards_compiler_made() {
        let config = |chosen, nvidia, native, diagnostic| vkd3d_config(chosen, nvidia, native, diagnostic).unwrap_or_default();
        assert_eq!(config(None, true, true, false), "single_queue,pipeline_library_app_cache");
        assert_eq!(config(None, false, true, false), "pipeline_library_app_cache");
        // The player's own replace ours, but not what this engine cannot do without.
        assert_eq!(config(Some("dxr"), true, true, true), "dxr,pipeline_library_app_cache,fault");
        assert_eq!(config(Some("dxr"), true, false, false), "dxr");
        assert_eq!(vkd3d_config(None, false, false, false), None);
    }

    fn card(vendor: u32, device: u32, vram_gb: Option<usize>, integrated: bool) -> LinuxGpu {
        LinuxGpu { vendor, device, vram_bytes: vram_gb.map(|gb| gb << 30), integrated, ..LinuxGpu::default() }
    }

    #[test]
    fn one_queue_is_for_nvidias_cards_and_a_bc_250() {
        for (vendor, device) in [(0x10de, 0x2504), (0x1002, 0x13fe), (0x1002, 0x143f)] {
            assert!(wants_one_queue(&card(vendor, device, None, false)), "{vendor:#06x}:{device:#06x}");
        }
        for (vendor, device) in [(0x1002, 0x731f), (0x1002, 0x73bf), (0x1002, 0x7550), (0x1002, 0x163f), (0x1002, 0), (0x8086, 0x13fe)] {
            assert!(!wants_one_queue(&card(vendor, device, None, false)), "{vendor:#06x}:{device:#06x}");
        }
        // Mesa is told nothing else for it, and the player's own word stays.
        assert!(card_variables(&[card(0x1002, 0x13fe, None, true)], |_| false).is_empty());
        assert_eq!(vkd3d_config(Some("dxr"), true, false, false).as_deref(), Some("dxr"));
    }

    /// The engine looks for this very name and word (`system/pieces.rs`).
    #[test]
    fn mesa_waits_for_its_mappings_with_the_native_engine_on_an_amd_card() {
        let of = |vendor, native, set: &[&str]| mesa_waits(Some(&card(vendor, 0x7550, Some(16), false)), native, |name| set.contains(&name));
        assert_eq!(of(0x1002, true, &[]), Some(("radv_wait_for_vm_map_updates", "true")));
        // The player's own word stays, whatever it is.
        assert_eq!(of(0x1002, true, &["radv_wait_for_vm_map_updates"]), None);
        assert_eq!([of(0x1002, false, &[]), of(0x10de, true, &[]), of(0x8086, true, &[]), mesa_waits(None, true, |_| false)], [None; 4]);
    }

    /// A Ryzen desktop: the screen hangs off the Radeon, so `DRI_PRIME=1` ("not the default one") would be the
    /// processor's graphics. And a card without a known size (Intel's, on Linux) still goes before the processor's.
    #[test]
    fn mesa_is_told_the_card_itself_and_not_the_other_one() {
        let of = |mut gpus: Vec<LinuxGpu>| {
            best_card_first(&mut gpus);
            card_variables(&gpus, |_| false).into_iter().find(|(name, _)| *name == "DRI_PRIME").map(|(_, value)| value)
        };
        let radeon = || card(0x1002, 0x73bf, Some(16), false);
        assert_eq!(of(vec![card(0x1002, 0x164e, Some(2), true), radeon()]).as_deref(), Some("1002:73bf"));
        assert_eq!(of(vec![card(0x1002, 0x150e, Some(16), true), card(0x8086, 0x56a0, None, false)]).as_deref(), Some("8086:56a0"));
        assert_eq!(of(vec![card(0x8086, 0xa780, None, true), card(0x8086, 0x56a0, None, false)]).as_deref(), Some("8086:56a0"));
        assert_eq!(of(vec![radeon()]), None, "one card: nothing to choose");
        assert_eq!(of(vec![radeon(), card(0x10de, 0x2504, Some(24), false)]), None, "NVIDIA's has variables of its own");
    }

    #[test]
    fn nvidia_offload_is_asked_for_only_beside_another_card() {
        let nvidia = || card(0x10de, 0x2504, Some(12), false);
        let names = |gpus: &[LinuxGpu]| card_variables(gpus, |_| false).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert!(!names(&[nvidia()]).contains(&"__NV_PRIME_RENDER_OFFLOAD"));
        assert!(names(&[nvidia()]).contains(&"VKD3D_DISABLE_EXTENSIONS"));
        assert!(names(&[nvidia(), card(0x8086, 0xa780, None, true)]).contains(&"__NV_PRIME_RENDER_OFFLOAD"));
        assert!(names(&[]).is_empty());
        let kept = card_variables(&[nvidia()], |name| name == "VKD3D_DISABLE_EXTENSIONS");
        assert!(!kept.is_empty() && kept.iter().all(|(name, _)| *name != "VKD3D_DISABLE_EXTENSIONS"), "the player's stays");
    }

    #[test]
    fn the_processors_graphics_are_known_without_vulkaninfo() {
        assert!(processor_graphics(0x8086, "0000:00:02.0", &[]));
        assert!(!processor_graphics(0x8086, "0000:03:00.0", &[]));
        for (layout, in_processor) in [(1, false), (2, true), (3, true)] {
            assert_eq!(processor_graphics(0x1002, "0000:0c:00.0", &[0x80, 0, layout, 1]), in_processor, "layout {layout}");
        }
        assert!(!processor_graphics(0x1002, "0000:0c:00.0", &[]), "a card that is asleep gives nothing");
        assert!(!processor_graphics(0x10de, "0000:01:00.0", &[]));
    }

    #[test]
    fn a_swapfile_is_refused_when_it_would_fill_the_disk() {
        let gb = |n: u64| n << 30;
        assert!(ensure_room_for_swap(gb(21), 0, 16).is_ok());
        assert!(ensure_room_for_swap(gb(20), 0, 16).is_err());
        assert!(ensure_room_for_swap(gb(6), gb(16), 16).is_ok(), "the file it replaces makes room");
        let said = ensure_room_for_swap(gb(3), 0, 16).unwrap_err().to_string();
        assert!(said.contains("3 GB are free") && said.contains("21 GB are needed"), "{said}");
    }

    /// The script run in a folder of the test's own, with stand-ins for the commands that need an administrator: a disk
    /// that fills up leaves no partial file and no line in fstab, a good run leaves both.
    #[test]
    fn a_swapfile_that_could_not_be_finished_is_removed() {
        for (full, left) in [(true, false), (false, true)] {
            let temp = tempfile::tempdir().unwrap();
            let at = |name: &str| temp.path().join(name);
            let end = if full { "return 1" } else { "return 0" };
            let stand_ins = format!(
                "swapon() {{ :; }}\nswapoff() {{ :; }}\nmkswap() {{ :; }}\nstat() {{ echo ext4; }}\nselinuxenabled() {{ return 1; }}\n\
                 fallocate() {{ echo part > \"$3\"; {end}; }}\ndd() {{ echo part > \"${{2#of=}}\"; {end}; }}\n"
            );
            fs::write(at("fstab"), "# none\n").unwrap();
            fs::create_dir(at("swap")).unwrap();
            let script = swap_script(&at("swap").to_string_lossy(), &at("fstab").to_string_lossy(), 16);
            let out = Command::new("sh").args(["-c", &(stand_ins + &script)]).output().unwrap();
            assert_eq!(out.status.success(), left, "{}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(at("swap/mandy.swap").exists(), left);
            assert_eq!(fs::read_to_string(at("fstab")).unwrap().contains("mandy.swap none swap"), left);
        }
    }

    /// On Btrfs the folder is made a subvolume, unless it is one or holds something; with SELinux the file gets its label.
    #[test]
    fn a_swapfile_on_btrfs_gets_a_subvolume_and_its_selinux_label() {
        for (before, subvolume) in [("nothing", true), ("an empty folder", true), ("a full folder", false), ("a subvolume", false)] {
            let temp = tempfile::tempdir().unwrap();
            let at = |name: &str| temp.path().join(name);
            let number = if before == "a subvolume" { 256 } else { 1234 };
            let stand_ins = format!(
                "swapon() {{ :; }}\nstat() {{ if [ \"$2\" = %i ]; then echo {number}; else echo btrfs; fi; }}\nselinuxenabled() {{ :; }}\n\
                 btrfs() {{ echo \"btrfs $1 $2\" >> did; for last; do :; done; if [ $2 = create ]; then mkdir \"$last\"; else : > \"$last\"; fi; }}\n\
                 semanage() {{ echo \"semanage $2 $5\" >> did; [ $2 = -m ]; }}\nchcon() {{ echo \"chcon $2\" >> did; }}\n"
            );
            if before != "nothing" {
                fs::create_dir(at("swap")).unwrap();
            }
            if before == "a full folder" {
                fs::write(at("swap/other"), "").unwrap();
            }
            fs::write(at("fstab"), "").unwrap();
            let script = swap_script(&at("swap").to_string_lossy(), &at("fstab").to_string_lossy(), 16);
            let out = Command::new("sh").args(["-c", &(stand_ins + &script)]).current_dir(temp.path()).output().unwrap();
            assert!(out.status.success(), "{before}: {}", String::from_utf8_lossy(&out.stderr));
            let did = fs::read_to_string(at("did")).unwrap();
            let rule = format!("{}/mandy\\.swap", at("swap").to_string_lossy().replace('.', "\\."));
            let label = format!("btrfs filesystem mkswapfile\nsemanage -a {rule}\nsemanage -m {rule}\nchcon swapfile_t\n");
            let made = if subvolume { "btrfs subvolume create\n" } else { "" };
            assert_eq!(did, format!("{made}{label}"), "{before}");
            assert!(at("swap/mandy.swap").exists());
            assert_eq!(at("swap/other").exists(), before == "a full folder");
        }
    }

    /// The wrapper ends at once and leaves a process of its group that ignores the polite signal.
    #[test]
    fn stopping_a_wrapper_stops_what_it_started() {
        use std::os::unix::process::CommandExt;
        let temp = tempfile::tempdir().unwrap();
        let pid_file = temp.path().join("pid");
        let mut child = Command::new("sh")
            .args(["-c", "sh -c 'trap \"\" TERM; echo $$ > \"$0.new\"; mv \"$0.new\" \"$0\"; exec sleep 60' \"$0\" & wait"])
            .arg(&pid_file)
            .process_group(0)
            .spawn()
            .unwrap();
        let started = std::time::Instant::now();
        while !pid_file.exists() && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let pid = fs::read_to_string(&pid_file).unwrap().trim().to_owned();
        kill_process_group(&mut child);
        let _ = child.wait();
        assert!(ended_soon(&pid), "process {pid} is still there");
    }

    #[test]
    fn the_newest_proton_goes_before_an_old_ge_build() {
        let temp = tempfile::tempdir().unwrap();
        let made = |name: &str, version: &str| {
            let dir = temp.path().join(name);
            fs::create_dir(&dir).unwrap();
            if !version.is_empty() {
                fs::write(dir.join("version"), version).unwrap();
            }
            dir
        };
        let mut found = vec![
            made("GE-Proton8-25", "1700000000 GE-Proton8-25\n"),
            made("Proton 9.0 (Beta)", ""),
            made("Proton-CachyOS Latest", "1792530497 cachyos-11.0-20261015-slr\n"),
            made("GE-Proton11-9", "1790000000 GE-Proton11-9\n"),
            made("Proton - Experimental", "1791000000 experimental-11.0-20261001\n"),
            made("GE-Proton11-16-x86_64", "1796087067 GE-Proton11-16\n"),
        ];
        newest_proton_first(&mut found);
        let names: Vec<_> = found.iter().map(|dir| dir.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(
            names,
            ["GE-Proton11-16-x86_64", "GE-Proton11-9", "Proton - Experimental", "Proton-CachyOS Latest", "Proton 9.0 (Beta)", "GE-Proton8-25"]
        );
    }

    /// Steam keeps an old Proton for as long as a game asks for it: it is not taken, not even when it is the only one.
    #[test]
    fn an_old_proton_is_not_taken_by_itself() {
        let temp = tempfile::tempdir().unwrap();
        let made = |name: &str, version: &str| {
            let dir = temp.path().join(name);
            fs::create_dir_all(dir.join("files")).unwrap();
            fs::write(dir.join("version"), version).unwrap();
            fs::write(dir.join("proton"), "").unwrap();
            fs::set_permissions(dir.join("proton"), fs::Permissions::from_mode(0o755)).unwrap();
            dir
        };
        made("GE-Proton8-25", "1700000000 GE-Proton8-25\n");
        let old = made("Proton 10.0", "1785139158 proton-10.0-4b\n");
        made("Proton Hotfix", "1797844437 hotfix-20261201\n");
        let roots = [temp.path().join("nothing here"), temp.path().to_owned()];
        assert_eq!(protons_in(&roots), [] as [PathBuf; 0]);
        let new = made("Proton - Experimental", "1797844437 experimental-11.0-20261221-x86_64\n");
        let ge = made("GE-Proton11-16-x86_64", "1796087067 GE-Proton11-16\n");
        assert_eq!(protons_in(&roots), [ge, new]);
        // The player's own choice stands.
        let mut config = Config::default();
        config.paths.proton_path = old.clone();
        config.launch.linux_runner = "proton".to_owned();
        let runner = detect_runner(&config).unwrap();
        assert_eq!(runner.proton_dir, Some(old));
        assert!(has_proton(&config) && is_too_old(&runner));
    }

    #[test]
    fn a_protons_version_is_read_from_its_files() {
        let temp = tempfile::tempdir().unwrap();
        for (name, version, major) in [
            ("GE-Proton11-16-x86_64", "1796087067 GE-Proton11-16\n", Some(11)),
            ("Proton 10.0", "1785139158 proton-10.0-4b\n", Some(10)),
            ("Proton - Experimental", "1797844437 experimental-11.0-20261221-x86_64\n", Some(11)),
            ("Proton 9.0 (Beta)", "", Some(9)),
            ("Proton Hotfix", "1797844437 hotfix-20261201\n", None),
        ] {
            let dir = temp.path().join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("version"), version).unwrap();
            assert_eq!(proton_major(&dir), major, "{name}");
            let runner =
                DetectedRunner { kind: RunnerKind::Umu, binary: PathBuf::new(), proton_dir: Some(dir), label: String::new() };
            assert_eq!(is_too_old(&runner), major.is_some_and(|major| major < 11), "{name}");
        }
    }

    #[test]
    fn nvidia_linux_driver_tuple_parses_two_and_three_part_versions() {
        assert_eq!(parse_nvidia_driver_tuple("575.51.02"), Some((575, 51)));
        assert_eq!(parse_nvidia_driver_tuple("572.16"), Some((572, 16)));
        assert_eq!(parse_nvidia_driver_tuple("Mesa 26.3.2"), None);
    }

    #[test]
    fn proton_natural_version_order_prefers_11_19_over_11_9() {
        assert_eq!(
            natural_cmp("GE-Proton11-19-x86_64", "GE-Proton11-9-x86_64"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            natural_cmp("Proton 10.0", "Proton 9.0"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            natural_cmp("GE-Proton11-14-x86_64", "GE-Proton11-14"),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn wine_path_in_prefix_resolves_mapped_drives_and_z_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let prefix = temp.path().join("prefix");
        let dos = prefix.join("dosdevices");
        let drive_c = prefix.join("drive_c");
        let home_dir = temp.path().join("home");
        fs::create_dir_all(&dos).unwrap();
        fs::create_dir_all(&drive_c).unwrap();
        fs::create_dir_all(&home_dir).unwrap();

        std::os::unix::fs::symlink(&home_dir, dos.join("x:")).unwrap();
        std::os::unix::fs::symlink("../drive_c", dos.join("c:")).unwrap();

        assert_eq!(
            from_wine_path_in_prefix(&prefix, r"X:\leonida-logs-123.zip"),
            fs::canonicalize(&home_dir)
                .unwrap()
                .join("leonida-logs-123.zip")
        );
        assert_eq!(
            from_wine_path_in_prefix(&prefix, r"C:\users\steamuser\out.zip"),
            fs::canonicalize(&drive_c)
                .unwrap()
                .join("users/steamuser/out.zip")
        );
        assert_eq!(
            from_wine_path_in_prefix(&prefix, r"Z:\tmp\foo.zip"),
            PathBuf::from("/tmp/foo.zip")
        );
    }

    #[test]
    fn a_share_is_told_from_a_disk_by_its_mount() {
        let mounts = "/dev/a / btrfs rw 0 0\nnas:/x /mnt/nas nfs4 rw 0 0\n/dev/b /mnt/nas/usb\\040disk ext4 rw 0 0\n";
        for (path, share) in [("/home/a/data", false), ("/mnt/nas/data", true), ("/mnt/nas2/data", false), ("/mnt/nas/usb disk/data", false)] {
            assert_eq!(on_network(mounts, Path::new(path)), share, "{path}");
        }
        assert!(!on_network("", Path::new("/home/a")));
    }
}
