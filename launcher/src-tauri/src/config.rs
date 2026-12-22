use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::settings::{self, DEFAULT, SETTINGS};

pub const GAME_EXE: &str = "game_scarlett_master.exe";
pub const THEME_TOKENS: &[&str] = &[
    "bg",
    "bg-elevated",
    "surface",
    "surface-hover",
    "border",
    "border-strong",
    "fg",
    "fg-muted",
    "fg-subtle",
    "accent",
    "accent-fg",
    "ok",
    "warn",
    "danger",
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Paths {
    pub game_dir: PathBuf,
    pub leonida_exe: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub shader_replace: PathBuf,
}

/// The recording threads the game takes (`apps/leonida/src/subrender.rs`): its own 5, up to 8. It reads any other count
/// as 5, with a warning.
const WORKERS: std::ops::RangeInclusive<u8> = 5..=8;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    pub console: String,
    pub resolution: String,
    pub skip_intro: bool,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    pub dlss_preset: String,
    /// "default" (the game's own textures), "auto-soft" or "auto" (sharper ones with an upscaler): LEONIDA_MIP_BIAS.
    pub texture_sharpness: String,
    /// The game's recording threads, one of [`WORKERS`].
    pub subrender_workers: u8,
    pub dstorage_cache_gb: Option<u64>,
    pub use_mfg_unlocker: bool,
    pub mfg_unlocker: PathBuf,
    /// "default" (the game's own choice: F1, Alt+Enter), "borderless" or "windowed": LEONIDA_DISPLAY_MODE.
    pub display_mode: String,
    /// "off" (the game's default: nothing passed) or "on": LEONIDA_HDR=1.
    pub hdr: String,
    /// Mandy's advanced options: LEONIDA_* variables as NAME=value, separated by ; or new lines, passed last at
    /// PLAY (they win over the launcher's own).
    pub advanced: String,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            console: "series-s".into(),
            resolution: DEFAULT.into(),
            skip_intro: false,
            stream_budget: None,
            card_budget: None,
            dlss_preset: DEFAULT.into(),
            texture_sharpness: DEFAULT.into(),
            subrender_workers: 8,
            dstorage_cache_gb: None,
            use_mfg_unlocker: false,
            mfg_unlocker: PathBuf::new(),
            display_mode: DEFAULT.into(),
            hdr: "off".into(),
            advanced: String::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Theme {
    pub preset: String,
    pub colors: settings::Values,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            preset: "mandy".into(),
            colors: Default::default(),
        }
    }
}

/// The languages the launcher's window is translated into (launcher/src/lib/i18n/locales/<code>.json; English is the
/// source text). The game takes each of them as LEONIDA_LANGUAGE too (pt as its pt-BR).
pub const LANGUAGES: &[&str] = &["en", "fr", "es", "pt", "de", "ru"];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Config {
    pub paths: Paths,
    pub launch: LaunchOptions,
    pub theme: Theme,
    /// The window's language: one of LANGUAGES, or "" to follow Windows' (the default).
    pub language: String,
    /// The first start asked whether to make the shortcuts (Desktop and Start menu), whatever the answer: it is not
    /// asked again. A config saved before the question existed reads false, so it is asked once.
    #[serde(rename = "shortcutsAsked")]
    pub shortcuts_asked: bool,
    /// The folder Mandy installed itself in when the player chose one (`selfinstall.rs`); empty: the default folder,
    /// or not installed yet. A config saved before the field existed reads empty.
    #[serde(rename = "installDir")]
    pub install_dir: PathBuf,
    /// The start's notice "Saves found on this PC: import them?" was closed or used: it is not shown again. A config
    /// saved before the notice existed reads false.
    #[serde(rename = "savesOffered")]
    pub saves_offered: bool,
    /// What choosing PS5 Pro replaced, kept by the window (`SettingsStore.setGraphicsPreset`) to put it back when
    /// another console is chosen; none while PS5 Pro is not on.
    #[serde(rename = "ps5ProReplaced", skip_serializing_if = "Option::is_none")]
    pub ps5_pro_replaced: Option<Replaced>,
    /// The player's own values of the settings a profile sets, by key, from before a profile was chosen: "Custom" puts
    /// them back (the window's `SettingsStore.applyProfile`). None while no profile replaced any.
    #[serde(rename = "ownSettings", skip_serializing_if = "Option::is_none")]
    pub own_settings: Option<settings::Values>,
    /// The last version whose news were closed; empty in a config of a launcher that had none. A first start has its own
    /// version here ([`Config::initial`]): the news are for a player who comes from another one.
    #[serde(rename = "newsSeen")]
    pub news_seen: String,
    /// The ids of the team's messages already closed (message.rs), the newest last.
    #[serde(rename = "messagesSeen", skip_serializing_if = "Vec::is_empty")]
    pub messages_seen: Vec<String>,
    /// Count this player's games by version (live_count.rs). On unless turned off, also in a config saved before.
    #[serde(rename = "countPlays")]
    pub count_plays: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            paths: Paths::default(),
            launch: LaunchOptions::default(),
            theme: Theme::default(),
            language: String::new(),
            shortcuts_asked: false,
            install_dir: PathBuf::new(),
            saves_offered: false,
            ps5_pro_replaced: None,
            own_settings: None,
            news_seen: String::new(),
            messages_seen: Vec::new(),
            count_plays: true,
        }
    }
}

/// Settings a choice wrote, by key, each with the value it had before.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Replaced {
    pub before: settings::Values,
    pub wrote: settings::Values,
}

impl Config {
    /// The config of a first start: the paths found on this PC, and the console profile its card's memory calls for
    /// (`pcsetup::initial_console`; a saved config is never changed by it).
    pub fn initial(base: &Path) -> Self {
        Self::initial_with(base, &GameSearch::of_this_pc(), vram_of_this_pc())
    }

    fn initial_with(base: &Path, search: &GameSearch, vram_bytes: Option<usize>) -> Self {
        let from_env = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let cwd = env::current_dir().ok();
        let launcher = env::current_exe().ok();
        let beside = launcher.as_deref().and_then(Path::parent);
        let game_dir = search.env_dir.clone().or_else(|| search.find()).unwrap_or_default();
        let leonida_exe = [beside, cwd.as_deref(), Some(game_dir.as_path())]
            .into_iter()
            .flatten()
            .filter(|dir| !dir.as_os_str().is_empty())
            .flat_map(|dir| {
                // The game's runtime is leonida.exe; the launcher is Mandy.exe, never taken for it.
                [dir.join("leonida.exe"), dir.join("bin").join("leonida.exe")]
            })
            .find(|file| file.is_file() && !is_this_launcher(file))
            .unwrap_or_default();
        let data_dir = from_env("LEONIDA_DATA_DIR")
            .unwrap_or_else(|| default_data_dir(beside, &game_dir, base));
        Self {
            paths: Paths {
                game_dir,
                leonida_exe,
                data_dir,
                cache_dir: from_env("LEONIDA_CACHE_DIR").unwrap_or_else(|| default_cache_dir(beside, base)),
                shader_replace: from_env("LEONIDA_SHADER_REPLACE").unwrap_or_default(),
            },
            launch: LaunchOptions {
                console: crate::pcsetup::initial_console(vram_bytes).into(),
                ..LaunchOptions::default()
            },
            news_seen: crate::updater::CURRENT_VERSION.into(),
            ..Self::default()
        }
    }

    pub fn load(base: &Path) -> Result<Self> {
        Self::load_with(base, &GameSearch::of_this_pc(), vram_of_this_pc)
    }

    /// `vram` is only asked when no config is saved yet (the first start).
    fn load_with(base: &Path, search: &GameSearch, vram: impl FnOnce() -> Option<usize>) -> Result<Self> {
        let path = base.join("launcher-config.json");
        match fs::read(&path) {
            Ok(bytes) => {
                let mut config: Self = serde_json::from_slice(settings::without_bom(&bytes))
                    .with_context(|| format!("Reading {}", path.display()))?;
                let beside = env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Path::to_owned));
                let mut changed = migrate_core_exe(&mut config.paths, beside.as_deref());
                // A language this launcher does not have (an edited file, a newer launcher's): follow Windows.
                if !config.language.is_empty() && !LANGUAGES.contains(&config.language.as_str()) {
                    config.language.clear();
                    changed = true;
                }
                // "Game default", a choice until 2.1.0, was the same as "off" in the game.
                if config.launch.hdr == DEFAULT {
                    config.launch.hdr = "off".into();
                    changed = true;
                }
                // A count an earlier launcher offered and the game never took: the nearest it takes.
                let workers = config.launch.subrender_workers.clamp(*WORKERS.start(), *WORKERS.end());
                if workers != config.launch.subrender_workers {
                    config.launch.subrender_workers = workers;
                    changed = true;
                }
                // A saved config without the game's folder: look for it once more (a copy added since).
                if config.paths.game_dir.as_os_str().is_empty()
                    && let Some(dir) = search.find()
                {
                    config.paths.game_dir = dir;
                    changed = true;
                }
                // A saved game folder without the whole game (a lone copy of the game's exe was taken for it, as
                // 2.0.0 did with an exe in Downloads): a folder with the whole game found elsewhere replaces it.
                // PLAY only warns about an incomplete folder; a complete one, picked or found, is never changed, nor
                // is anything while LEONIDA_GAME_DIR is set or the size check is turned off.
                let skip_check = search.skip_check
                    || crate::diagnostics::file_check_skipped(&config.launch.advanced, None);
                if search.env_dir.is_none()
                    && !skip_check
                    && !config.paths.game_dir.as_os_str().is_empty()
                    && !search.is_complete(&config.paths.game_dir)
                    && let Some(dir) = search.find_complete()
                {
                    config.paths.game_dir = dir;
                    changed = true;
                }
                if changed {
                    let _ = config.save(base);
                }
                Ok(config)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::initial_with(base, search, vram())),
            Err(error) => Err(error).with_context(|| format!("Opening {}", path.display())),
        }
    }

    pub fn save(&self, base: &Path) -> Result<()> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        settings::atomic_write(&base.join("launcher-config.json"), &bytes)
    }

    pub fn validate(&self) -> Result<()> {
        let options = &self.launch;
        ensure!(
            matches!(options.console.as_str(), "series-x" | "series-s"),
            "Choose a console"
        );
        ensure!(
            options.resolution == DEFAULT
                || SETTINGS.iter().any(|def| {
                    def.key == "resolution"
                        && def
                            .choices
                            .iter()
                            .any(|choice| choice.text == options.resolution)
                }),
            "Choose a supported resolution"
        );
        ensure!(
            matches!(
                options.dlss_preset.as_str(),
                "default" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"
            ),
            "Choose a supported DLSS preset"
        );
        ensure!(
            matches!(
                options.texture_sharpness.as_str(),
                "default" | "auto-soft" | "auto"
            ),
            "Choose a texture sharpness"
        );
        ensure!(
            matches!(options.display_mode.as_str(), "default" | "borderless" | "windowed"),
            "Choose a display mode"
        );
        ensure!(
            matches!(options.hdr.as_str(), "off" | "on"),
            "Choose an HDR mode"
        );
        ensure!(
            WORKERS.contains(&options.subrender_workers),
            "Subrender workers must be between 5 and 8"
        );
        for (label, value) in [
            ("Stream budget", options.stream_budget),
            ("Card budget", options.card_budget),
        ] {
            ensure!(
                value.is_none_or(|amount| (1..=(u64::MAX >> 20)).contains(&amount)),
                "{label} must be a positive number of MB"
            );
        }
        ensure!(
            options
                .dstorage_cache_gb
                .is_none_or(|amount| amount <= (u64::MAX >> 30)),
            "DirectStorage cache cap is too large"
        );
        ensure!(
            self.language.is_empty() || LANGUAGES.contains(&self.language.as_str()),
            "Unknown language"
        );
        ensure!(
            matches!(
                self.theme.preset.as_str(),
                "mandy" | "ember" | "obsidian" | "paper" | "zinc" | "chalk"
            ),
            "Unknown theme"
        );
        for (key, value) in &self.theme.colors {
            let digits = value.strip_prefix('#').unwrap_or("");
            ensure!(
                THEME_TOKENS.contains(&key.as_str())
                    && digits.len() == 6
                    && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
                "Invalid theme color {key}"
            );
        }
        Ok(())
    }
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "Choose an absolute path");
    // Keep the user-facing Windows path syntax for arguments and environment variables.
    Ok(path.to_owned())
}

fn is_in_source_tree(path: &Path) -> bool {
    path.ancestors().any(|dir| dir.join(".leonida-root").is_file())
}

pub fn writable_dir(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let parent = path
        .ancestors()
        .find(|dir| dir.exists())
        .context("This drive does not exist")?;
    let resolved = parent.canonicalize()?;
    ensure!(resolved.is_dir(), "{} is a file", parent.display());
    ensure!(
        !is_in_source_tree(&resolved),
        "Choose a folder outside the LEONIDA source tree"
    );
    Ok(path)
}

/// The game's own id: a data folder holding it is one leonida.exe writes (saves, settings).
const TITLE_ID: &str = "7952987A";

/// Where the saves and settings live when nothing says: the package's `data\` (the parent of `bin\` that holds
/// the launcher, or the launcher's own folder), else the game folder's `data\` only when it already holds the game's
/// id (the game dump has a `data\` of its own, with `ttdb`, that must never be taken for it), else the launcher's
/// config folder.
fn default_data_dir(beside: Option<&Path>, game_dir: &Path, base: &Path) -> PathBuf {
    let packaged = beside
        .into_iter()
        .flat_map(|dir| [dir.parent().map(|p| p.join("data")), Some(dir.join("data"))])
        .flatten()
        .find(|dir| dir.is_absolute() && dir.join(TITLE_ID).is_dir());
    if let Some(dir) = packaged {
        return dir;
    }
    let in_game = game_dir.join("data");
    if in_game.is_absolute() && in_game.join(TITLE_ID).is_dir() {
        return in_game;
    }
    base.join("data")
}

/// Where the pipelines and shaders live when nothing says: the package's `cache\` (beside the `data\` that holds the
/// game's id, the parent of `bin\`), the folder the package's `.bat` files use, so the launcher and a start without
/// it share one warm cache; else the launcher's config folder.
fn default_cache_dir(beside: Option<&Path>, base: &Path) -> PathBuf {
    beside
        .into_iter()
        .flat_map(|dir| [dir.parent().map(Path::to_path_buf), Some(dir.to_path_buf())])
        .flatten()
        .find(|root| root.is_absolute() && root.join("data").join(TITLE_ID).is_dir())
        .map(|root| root.join("cache"))
        .unwrap_or_else(|| base.join("cache"))
}

pub fn data_dir(path: &Path) -> Result<PathBuf> {
    let dir = writable_dir(path)?;
    writable_dir(&dir.join("7952987A"))?;
    Ok(dir)
}

/// What a path the launcher needs and that was never chosen says: which one, and where it is chosen ({exe}: `GAME_EXE`).
/// The front end translates them (`<lang>.backend.json`; scripts/check_i18n.py reads them here) and offers a button to
/// that page for any text with "is not set. Choose it in Settings" (`missingPath` in src/lib/state/playView.ts).
const NOT_SET: &[(&str, &str)] = &[
    ("gameDir", "Your GTA VI folder is not set. Choose it in Settings → Game & Paths: the folder that contains {exe}."),
    ("leonidaExe", "leonida.exe (Mandy core) is not set. Choose it in Settings → Game & Paths."),
    ("dataDir", "The data folder (saves and settings) is not set. Choose it in Settings → Game & Paths."),
    ("cacheDir", "The shader cache folder is not set. Choose it in Settings → Game & Paths."),
];

/// Refuses an empty path the launcher needs, by name (`NOT_SET`).
pub fn ensure_set(key: &str, path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        && let Some((_, text)) = NOT_SET.iter().find(|(name, _)| *name == key)
    {
        anyhow::bail!(text.replace("{exe}", GAME_EXE));
    }
    Ok(())
}

pub fn validate_path(key: &str, path: &Path) -> Result<()> {
    ensure_set(key, path)?;
    match key {
        "gameDir" => {
            ensure!(
                absolute(path)?.join(GAME_EXE).is_file(),
                "Select the folder containing {GAME_EXE}"
            );
        }
        "leonidaExe" => {
            ensure!(
                absolute(path)?.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
                "Select the game's runtime (leonida.exe)"
            );
        }
        "dataDir" => {
            data_dir(path)?;
        }
        "cacheDir" => {
            writable_dir(path)?;
        }
        "shaderReplace" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a shader replacement folder"
            );
        }
        "mfgUnlocker" => {
            let ext = "dll";
            ensure!(
                path.as_os_str().is_empty()
                    || (absolute(path)?.is_file()
                        && path
                            .extension()
                            .is_some_and(|given| given.eq_ignore_ascii_case(ext))),
                "Select an existing .{ext} file"
            );
        }
        _ => anyhow::bail!("Unknown path field"),
    }
    Ok(())
}

/// The runtime's exe as configured stays as it is: the runtime is leonida.exe, and the launcher (Mandy.exe) is
/// never taken for it (an older rule moved a configured leonida.exe to a mandy.exe beside it, which is now the
/// launcher itself and made it start itself again and again). A configured path that is this launcher is cleared.
pub fn migrate_core_exe(paths: &mut Paths, _beside: Option<&Path>) -> bool {
    if !paths.leonida_exe.as_os_str().is_empty() && is_this_launcher(&paths.leonida_exe) {
        paths.leonida_exe = PathBuf::new();
        return true;
    }
    false
}

/// Whether `file` is this launcher's own exe (Mandy.exe): it must never be taken for the game's runtime, which
/// it would start again and again.
fn is_this_launcher(file: &std::path::Path) -> bool {
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).ok();
    std::env::current_exe().ok().and_then(|me| canon(&me)).is_some_and(|me| canon(file) == Some(me))
}

/// This PC's card's own memory, read once for a first start's console profile. In the tests, none (the card of the PC
/// they run on must not change what they check): they give theirs to `initial_with` and `load_with`.
fn vram_of_this_pc() -> Option<usize> {
    if cfg!(test) { None } else { crate::hardware::detect().vram() }
}

/// Where the game's folder is looked for, and what makes a folder the game's: the game's exe and every file of the
/// package's manifest with its size (the check PC Setup and PLAY make, one stat a file). A lone copy of the exe (in
/// Downloads, say) is only taken when no folder with the whole game is found, so PC Setup can say what it lacks.
pub struct GameSearch<'a> {
    /// The manifest a folder is checked against: `diagnostics::manifest()`, a short list in the tests.
    pub files: &'a [crate::diagnostics::ManifestFile],
    /// `LEONIDA_GAME_DIR`: taken as it is, and a saved folder is never replaced while it is set.
    pub env_dir: Option<PathBuf>,
    /// The size check is turned off (`LEONIDA_SKIP_FILE_CHECK`, another packaging on purpose): the first folder with
    /// the game's exe is taken, as before.
    pub skip_check: bool,
    /// The folders the launcher starts from: the working folder, its exe's folder and that folder's parent.
    pub nearby: Vec<PathBuf>,
    /// Where to look further, a few levels down (`search_roots`).
    pub roots: Vec<PathBuf>,
}

impl GameSearch<'static> {
    /// This PC's: the environment, the launcher's folders and the usual places a copy is kept. In the tests, nothing
    /// of the PC they run on (a game copied there must not change what they check).
    pub fn of_this_pc() -> Self {
        let env_set = |key| env::var_os(key).filter(|v| !v.is_empty());
        let mut search = Self {
            files: crate::diagnostics::manifest(),
            env_dir: env_set("LEONIDA_GAME_DIR").map(PathBuf::from),
            skip_check: crate::diagnostics::file_check_skipped(
                "",
                env::var(crate::diagnostics::SKIP_FILE_CHECK).ok().as_deref(),
            ),
            nearby: Vec::new(),
            roots: Vec::new(),
        };
        if cfg!(test) {
            search.env_dir = None;
            search.skip_check = false;
            return search;
        }
        let beside = env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_owned));
        search.nearby = [env::current_dir().ok(), beside.clone(), beside.as_deref().and_then(Path::parent).map(Path::to_owned)]
            .into_iter()
            .flatten()
            .collect();
        search.roots = search_roots();
        search
    }
}

impl GameSearch<'_> {
    fn has_exe(dir: &Path) -> bool {
        dir.join(GAME_EXE).is_file()
    }

    /// Whether `dir` holds the whole game (only the exe when the size check is off).
    pub fn is_complete(&self, dir: &Path) -> bool {
        Self::has_exe(dir)
            && (self.skip_check || crate::diagnostics::size_problems(dir, self.files).is_empty())
    }

    /// The game's folder: the first folder with the whole game (the launcher's folders first, then the usual
    /// places); without one, the first folder holding the game's exe; `None` when no folder has the exe.
    pub fn find(&self) -> Option<PathBuf> {
        let mut first_exe = None;
        self.walk(|dir| {
            if !Self::has_exe(dir) {
                return false;
            }
            first_exe.get_or_insert_with(|| dir.to_owned());
            self.is_complete(dir)
        })
        .or(first_exe)
    }

    /// The first folder with the whole game, or `None`.
    pub fn find_complete(&self) -> Option<PathBuf> {
        self.walk(|dir| self.is_complete(dir))
    }

    /// The first folder `wanted` accepts: the launcher's folders, then the roots, breadth first a few levels down,
    /// skipping Windows' own folders. Bounded (depth, folders looked at) so a first start stays quick.
    fn walk(&self, mut wanted: impl FnMut(&Path) -> bool) -> Option<PathBuf> {
        const DEPTH: usize = 4;
        const MAX_FOLDERS: usize = 40_000;
        if let Some(dir) = self.nearby.iter().find(|dir| wanted(dir)) {
            return Some(dir.clone());
        }
        let skip = |name: &str| {
            let n = name.to_ascii_lowercase();
            n.starts_with('$')
                || n.starts_with('.')
                || matches!(
                    n.as_str(),
                    "windows" | "programdata" | "appdata" | "system volume information" | "recovery" | "node_modules"
                        | "perflogs" | "msocache" | "windowsapps"
                )
        };
        let mut seen = 0usize;
        for root in &self.roots {
            let mut queue = std::collections::VecDeque::from([(root.clone(), 0usize)]);
            while let Some((dir, depth)) = queue.pop_front() {
                if wanted(&dir) {
                    return Some(dir);
                }
                seen += 1;
                if seen > MAX_FOLDERS || depth >= DEPTH {
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let Ok(kind) = entry.file_type() else { continue };
                    if kind.is_dir() && !kind.is_symlink() && !skip(&entry.file_name().to_string_lossy()) {
                        queue.push_back((entry.path(), depth + 1));
                    }
                }
            }
            if seen > MAX_FOLDERS {
                break;
            }
        }
        None
    }
}

/// The usual places a copy of the game is kept: the user's Documents, Desktop, Downloads and Games folders, and the
/// root, Games, XboxGames and Program Files folders of every drive.
fn search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = env::var_os("USERPROFILE").map(PathBuf::from) {
        for sub in ["Documents", "Desktop", "Downloads", "Games", "OneDrive/Documents", "OneDrive/Desktop"] {
            roots.push(home.join(sub));
        }
    }
    for letter in b'C'..=b'Z' {
        let drive = PathBuf::from(format!("{}:\\", letter as char));
        if !drive.is_dir() {
            continue;
        }
        for sub in ["Games", "XboxGames", "Jeux", "Program Files", "Program Files (x86)"] {
            roots.push(drive.join(sub));
        }
        roots.push(drive);
    }
    roots
}

#[cfg(test)]
mod tests {
    /// A player who comes from an older launcher is shown the news, and is counted unless they say no; a first start has
    /// nothing new to be told.
    #[test]
    fn an_older_config_has_not_seen_the_news_and_a_first_one_has() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("launcher-config.json"), r#"{"launch": {"console": "series-x"}, "shortcutsAsked": true}"#).unwrap();
        let older = Config::load(dir.path()).unwrap();
        assert_eq!(older.news_seen, "");
        assert!(older.count_plays && older.messages_seen.is_empty() && older.own_settings.is_none());
        let files: Vec<crate::diagnostics::ManifestFile> = Vec::new();
        let search = GameSearch { files: &files, env_dir: None, skip_check: false, nearby: Vec::new(), roots: Vec::new() };
        let first = Config::initial_with(dir.path(), &search, None);
        assert_eq!(first.news_seen, crate::updater::CURRENT_VERSION);
        assert!(first.count_plays);
        // Kept as they are.
        let mut changed = older;
        changed.count_plays = false;
        changed.news_seen = "2.2.0".into();
        changed.messages_seen = vec!["a".into(), "b".into()];
        changed.own_settings = Some(settings::Values::from([("upscaler".to_owned(), "fsr".to_owned())]));
        changed.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), changed);
    }


    #[test]
    fn cache_folder_is_the_packages_one_the_bat_files_use() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("pkg").join("bin");
        let base = root.path().join("base");
        std::fs::create_dir_all(&bin).unwrap();
        // No package data yet: the launcher's own.
        assert_eq!(super::default_cache_dir(Some(&bin), &base), base.join("cache"));
        std::fs::create_dir_all(root.path().join("pkg").join("data").join("7952987A")).unwrap();
        assert_eq!(super::default_cache_dir(Some(&bin), &base), root.path().join("pkg").join("cache"));
        assert_eq!(super::default_cache_dir(None, &base), base.join("cache"));
    }

    #[test]
    fn data_folder_is_the_packages_never_the_game_dumps_own() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("pkg").join("bin");
        let game = root.path().join("game");
        let base = root.path().join("base");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(game.join("data").join("ttdb")).unwrap();
        // The game dump's data (ttdb) is not taken; nothing else: the launcher's own.
        assert_eq!(super::default_data_dir(Some(&bin), &game, &base), base.join("data"));
        // The package's data with the game's id wins.
        std::fs::create_dir_all(root.path().join("pkg").join("data").join("7952987A")).unwrap();
        assert_eq!(super::default_data_dir(Some(&bin), &game, &base), root.path().join("pkg").join("data"));
        // Without a package, a game data folder that already holds the id is taken.
        std::fs::create_dir_all(game.join("data").join("7952987A")).unwrap();
        assert_eq!(super::default_data_dir(None, &game, &base), game.join("data"));
    }

    use super::*;

    #[test]
    fn texture_sharpness_is_the_games_own_by_default_and_takes_three_values() {
        let mut config: Config = serde_json::from_str(r#"{"launch": {"dlssPreset": "K"}}"#).unwrap();
        assert_eq!(config.launch.texture_sharpness, "default");
        for value in ["default", "auto-soft", "auto"] {
            config.launch.texture_sharpness = value.into();
            config.validate().unwrap();
        }
        config.launch.texture_sharpness = "-1.5".into();
        assert_eq!(config.validate().unwrap_err().to_string(), "Choose a texture sharpness");
    }

    /// The options that did nothing in the game (2.1.0) are gone: a config that has them loads, with its other values,
    /// and is saved back without them; a count of recording threads the game does not take comes to the nearest.
    #[test]
    fn an_older_config_with_the_dead_options_loads_and_drops_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launcher-config.json");
        let dead = r#""ultimateEdition": true, "viceCityPack": true, "dlssInt8": "m-int8", "rt": "off", "mipBias": -0.5, "ultrawide": true"#;
        for (saved, workers) in [(12, 8), (3, 5), (6, 6)] {
            let launch = format!(r#"{{"launch": {{"console": "series-x", "hdr": "default", "subrenderWorkers": {saved}, {dead}}}}}"#);
            fs::write(&path, launch).unwrap();
            let config = Config::load(dir.path()).unwrap();
            assert_eq!(config.launch.console, "series-x");
            assert_eq!(config.launch.subrender_workers, workers, "{saved}");
            assert_eq!(config.launch.hdr, "off", "Game default was off in the game");
            config.save(dir.path()).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            for key in ["ultimateEdition", "viceCityPack", "dlssInt8", "\"rt\"", "mipBias", "ultrawide"] {
                assert!(!text.contains(key), "{key} in {text}");
            }
        }
    }

    /// DLSS 5 (Neural Rendering) is the game's `neural_rendering` in settings.ini now (shared with its F1 menu): the
    /// switch an older launcher kept in launcher-config.json (`dlssNr`) is read without error, ignored, and not saved.
    #[test]
    fn an_older_config_with_the_dlss_nr_switch_loads_and_drops_it() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("launcher-config.json");
        fs::write(&path, r#"{"launch": {"console": "series-x", "dlssNr": true}, "language": "fr"}"#).unwrap();
        let config = Config::load(temp.path()).unwrap();
        assert_eq!(config.launch.console, "series-x");
        assert_eq!(config.language, "fr");
        config.save(temp.path()).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("dlssNr"), "{saved}");
        let json = serde_json::to_value(LaunchOptions::default()).unwrap();
        assert!(json.get("dlssNr").is_none());
    }

    #[test]
    fn display_mode_and_hdr_read_as_the_games_default_when_missing_and_validate_their_choices() {
        // A config saved before the two rows existed.
        let mut config: Config =
            serde_json::from_str(r#"{"launch": {"console": "series-x"}}"#).unwrap();
        assert_eq!(config.launch.display_mode, "default");
        assert_eq!(config.launch.hdr, "off");
        let json = serde_json::to_value(&config.launch).unwrap();
        assert_eq!(json["displayMode"], "default");
        assert_eq!(json["hdr"], "off");
        for mode in ["default", "borderless", "windowed"] {
            config.launch.display_mode = mode.into();
            config.validate().unwrap();
        }
        config.launch.display_mode = "fullscreen".into();
        assert_eq!(config.validate().unwrap_err().to_string(), "Choose a display mode");
        config.launch.display_mode = "default".into();
        for hdr in ["off", "on"] {
            config.launch.hdr = hdr.into();
            config.validate().unwrap();
        }
        config.launch.hdr = "1".into();
        assert_eq!(config.validate().unwrap_err().to_string(), "Choose an HDR mode");
    }

    /// The first start takes the console profile from the card's memory (Series X from 11 GB, Series S below it or
    /// when the memory is unknown); a saved config keeps the player's choice whatever the card.
    #[test]
    fn the_first_config_takes_its_console_from_the_video_memory_and_a_saved_one_keeps_its_own() {
        let gib = |gb: u64| Some((gb << 30) as usize);
        let files: Vec<crate::diagnostics::ManifestFile> = Vec::new();
        let search = GameSearch { files: &files, env_dir: None, skip_check: false, nearby: Vec::new(), roots: Vec::new() };
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::initial_with(dir.path(), &search, gib(8)).launch.console, "series-s");
        assert_eq!(Config::initial_with(dir.path(), &search, gib(16)).launch.console, "series-x");
        assert_eq!(Config::initial_with(dir.path(), &search, None).launch.console, "series-s");
        // No config saved yet: load builds the first one from the memory it is given.
        assert_eq!(Config::load_with(dir.path(), &search, || gib(16)).unwrap().launch.console, "series-x");
        // A saved Series S config on a 32 GB card: unchanged, and the card is not even read.
        let config = Config::initial_with(dir.path(), &search, gib(8));
        config.save(dir.path()).unwrap();
        let before = fs::read(dir.path().join("launcher-config.json")).unwrap();
        let loaded = Config::load_with(dir.path(), &search, || panic!("a saved config does not read the card")).unwrap();
        assert_eq!(loaded.launch.console, "series-s");
        assert_eq!(fs::read(dir.path().join("launcher-config.json")).unwrap(), before);
        let loaded = Config::load_with(dir.path(), &search, || gib(32)).unwrap();
        assert_eq!(loaded.launch.console, "series-s");
    }

    #[test]
    fn a_path_never_chosen_is_named_with_where_to_choose_it() {
        let said = |key: &str, path: &str| validate_path(key, Path::new(path)).unwrap_err().to_string();
        assert_eq!(
            said("gameDir", ""),
            "Your GTA VI folder is not set. Choose it in Settings → Game & Paths: the folder that contains game_scarlett_master.exe."
        );
        for (key, name) in [("leonidaExe", "leonida.exe"), ("dataDir", "data folder"), ("cacheDir", "shader cache folder")] {
            let text = said(key, "");
            assert!(text.contains(name), "{text}");
            assert!(text.contains("is not set. Choose it in Settings → Game & Paths"), "{text}");
        }
        // A relative one keeps its own words, and an optional one may stay empty.
        for key in ["gameDir", "leonidaExe", "dataDir", "cacheDir"] {
            assert_eq!(said(key, "game"), "Choose an absolute path", "{key}");
        }
        validate_path("shaderReplace", Path::new("")).unwrap();
        validate_path("mfgUnlocker", Path::new("")).unwrap();
    }

    #[test]
    fn language_is_kept_validated_and_an_unknown_one_follows_windows() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        assert_eq!(config.language, "");
        for code in LANGUAGES {
            config.language = (*code).into();
            config.save(dir.path()).unwrap();
            assert_eq!(Config::load(dir.path()).unwrap().language, *code);
        }
        config.language = "xx".into();
        assert_eq!(
            config.validate().unwrap_err().to_string(),
            "Unknown language"
        );
        let path = dir.path().join("launcher-config.json");
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace("\"language\": \"ru\"", "\"language\": \"xx\"");
        fs::write(&path, text).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap().language, "");
    }

    #[test]
    fn config_round_trips_paths_launch_and_palette() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        config.launch.resolution = "2560x1440".into();
        config.launch.card_budget = Some(6144);
        config.theme.preset = "paper".into();
        config
            .theme
            .colors
            .insert("accent".into(), "#333333".into());
        config.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), config);
        config
            .theme
            .colors
            .insert("accent".into(), "#xyzxyz".into());
        assert!(config.save(dir.path()).is_err());
        assert_eq!(
            Config::load(dir.path()).unwrap().theme.colors["accent"],
            "#333333"
        );
    }

    /// What PS5 Pro replaced is kept over a restart of the launcher, and a config without it has none.
    #[test]
    fn what_ps5_pro_replaced_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        config.save(dir.path()).unwrap();
        assert!(!fs::read_to_string(dir.path().join("launcher-config.json")).unwrap().contains("ps5ProReplaced"));
        let of = |value: &str| settings::Values::from([("upscaler".into(), value.into())]);
        config.ps5_pro_replaced = Some(Replaced { before: of("fsr"), wrote: of("dlss") });
        config.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap().ps5_pro_replaced, config.ps5_pro_replaced);
    }

    /// A config an older launcher saved, with the bindings file path it kept (`paths.bindings`, gone since the keys
    /// are set in the game's own menu), loads with its other values; saved back, it has no bindings path.
    #[test]
    fn an_older_config_with_a_bindings_path_loads_and_is_saved_back_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("Game");
        let mut config = Config::initial(dir.path());
        config.paths.game_dir = game.clone();
        config.launch.resolution = "2560x1440".into();
        config.save(dir.path()).unwrap();
        let path = dir.path().join("launcher-config.json");
        let mut json: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        json["paths"]["bindings"] = serde_json::Value::String(game.join("bindings.ini").to_string_lossy().into_owned());
        fs::write(&path, serde_json::to_string_pretty(&json).unwrap()).unwrap();

        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded, config);
        loaded.save(dir.path()).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved["paths"].get("bindings").is_none(), "{saved}");
        assert_eq!(saved["paths"]["gameDir"], game.to_string_lossy().as_ref());
    }

    /// The shortcuts question: not asked in a new config, nor in one saved before the field existed; an answer is kept.
    #[test]
    fn shortcuts_asked_is_false_by_default_and_in_an_older_config_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        assert!(!config.shortcuts_asked);
        assert!(!Config::default().shortcuts_asked);
        let older: Config = serde_json::from_str(r#"{"launch": {"console": "series-x"}, "language": "fr"}"#).unwrap();
        assert!(!older.shortcuts_asked);
        assert_eq!(older.language, "fr");
        config.shortcuts_asked = true;
        config.save(dir.path()).unwrap();
        let text = fs::read_to_string(dir.path().join("launcher-config.json")).unwrap();
        assert!(text.contains("\"shortcutsAsked\": true"), "{text}");
        assert!(Config::load(dir.path()).unwrap().shortcuts_asked);
    }

    /// The saves notice: not shown yet in a new config, nor in one saved before the field existed; once shown it is kept.
    #[test]
    fn saves_offered_is_false_by_default_and_in_an_older_config_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        assert!(!config.saves_offered);
        let older: Config = serde_json::from_str(r#"{"shortcutsAsked": true}"#).unwrap();
        assert!(!older.saves_offered);
        config.saves_offered = true;
        config.save(dir.path()).unwrap();
        let text = fs::read_to_string(dir.path().join("launcher-config.json")).unwrap();
        assert!(text.contains("\"savesOffered\": true"), "{text}");
        assert!(Config::load(dir.path()).unwrap().saves_offered);
    }

    /// The install folder: empty in a new config and in one saved before the field existed; a saved one is kept.
    #[test]
    fn install_dir_is_empty_by_default_and_in_an_older_config_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        assert!(config.install_dir.as_os_str().is_empty());
        let older: Config =
            serde_json::from_str(r#"{"launch": {"console": "series-x"}, "shortcutsAsked": true}"#).unwrap();
        assert!(older.install_dir.as_os_str().is_empty());
        assert!(older.shortcuts_asked);
        config.install_dir = dir.path().join("Mandy Launcher");
        config.save(dir.path()).unwrap();
        let text = fs::read_to_string(dir.path().join("launcher-config.json")).unwrap();
        assert!(text.contains("\"installDir\""), "{text}");
        assert_eq!(Config::load(dir.path()).unwrap().install_dir, dir.path().join("Mandy Launcher"));
    }

    /// A short manifest standing for the package's 109 files: the game's exe and two others, with their sizes.
    fn game_files() -> Vec<crate::diagnostics::ManifestFile> {
        [(GAME_EXE, 3), ("appdata0.rpf", 5), ("data/ttdb/graphics/a.ttpf", 2)]
            .into_iter()
            .map(|(name, size)| crate::diagnostics::ManifestFile { name: name.into(), size, sha256: "0".repeat(64) })
            .collect()
    }

    /// Writes the game in `dir`: every file of `files` with its size, or only the exe (a lone copy, as in Downloads).
    fn write_game(dir: &Path, files: &[crate::diagnostics::ManifestFile], whole: bool) {
        for file in files.iter().filter(|file| whole || file.name == GAME_EXE) {
            let path = dir.join(&file.name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![0u8; file.size as usize]).unwrap();
        }
    }

    fn search_in<'a>(files: &'a [crate::diagnostics::ManifestFile], nearby: &[&Path], roots: &[&Path]) -> GameSearch<'a> {
        GameSearch {
            files,
            env_dir: None,
            skip_check: false,
            nearby: nearby.iter().map(|dir| dir.to_path_buf()).collect(),
            roots: roots.iter().map(|dir| dir.to_path_buf()).collect(),
        }
    }

    /// Mandy started from Downloads, which holds a lone copy of the game's exe: the whole game found elsewhere is the
    /// game's folder, not Downloads (2.0.0 took Downloads, and PC Setup read 1 of 109 files).
    #[test]
    fn a_lone_exe_beside_the_launcher_loses_to_the_whole_game_elsewhere() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let downloads = root.path().join("Downloads");
        let documents = root.path().join("Documents");
        let game = documents.join("GTA").join("GTA6");
        write_game(&downloads, &files, false);
        write_game(&game, &files, true);
        let search = search_in(&files, &[&downloads], &[&downloads, &documents]);
        assert!(!search.is_complete(&downloads));
        assert!(search.is_complete(&game));
        assert_eq!(search.find(), Some(game.clone()));
        let base = root.path().join("base");
        assert_eq!(Config::initial_with(&base, &search, None).paths.game_dir, game);
        // Size checked: a file of another size makes the folder incomplete.
        fs::write(game.join("appdata0.rpf"), b"1234").unwrap();
        assert!(!search.is_complete(&game));
    }

    /// No folder holds the whole game: the first one with the game's exe is kept, so PC Setup says what it lacks.
    #[test]
    fn without_a_whole_game_the_first_folder_with_the_exe_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let downloads = root.path().join("Downloads");
        let other = root.path().join("Games").join("GTA6");
        write_game(&downloads, &files, false);
        write_game(&other, &files, false);
        let search = search_in(&files, &[&downloads], &[&root.path().join("Games")]);
        assert_eq!(search.find(), Some(downloads.clone()));
        assert_eq!(search.find_complete(), None);
        assert_eq!(Config::initial_with(&root.path().join("base"), &search, None).paths.game_dir, downloads);
        // From the roots too, with nothing beside the launcher.
        let search = search_in(&files, &[], &[&root.path().join("Games")]);
        assert_eq!(search.find(), Some(other));
        // No exe anywhere: nothing.
        assert_eq!(search_in(&files, &[], &[&root.path().join("base")]).find(), None);
    }

    /// A config 2.0.0 saved with the lone exe's folder: replaced (and saved) by the folder with the whole game. Not
    /// while LEONIDA_GAME_DIR is set or the size check is turned off, and not when no whole game is found.
    #[test]
    fn a_saved_incomplete_game_folder_is_replaced_by_the_whole_game() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let downloads = root.path().join("Downloads");
        let documents = root.path().join("Documents");
        let game = documents.join("GTA").join("GTA6");
        let base = root.path().join("base");
        fs::create_dir_all(&base).unwrap();
        write_game(&downloads, &files, false);
        let mut saved = Config::default();
        saved.paths.game_dir = downloads.clone();
        saved.save(&base).unwrap();
        let search = search_in(&files, &[&downloads], &[&documents]);

        // No whole game yet: kept.
        assert_eq!(Config::load_with(&base, &search, || None).unwrap().paths.game_dir, downloads);
        write_game(&game, &files, true);
        // LEONIDA_GAME_DIR set, or the size check turned off (environment or advanced options): kept.
        let pinned = GameSearch { env_dir: Some(downloads.clone()), ..search_in(&files, &[], &[&documents]) };
        assert_eq!(Config::load_with(&base, &pinned, || None).unwrap().paths.game_dir, downloads);
        let unchecked = GameSearch { skip_check: true, ..search_in(&files, &[], &[&documents]) };
        assert_eq!(Config::load_with(&base, &unchecked, || None).unwrap().paths.game_dir, downloads);
        let mut skipped = saved.clone();
        skipped.launch.advanced = "LEONIDA_SKIP_FILE_CHECK=1".into();
        skipped.save(&base).unwrap();
        assert_eq!(Config::load_with(&base, &search, || None).unwrap().paths.game_dir, downloads);
        saved.save(&base).unwrap();

        let loaded = Config::load_with(&base, &search, || None).unwrap();
        assert_eq!(loaded.paths.game_dir, game);
        assert_eq!(loaded.launch, saved.launch);
        // Saved: the next start reads it without looking again.
        let nothing = search_in(&files, &[], &[]);
        assert_eq!(Config::load_with(&base, &nothing, || None).unwrap().paths.game_dir, game);
    }

    /// A game folder with the whole game, picked by the player or found, is never changed, even when another folder
    /// with the whole game comes first in the search.
    #[test]
    fn a_saved_complete_game_folder_is_never_changed() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let first = root.path().join("Games").join("A");
        let picked = root.path().join("Elsewhere").join("GTA6");
        let base = root.path().join("base");
        fs::create_dir_all(&base).unwrap();
        write_game(&first, &files, true);
        write_game(&picked, &files, true);
        let mut saved = Config::default();
        saved.paths.game_dir = picked.clone();
        saved.save(&base).unwrap();
        let search = search_in(&files, &[&first], &[&root.path().join("Games")]);
        assert_eq!(search.find_complete(), Some(first));
        let before = fs::read(base.join("launcher-config.json")).unwrap();
        assert_eq!(Config::load_with(&base, &search, || None).unwrap().paths.game_dir, picked);
        assert_eq!(fs::read(base.join("launcher-config.json")).unwrap(), before, "not written back");
    }

    /// A config an editor saved as UTF-8 with a BOM (Notepad's "UTF-8 with BOM") loads with its values; the launcher
    /// writes it back without one.
    #[test]
    fn a_config_saved_with_a_utf8_bom_loads_and_is_written_back_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        config.paths.game_dir = dir.path().join("Game");
        config.launch.resolution = "2560x1440".into();
        config.language = "fr".into();
        config.save(dir.path()).unwrap();
        let path = dir.path().join("launcher-config.json");
        let with_bom = |text: &str| [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, with_bom(&text)).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), config);
        // A load that writes the file back (here: a language this launcher does not have) writes no BOM.
        fs::write(&path, with_bom(&text.replace("\"language\": \"fr\"", "\"language\": \"xx\""))).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap().language, "");
        let written = fs::read(&path).unwrap();
        assert!(written.starts_with(b"{"), "{:?}", &written[..3]);
    }
}
