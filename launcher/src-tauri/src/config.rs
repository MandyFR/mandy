use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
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
    pub wine_prefix: PathBuf,
    pub proton_path: PathBuf,
}

/// The recording threads the game takes (`apps/leonida/src/subrender.rs`): its own 5, up to 8. It reads any other count
/// as 5, with a warning.
const WORKERS: std::ops::RangeInclusive<u8> = 5..=8;

/// `LaunchOptions::engine` as it is at first.
const USUAL_ENGINE: &str = "usual";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    /// "usual", or "native": the second engine (native_engine.rs).
    pub engine: String,
    /// The player chose the engine. Until then the window picks it by the card (src/lib/settings/rules.ts, `nativeByDefault`).
    pub engine_chosen: bool,
    pub console: String,
    pub resolution: String,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    pub dlss_preset: String,
    /// The game's recording threads, one of [`WORKERS`].
    pub subrender_workers: u8,
    pub dstorage_cache_gb: Option<u64>,
    /// "no", "large" or "all": the textures a button makes ready ahead for the native engine (textures.rs).
    pub textures_ahead: String,
    /// "no", "8", "16", "32" (GB) or "all": textures the card unpacks itself, kept as the native engine meets them (card_textures.rs).
    pub card_textures: String,
    /// Where that cache is; empty: in the native engine's cache folder.
    pub card_textures_dir: PathBuf,
    pub use_mfg_unlocker: bool,
    pub mfg_unlocker: PathBuf,
    /// "default" (the game's own choice: F1, Alt+Enter), "borderless" or "windowed": LEONIDA_DISPLAY_MODE.
    pub display_mode: String,
    /// "last" (the display it was last on), "primary" or a display's id (displays.rs): LEONIDA_DISPLAY.
    pub game_display: String,
    /// That display's own name, to show while it is not connected.
    pub game_display_name: String,
    /// "default" (nothing passed: the game's own choice), "auto" or a number: LEONIDA_FG_FRAME_CAP.
    pub total_frame_rate: String,
    /// Mandy's advanced options: LEONIDA_* variables as NAME=value, separated by ; or new lines, passed last at
    /// PLAY (they win over the launcher's own).
    pub advanced: String,
    /// Linux compatibility runner ("auto", "umu", "proton", "wine").
    #[serde(default = "default_linux_runner")]
    pub linux_runner: String,
    /// Wrap the Linux launch command with Feral GameMode (`gamemoderun`).
    pub use_gamemode: bool,
    /// PLAY starts the game without the mods folder's mods, which stay as they are: LEONIDA_NO_MODS.
    pub without_mods: bool,
}

fn default_linux_runner() -> String {
    "auto".into()
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            engine: USUAL_ENGINE.into(),
            engine_chosen: false,
            console: "series-s".into(),
            resolution: DEFAULT.into(),
            stream_budget: None,
            card_budget: None,
            dlss_preset: DEFAULT.into(),
            subrender_workers: 8,
            dstorage_cache_gb: None,
            textures_ahead: crate::textures::NO.into(),
            card_textures: crate::card_textures::NO.into(),
            card_textures_dir: PathBuf::new(),
            use_mfg_unlocker: false,
            mfg_unlocker: PathBuf::new(),
            display_mode: DEFAULT.into(),
            game_display: crate::displays::LAST.into(),
            game_display_name: String::new(),
            total_frame_rate: DEFAULT.into(),
            advanced: String::new(),
            linux_runner: default_linux_runner(),
            use_gamemode: false,
            without_mods: false,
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
    /// The data folders used before, the last one first: kept each time the setting changes ([`Config::keep_folders`]),
    /// so that the saves left there are found again.
    #[serde(rename = "dataDirsUsed", skip_serializing_if = "Vec::is_empty")]
    pub data_dirs_used: Vec<PathBuf>,
    /// The window's first steps (the game's folder, Mandy's files, the player's saves) are still to be shown: until their
    /// Continue, and in a first config alone. One saved by an older launcher reads false: its player has been here before.
    #[serde(rename = "firstSteps", skip_serializing_if = "std::ops::Not::not")]
    pub first_steps: bool,
    /// HDR was on in the launcher and off in F1 when the two became one setting ([`move_hdr`]): the window says that it is
    /// off now, until that notice is closed.
    #[serde(rename = "hdrLeftOff", skip_serializing_if = "std::ops::Not::not")]
    pub hdr_left_off: bool,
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
    /// The notice that says so, with a button to say no, was closed or used: it is not shown again. A config saved before
    /// the notice existed reads false, so that it is said once.
    #[serde(rename = "countSaid")]
    pub count_said: bool,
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
            data_dirs_used: Vec::new(),
            first_steps: false,
            hdr_left_off: false,
            ps5_pro_replaced: None,
            own_settings: None,
            news_seen: String::new(),
            messages_seen: Vec::new(),
            count_plays: true,
            count_said: false,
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
    /// The config of a first start: the paths found beside the launcher, and the console profile its card's memory calls
    /// for (`pcsetup::initial_console`; a saved config is never changed by it). The drives are looked at once the window
    /// is there ([`Config::found_game`]).
    pub fn initial(base: &Path) -> Self {
        let config = Self::initial_with(base, &GameSearch::beside_the_launcher(), vram_of_this_pc());
        #[cfg(target_os = "macos")]
        let config = Self::on_a_mac(config, true);
        config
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
        let leonida_exe = leonida_exe_in([beside, cwd.as_deref(), Some(game_dir.as_path())].into_iter().flatten());
        let data_dir = from_env("LEONIDA_DATA_DIR")
            .unwrap_or_else(|| default_data_dir(beside, &game_dir, base));
        #[cfg(target_os = "linux")]
        let wine_prefix = crate::linux::default_wine_prefix(base);
        #[cfg(not(target_os = "linux"))]
        let wine_prefix = PathBuf::new();
        Self {
            paths: Paths {
                game_dir,
                leonida_exe,
                data_dir,
                cache_dir: from_env("LEONIDA_CACHE_DIR").unwrap_or_else(|| default_cache_dir(beside, base)),
                shader_replace: from_env("LEONIDA_SHADER_REPLACE").unwrap_or_default(),
                wine_prefix,
                proton_path: PathBuf::new(),
            },
            launch: LaunchOptions {
                console: crate::pcsetup::initial_console(vram_bytes).into(),
                ..LaunchOptions::default()
            },
            news_seen: crate::updater::CURRENT_VERSION.into(),
            first_steps: true,
            ..Self::default()
        }
    }

    pub fn load(base: &Path) -> Result<Self> {
        let config = Self::load_with(base, &GameSearch::beside_the_launcher(), vram_of_this_pc);
        #[cfg(target_os = "macos")]
        let config = config.map(|config| Self::on_a_mac(config, Self::saved_in(base).is_none()));
        config
    }

    /// A Mac has one engine, the native one, whatever a file says; `first`: nothing was saved yet.
    #[cfg(target_os = "macos")]
    fn on_a_mac(mut config: Self, first: bool) -> Self {
        config.launch.engine = crate::native_engine::NATIVE.into();
        // (No Start menu, and an app is where the player put it: nothing to ask about shortcuts.)
        config.shortcuts_asked = true;
        if first {
            crate::mac::begin_with(&mut config);
        }
        crate::mac::follow_the_app(&mut config.paths.leonida_exe);
        // (F1 may have been told another one since the launcher was.)
        if let Some(console) = settings::load_menu(&config.paths.data_dir).remove(settings::CONSOLE) {
            config.launch.console = console;
        }
        config
    }

    /// The paths a longer look finds, on every drive but for `limit` at most: the folder with the game for a config that
    /// has none, the whole game's for one that has not all of it ([`Config::load_with`]'s rules); then leonida.exe, and
    /// on a first start the data folder, when they are the found folder's. `None` when nothing changes.
    pub fn found_game(&self, base: &Path, limit: Duration) -> Option<Paths> {
        if !self.wants_game(&GameSearch::beside_the_launcher()) {
            return None;
        }
        let (config, base) = (self.clone(), base.to_owned());
        let (tell, told) = mpsc::channel();
        // A drive that sleeps, or a network's, can hold one read for longer than the limit: it is left behind.
        thread::spawn(move || {
            let search = GameSearch { until: Some(Instant::now() + limit), ..GameSearch::of_this_pc() };
            let _ = tell.send(config.found_game_with(&base, &search));
        });
        told.recv_timeout(limit + Duration::from_secs(1)).ok().flatten()
    }

    /// Whether the game's folder is still to be found: none is known, or it lacks something. Never while
    /// LEONIDA_GAME_DIR is set, nor, for an incomplete one, while the size check is turned off.
    fn wants_game(&self, search: &GameSearch) -> bool {
        let skip_check =
            search.skip_check || crate::diagnostics::file_check_skipped(&self.launch.advanced, None);
        let folder = &self.paths.game_dir;
        search.env_dir.is_none() && (folder.as_os_str().is_empty() || !skip_check && !search.is_complete(folder))
    }

    fn found_game_with(&self, base: &Path, search: &GameSearch) -> Option<Paths> {
        if !self.wants_game(search) {
            return None;
        }
        let known = !self.paths.game_dir.as_os_str().is_empty();
        let game_dir = if known { search.find_complete() } else { search.find() }?;
        let launcher = env::current_exe().ok();
        let beside = launcher.as_deref().and_then(Path::parent);
        let mut paths = Paths { game_dir, ..self.paths.clone() };
        if paths.leonida_exe.as_os_str().is_empty() {
            paths.leonida_exe = leonida_exe_in([paths.game_dir.as_path()].into_iter());
        }
        if Self::saved_in(base).is_none() && paths.data_dir == default_data_dir(beside, Path::new(""), base) {
            paths.data_dir = default_data_dir(beside, &paths.game_dir, base);
        }
        (paths != self.paths).then_some(paths)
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
                changed |= move_texture_sharpness(&bytes, &config.paths.data_dir);
                changed |= move_hdr(&bytes, &mut config);
                changed |= move_skip_intro(&bytes, &config.paths.data_dir);
                // A count an earlier launcher offered and the game never took: the nearest it takes.
                let workers = config.launch.subrender_workers.clamp(*WORKERS.start(), *WORKERS.end());
                if workers != config.launch.subrender_workers {
                    config.launch.subrender_workers = workers;
                    changed = true;
                }
                // A saved config without the game's folder: look for it once more (a copy added since), beside the
                // launcher only; the drives come later, as for the next one ([`Config::found_game`]).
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
                if !config.paths.game_dir.as_os_str().is_empty()
                    && config.wants_game(search)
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

    /// The config saved in `folder`, read as it is: nothing is looked for, brought up to date or written back.
    pub fn saved_in(folder: &Path) -> Option<Self> {
        let bytes = fs::read(folder.join("launcher-config.json")).ok()?;
        serde_json::from_slice(settings::without_bom(&bytes)).ok()
    }

    /// Before this config replaces `saved`, the one on disk: the data folder it leaves joins those used before, and none
    /// that `saved` knew is lost (the window may not know them all).
    pub fn keep_folders(&mut self, saved: &Self) {
        const MOST: usize = 10;
        let known = [&saved.paths.data_dir].into_iter().chain(&self.data_dirs_used).chain(&saved.data_dirs_used);
        let mut kept: Vec<PathBuf> = Vec::new();
        for dir in known {
            let same = |other: &PathBuf| other.as_os_str().eq_ignore_ascii_case(dir.as_os_str());
            if !dir.as_os_str().is_empty() && !same(&self.paths.data_dir) && !kept.iter().any(same) {
                kept.push(dir.clone());
            }
        }
        kept.truncate(MOST);
        self.data_dirs_used = kept;
    }

    pub fn validate(&self) -> Result<()> {
        let options = &self.launch;
        ensure!(
            matches!(options.engine.as_str(), USUAL_ENGINE | crate::native_engine::NATIVE),
            "Choose an engine"
        );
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
            matches!(options.display_mode.as_str(), "default" | "borderless" | "windowed"),
            "Choose a display mode"
        );
        ensure!(
            matches!(
                options.total_frame_rate.as_str(),
                "default" | "auto" | "60" | "90" | "116" | "120" | "138" | "144" | "158" | "165" | "180" | "224" | "240"
            ),
            "Choose a total frame-rate cap"
        );
        ensure!(
            options.linux_runner.is_empty()
                || matches!(options.linux_runner.as_str(), "auto" | "umu" | "proton" | "wine"),
            "Choose a Linux runner"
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
            matches!(options.textures_ahead.as_str(), "no" | "large" | "all"),
            "Choose which textures are made ready"
        );
        ensure!(
            matches!(options.card_textures.as_str(), "no" | "8" | "16" | "32" | "all"),
            "Choose how many textures are kept for the card"
        );
        ensure!(
            options.card_textures_dir.as_os_str().is_empty() || options.card_textures_dir.is_absolute(),
            "The folder of the textures for the card needs its whole path"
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
    ensure!(path.is_absolute(), refused("relative"));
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
        .with_context(|| refused("drive"))?;
    let resolved = parent.canonicalize()?;
    ensure!(resolved.is_dir(), refused("file"));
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
    ("gameDir", "Your game folder is not set. Choose it in Settings → Game & Paths: the folder that contains {exe}."),
    ("leonidaExe", "leonida.exe (Mandy core) is not set. Choose it in Settings → Game & Paths."),
    ("dataDir", "The data folder (saves and settings) is not set. Choose it in Settings → Game & Paths."),
    ("cacheDir", "The shader cache folder is not set. Choose it in Settings → Game & Paths."),
];

/// Why a path was not taken, by its name or by what is wrong with it. Translated like [`NOT_SET`].
const REFUSED: &[(&str, &str)] = &[
    ("gameDir", "The game is not in this folder: it has no {exe}."),
    ("gone", "This folder is not there. If it is on another drive, connect that drive first."),
    ("closed", "This folder cannot be read: this account is not allowed to."),
    ("leonidaExe", "This is not Mandy's core: choose leonida.exe."),
    ("shaderReplace", "This folder does not exist."),
    ("mfgUnlocker", "Choose a .dll file."),
    ("relative", "Write the whole path, with its drive."),
    ("drive", "This drive does not exist."),
    ("file", "This is a file, not a folder."),
];

fn refused(why: &str) -> String {
    let text = REFUSED.iter().find(|(name, _)| *name == why).map_or(why, |(_, text)| text);
    text.replace("{exe}", GAME_EXE)
}

/// Why a folder without the game's exe was not taken, by its name in [`REFUSED`]: a drive that is not connected is not a
/// folder without the game in it.
fn no_game_in(dir: &Path) -> &'static str {
    match fs::read_dir(dir) {
        Ok(_) => "gameDir",
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => "closed",
        Err(_) if dir.is_file() => "file",
        Err(_) => "gone",
    }
}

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
            let dir = absolute(path)?;
            ensure!(dir.join(GAME_EXE).is_file(), refused(no_game_in(&dir)));
        }
        "leonidaExe" => {
            ensure!(
                absolute(path)?.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
                refused(key)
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
                refused(key)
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
                refused(key)
            );
        }
        "winePrefix" => {
            if !path.as_os_str().is_empty() {
                writable_dir(path)?;
            }
        }
        "protonPath" => {
            #[cfg(target_os = "linux")]
            crate::linux::validate_runner_path(path)?;
            #[cfg(not(target_os = "linux"))]
            ensure!(path.as_os_str().is_empty() || absolute(path)?.exists(), "Choose an existing path");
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

/// The game's own texture sharpness in settings.ini, which SETTINGS and the game's F1 menu share.
const TEXTURE_SHARPNESS: &str = "texture_sharpness";

/// The launcher had a texture sharpness of its own until 2.2.0 (`launch.textureSharpness`, passed as LEONIDA_MIP_BIAS).
/// What was chosen there goes to the game's setting, unless that one has a choice already. True once this is settled:
/// `saved` (launcher-config.json's bytes) is then written again without it, so it is done once.
fn move_texture_sharpness(saved: &[u8], data_dir: &Path) -> bool {
    let old = serde_json::from_slice::<serde_json::Value>(settings::without_bom(saved)).unwrap_or_default();
    let value = match old.pointer("/launch/textureSharpness").and_then(|value| value.as_str()) {
        Some("auto") => "full",
        Some("auto-soft") => "soft",
        _ => return false,
    };
    give_to_game(data_dir, TEXTURE_SHARPNESS, value)
}

/// The game's own HDR in settings.ini, which SETTINGS and the game's F1 menu share.
const HDR: &str = "hdr";

/// HDR was the launcher's own until 2.2.0 (`launch.hdr`, passed as LEONIDA_HDR, which held F1's row). Turned on there, it
/// goes to the game's setting, as the sharpness above; "off" passed nothing, so there is nothing to say of it. Off in F1,
/// which the launcher's went over: F1's choice stays, the picture changes, and the window says it.
fn move_hdr(saved: &[u8], config: &mut Config) -> bool {
    let old = serde_json::from_slice::<serde_json::Value>(settings::without_bom(saved)).unwrap_or_default();
    let on = old.pointer("/launch/hdr").and_then(|value| value.as_str()) == Some("on");
    let data = &config.paths.data_dir;
    if !on || !give_to_game(data, HDR, "on") {
        return false;
    }
    config.hdr_left_off = settings::load(data).is_ok_and(|now| now.get(HDR).is_some_and(|hdr| hdr == "off"));
    true
}

/// Writes `key` in settings.ini unless it has a choice there already; false where it could not be settled.
fn give_to_game(data_dir: &Path, key: &str, value: &str) -> bool {
    !data_dir.as_os_str().is_empty()
        && settings::load(data_dir).is_ok_and(|now| {
            now.contains_key(key)
                || settings::save(data_dir, &settings::Values::from([(key.to_owned(), value.to_owned())])).is_ok()
        })
}

/// "Skip intro movies" was the launcher's own until 2.2.0 (`launch.skipIntro`). Turned on there, it goes to the option the
/// game has for it, unless that one has a choice already. True once this is settled, as for the sharpness above.
fn move_skip_intro(saved: &[u8], data_dir: &Path) -> bool {
    let old = serde_json::from_slice::<serde_json::Value>(settings::without_bom(saved)).unwrap_or_default();
    let on = old.pointer("/launch/skipIntro").and_then(|value| value.as_bool()) == Some(true);
    if !on || data_dir.as_os_str().is_empty() {
        return false;
    }
    let choice = settings::Values::from([(settings::SKIP_INTRO.into(), "1".into())]);
    settings::load_menu(data_dir).contains_key(settings::SKIP_INTRO) || settings::save_menu(data_dir, &choice).is_ok()
}

/// Whether `file` is this launcher's own exe (Mandy.exe): it must never be taken for the game's runtime, which
/// it would start again and again.
fn is_this_launcher(file: &std::path::Path) -> bool {
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).ok();
    std::env::current_exe().ok().and_then(|me| canon(&me)).is_some_and(|me| canon(file) == Some(me))
}

/// The first `leonida.exe` of `dirs`, or of the `bin` in them: the game's runtime. The launcher is Mandy.exe, never taken
/// for it.
fn leonida_exe_in<'a>(dirs: impl Iterator<Item = &'a Path>) -> PathBuf {
    dirs.filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| [dir.join("leonida.exe"), dir.join("bin").join("leonida.exe")])
        .find(|file| file.is_file() && !is_this_launcher(file))
        .unwrap_or_default()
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
    /// When to stop looking further.
    pub until: Option<Instant>,
    /// Whether a folder is on a drive the game is too slow from ([`is_on_a_slow_drive`]).
    pub slow: fn(&Path) -> bool,
}

/// On a hard disk or at a USB port (`drive.rs`). A drive that does not say what it is counts as fast.
fn is_on_a_slow_drive(dir: &Path) -> bool {
    use crate::drive::Kind;
    matches!(crate::drive::kind(dir), Some(Kind::HardDisk | Kind::Usb))
}

impl GameSearch<'static> {
    /// This PC's: the environment, the launcher's folders and the usual places a copy is kept, on every drive.
    pub fn of_this_pc() -> Self {
        Self { roots: if cfg!(test) { Vec::new() } else { search_roots() }, ..Self::beside_the_launcher() }
    }

    /// The environment and the launcher's own folders: a few files to look at, before the window is there. In the tests,
    /// nothing of the PC they run on (a game copied there must not change what they check).
    pub fn beside_the_launcher() -> Self {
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
            until: None,
            slow: is_on_a_slow_drive,
        };
        if cfg!(test) {
            search.env_dir = None;
            search.skip_check = false;
            search.slow = |_| false;
            return search;
        }
        let beside = env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_owned));
        search.nearby = [env::current_dir().ok(), beside.clone(), beside.as_deref().and_then(Path::parent).map(Path::to_owned)]
            .into_iter()
            .flatten()
            .collect();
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
    /// places; [`Self::whole`]); without one, the first folder holding the game's exe; `None` when no folder has the exe.
    pub fn find(&self) -> Option<PathBuf> {
        let mut first_exe = None;
        let whole = self.whole(|dir| {
            first_exe.get_or_insert_with(|| dir.to_owned());
        });
        whole.or(first_exe)
    }

    /// The first folder with the whole game ([`Self::whole`]), or `None`.
    pub fn find_complete(&self) -> Option<PathBuf> {
        self.whole(|_| ())
    }

    /// The first folder with the whole game on a fast drive; where the look ends without one, the first on a slow drive. (A
    /// player with the game on the PC's SSD and a copy on a drive at a USB port was given the copy, and played with blurred
    /// textures.) `has_exe` is told each folder with the game's exe.
    fn whole(&self, mut has_exe: impl FnMut(&Path)) -> Option<PathBuf> {
        let mut slow = None;
        let fast = self.walk(|dir| {
            if !Self::has_exe(dir) {
                return false;
            }
            has_exe(dir);
            if !self.is_complete(dir) {
                return false;
            }
            let fast = !(self.slow)(dir);
            if !fast {
                slow.get_or_insert_with(|| dir.to_owned());
            }
            fast
        });
        fast.or(slow)
    }

    /// The folder with the whole game near `dir`, chosen by the player and without the game in it: one of the three above
    /// it (they went a folder too far in), one inside it (they stopped too early), or one beside it. `None` too where
    /// `dir` has the game, even one that differs a little: that is the player's to choose.
    pub fn near(&self, dir: &Path) -> Option<PathBuf> {
        const BESIDE: usize = 2000;
        let has_game = Self::has_exe(dir)
            && (self.skip_check || !crate::diagnostics::not_the_game(&crate::diagnostics::size_problems(dir, self.files)));
        if self.env_dir.is_some() || !dir.is_absolute() || !dir.is_dir() || has_game {
            return None;
        }
        let look = |nearby: Vec<PathBuf>, roots: Vec<PathBuf>| {
            GameSearch { files: self.files, env_dir: None, skip_check: self.skip_check, nearby, roots, until: self.until, slow: |_| false }
                .find_complete()
        };
        let beside = || {
            let folders = fs::read_dir(dir.parent()?).ok()?.flatten().take(BESIDE).map(|entry| entry.path());
            let mut folders: Vec<PathBuf> = folders.filter(|path| path != dir && path.is_dir()).collect();
            folders.sort();
            look(folders, Vec::new())
        };
        look(dir.ancestors().skip(1).take(3).map(Path::to_owned).collect(), vec![dir.to_owned()]).or_else(beside)
    }

    /// The first folder `wanted` accepts: the launcher's folders, then all the roots together, breadth first a few levels
    /// down, skipping Windows' own folders: a slow drive does not keep the first levels of the next one waiting. Bounded
    /// in depth, in folders looked at and in time (`until`).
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
        let mut seen = std::collections::HashSet::new();
        let mut queue: std::collections::VecDeque<_> = self.roots.iter().map(|root| (root.clone(), 0usize)).collect();
        while let Some((dir, depth)) = queue.pop_front() {
            if seen.len() >= MAX_FOLDERS || self.until.is_some_and(|until| Instant::now() >= until) {
                break;
            }
            // (A drive's Games is a root, and in its drive.)
            if !seen.insert(dir.clone()) {
                continue;
            }
            if wanted(&dir) {
                return Some(dir);
            }
            if depth >= DEPTH {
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
        None
    }
}

/// The usual places a copy of the game is kept: the user's Documents, Desktop, Downloads and Games folders, and the
/// root, Games, XboxGames and Program Files folders of every drive.
#[cfg(windows)]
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

#[cfg(not(windows))]
fn search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        for sub in ["Games", "Downloads", "Documents", "Desktop", "XboxGames"] {
            roots.push(home.join(sub));
        }
    }
    if let Ok(entries) = fs::read_dir("/mnt") {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                roots.push(entry.path());
            }
        }
    }
    if let Some(user) = env::var_os("USER").and_then(|u| u.into_string().ok()) {
        for media_base in ["/run/media", "/media"] {
            let user_media = PathBuf::from(media_base).join(&user);
            if let Ok(entries) = fs::read_dir(&user_media) {
                for entry in entries.flatten() {
                    if entry.path().is_dir() {
                        roots.push(entry.path());
                    }
                }
            }
        }
    }
    // Drives mounted anywhere else (`/data`), each once.
    #[cfg(not(windows))]
    for drive in crate::host::other_drives() {
        if !roots.contains(&drive) {
            roots.push(drive);
        }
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
        assert!(!older.count_said, "told once that they are counted");
        let files: Vec<crate::diagnostics::ManifestFile> = Vec::new();
        let search = GameSearch { files: &files, env_dir: None, skip_check: false, nearby: Vec::new(), roots: Vec::new(), until: None, slow: |_| false };
        let first = Config::initial_with(dir.path(), &search, None);
        assert_eq!(first.news_seen, crate::updater::CURRENT_VERSION);
        assert!(first.count_plays && !first.count_said);
        // Kept as they are.
        let mut changed = older;
        changed.count_plays = false;
        changed.count_said = true;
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

    /// The launcher's own texture sharpness (until 2.2.0) goes to the game's setting of that name, once and never over
    /// a choice made there; any other value of it is dropped, and the rest of the config is read as it is.
    #[test]
    fn the_launchers_own_texture_sharpness_goes_to_the_games_setting_once() {
        for (old, before, after) in [
            ("auto", None, Some("full")),
            ("auto-soft", None, Some("soft")),
            ("auto", Some("texture_sharpness = off\r\n"), Some("off")),
            ("auto", Some("texture_sharpness = default\r\n"), Some("full")),
            ("auto", Some("upscaler = fsr\r\n"), Some("full")),
            ("default", None, None),
            ("-1.5", None, None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            let file = dir.path().join("launcher-config.json");
            let ini = settings::path(&data);
            fs::create_dir_all(ini.parent().unwrap()).unwrap();
            if let Some(text) = before {
                fs::write(&ini, text).unwrap();
            }
            let saved = serde_json::json!({
                "paths": { "dataDir": &data },
                "launch": { "console": "series-x", "textureSharpness": old },
            });
            fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
            let sharpness = || settings::load(&data).unwrap().get(TEXTURE_SHARPNESS).cloned();

            let config = Config::load(dir.path()).unwrap();
            assert_eq!(config.launch.console, "series-x");
            assert_eq!(sharpness().as_deref(), after, "{old} over {before:?}");
            if before == Some("upscaler = fsr\r\n") {
                assert_eq!(settings::load(&data).unwrap()["upscaler"], "fsr");
            }

            // Back at its default in the game: the launcher's old choice does not come again.
            if after.is_some() {
                let default = settings::Values::from([(TEXTURE_SHARPNESS.into(), DEFAULT.into())]);
                settings::save(&data, &default).unwrap();
                Config::load(dir.path()).unwrap();
                assert_eq!(sharpness(), None, "{old}");
            }
            config.save(dir.path()).unwrap();
            assert!(!fs::read_to_string(&file).unwrap().contains("textureSharpness"));
        }
    }

    /// "Skip intro movies" turned on in the launcher until 2.2.0 goes to the game's option once, never over a choice made
    /// in F1; the file's other lines stay. Turned off afterwards, it does not come back.
    #[test]
    fn the_launchers_own_skip_intro_goes_to_the_games_option_once() {
        for (old, before, after) in [
            (true, None, Some("1")),
            (true, Some("see = 30\n"), Some("1")),
            (true, Some("skip_intro = 0\n"), Some("0")),
            (false, None, None),
            (false, Some("skip_intro = 1\n"), Some("1")),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            let menu = settings::menu_path(&data);
            fs::create_dir_all(menu.parent().unwrap()).unwrap();
            if let Some(text) = before {
                fs::write(&menu, text).unwrap();
            }
            let launch = serde_json::json!({ "console": "series-x", "skipIntro": old });
            let saved = serde_json::json!({ "paths": { "dataDir": &data }, "launch": launch });
            let file = dir.path().join("launcher-config.json");
            fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
            let choice = || settings::load_menu(&data).get(settings::SKIP_INTRO).cloned();

            let config = Config::load(dir.path()).unwrap();
            assert_eq!(config.launch.console, "series-x");
            assert_eq!(choice().as_deref(), after, "{old} over {before:?}");
            if before == Some("see = 30\n") {
                assert_eq!(fs::read_to_string(&menu).unwrap(), "see = 30\nskip_intro = 1\n");
            }
            config.save(dir.path()).unwrap();
            assert!(!fs::read_to_string(&file).unwrap().contains("skipIntro"));
            settings::save_menu(&data, &settings::Values::from([(settings::SKIP_INTRO.into(), DEFAULT.into())])).unwrap();
            Config::load(dir.path()).unwrap();
            assert_eq!(choice(), None, "{old}");
        }
    }

    /// The launcher's own HDR (until 2.2.0), turned on, goes to the game's setting of that name once, never over a choice
    /// made in F1; "off" and the "Game default" of before 2.1.0 passed nothing and leave F1's choice as it is.
    #[test]
    fn the_launchers_own_hdr_goes_to_the_games_setting_once() {
        for (old, before, after) in [
            ("on", None, Some("on")),
            ("on", Some("hdr = off\r\n"), Some("off")),
            ("on", Some("hdr = default\r\n"), Some("on")),
            ("off", None, None),
            ("off", Some("hdr = on\r\n"), Some("on")),
            ("default", None, None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            let file = dir.path().join("launcher-config.json");
            let ini = settings::path(&data);
            fs::create_dir_all(ini.parent().unwrap()).unwrap();
            if let Some(text) = before {
                fs::write(&ini, text).unwrap();
            }
            let launch = serde_json::json!({ "console": "series-x", "hdr": old });
            let saved = serde_json::json!({ "paths": { "dataDir": &data }, "launch": launch });
            fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
            let hdr = || settings::load(&data).unwrap().get(HDR).cloned();

            let config = Config::load(dir.path()).unwrap();
            assert_eq!(config.launch.console, "series-x");
            assert_eq!(hdr().as_deref(), after, "{old} over {before:?}");
            // Said, at every start until the notice is closed, only where it was on and no longer is.
            let left_off = old == "on" && after == Some("off");
            assert_eq!(config.hdr_left_off, left_off, "{old} over {before:?}");
            assert_eq!(Config::load(dir.path()).unwrap().hdr_left_off, left_off);
            let config = Config { hdr_left_off: false, ..config };
            config.save(dir.path()).unwrap();
            assert!(!fs::read_to_string(&file).unwrap().contains("hdr"));
            // Turned off afterwards, it does not come back.
            settings::save(&data, &settings::Values::from([(HDR.into(), DEFAULT.into())])).unwrap();
            Config::load(dir.path()).unwrap();
            assert_eq!(hdr(), None, "{old}");
        }
    }

    /// Without a data folder there is nowhere to put it: the config loads all the same.
    #[test]
    fn an_old_texture_sharpness_without_a_data_folder_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("launcher-config.json"), r#"{"launch": {"textureSharpness": "auto"}, "language": "fr"}"#).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap().language, "fr");
    }

    /// The options that did nothing in the game (2.1.0) are gone: a config that has them loads, with its other values,
    /// and is saved back without them; a count of recording threads the game does not take comes to the nearest.
    #[test]
    fn an_older_config_with_the_dead_options_loads_and_drops_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launcher-config.json");
        let dead = r#""ultimateEdition": true, "viceCityPack": true, "dlssInt8": "m-int8", "rt": "off", "mipBias": -0.5, "ultrawide": true"#;
        for (saved, workers) in [(12, 8), (3, 5), (6, 6)] {
            let launch = format!(r#"{{"launch": {{"console": "series-x", "subrenderWorkers": {saved}, {dead}}}}}"#);
            fs::write(&path, launch).unwrap();
            let config = Config::load(dir.path()).unwrap();
            assert_eq!(config.launch.console, "series-x");
            assert_eq!(config.launch.subrender_workers, workers, "{saved}");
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
    fn display_mode_reads_as_the_games_default_when_missing_and_validates_its_choices() {
        // A config saved before the row existed.
        let mut config: Config =
            serde_json::from_str(r#"{"launch": {"console": "series-x"}}"#).unwrap();
        assert_eq!(config.launch.display_mode, "default");
        let json = serde_json::to_value(&config.launch).unwrap();
        assert_eq!(json["displayMode"], "default");
        for mode in ["default", "borderless", "windowed"] {
            config.launch.display_mode = mode.into();
            config.validate().unwrap();
        }
        config.launch.display_mode = "fullscreen".into();
        assert_eq!(config.validate().unwrap_err().to_string(), "Choose a display mode");
    }

    /// The first start takes the console profile from the card's memory (Series X from 11 GB, Series S below it or
    /// when the memory is unknown); a saved config keeps the player's choice whatever the card.
    #[test]
    fn the_first_config_takes_its_console_from_the_video_memory_and_a_saved_one_keeps_its_own() {
        let gib = |gb: u64| Some((gb << 30) as usize);
        let files: Vec<crate::diagnostics::ManifestFile> = Vec::new();
        let search = GameSearch { files: &files, env_dir: None, skip_check: false, nearby: Vec::new(), roots: Vec::new(), until: None, slow: |_| false };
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
            "Your game folder is not set. Choose it in Settings → Game & Paths: the folder that contains game_scarlett_master.exe."
        );
        for (key, name) in [("leonidaExe", "leonida.exe"), ("dataDir", "data folder"), ("cacheDir", "shader cache folder")] {
            let text = said(key, "");
            assert!(text.contains(name), "{text}");
            assert!(text.contains("is not set. Choose it in Settings → Game & Paths"), "{text}");
        }
        // A relative one keeps its own words, and an optional one may stay empty.
        for key in ["gameDir", "leonidaExe", "dataDir", "cacheDir"] {
            assert_eq!(said(key, "game"), "Write the whole path, with its drive.", "{key}");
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
        // (Nothing is asked on a Mac.)
        assert_eq!(config.shortcuts_asked, cfg!(target_os = "macos"));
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
    /// A data folder that is left is kept, once, the last one first, whatever the window sends back; the one in use is
    /// not among them, and the list has an end.
    #[test]
    fn a_data_folder_left_is_kept_among_those_used_before() {
        let with = |data: &str, used: &[&str]| Config {
            paths: Paths { data_dir: data.into(), ..Paths::default() },
            data_dirs_used: used.iter().map(PathBuf::from).collect(),
            ..Config::default()
        };
        let used = |config: &Config| config.data_dirs_used.iter().map(|d| d.display().to_string()).collect::<Vec<_>>();
        let mut next = with(r"D:\b", &[]);
        next.keep_folders(&with(r"D:\a", &[]));
        assert_eq!(used(&next), [r"D:\a"]);
        // Saved again as it is, by a window that does not send the list back.
        let mut again = with(r"D:\b", &[]);
        again.keep_folders(&next);
        assert_eq!(used(&again), [r"D:\a"]);
        // Back to the first one, whose name is written another way.
        let mut back = with(r"d:\A", &[r"D:\a"]);
        back.keep_folders(&again);
        assert_eq!(used(&back), [r"D:\b"]);
        // A first config, without a folder yet.
        let mut first = with(r"D:\a", &[]);
        first.keep_folders(&Config::default());
        assert!(first.data_dirs_used.is_empty());
        assert!(!serde_json::to_string(&first).unwrap().contains("dataDirsUsed"));

        let mut config = with(r"D:\0", &[]);
        for n in 1..30 {
            let saved = std::mem::replace(&mut config, with(&format!(r"D:\{n}"), &[]));
            config.keep_folders(&saved);
        }
        assert_eq!((config.data_dirs_used.len(), used(&config)[0].as_str()), (10, r"D:\28"));
        let read: Config = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(read, config);
    }

    /// The first steps are for a first config alone, until their Continue: a player who updates does not see them, whatever
    /// the older launcher asked or not.
    #[test]
    fn the_first_steps_are_shown_once_and_to_a_new_player_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        assert!(config.first_steps);
        for older in [r#"{"launch": {"console": "series-x"}}"#, r#"{"shortcutsAsked": true, "savesOffered": true}"#] {
            assert!(!serde_json::from_str::<Config>(older).unwrap().first_steps, "{older}");
        }
        // Kept while they are not gone through: the install box starts Mandy again before them.
        config.save(dir.path()).unwrap();
        assert!(Config::load(dir.path()).unwrap().first_steps);
        config.first_steps = false;
        config.save(dir.path()).unwrap();
        assert!(!fs::read_to_string(dir.path().join("launcher-config.json")).unwrap().contains("firstSteps"));
        assert!(!Config::load(dir.path()).unwrap().first_steps);
    }

    /// A folder that holds no game names what is wrong with it, not the exe it lacks alone.
    #[test]
    fn a_folder_that_is_not_there_is_not_one_without_the_game() {
        let dir = tempfile::tempdir().unwrap();
        let said = |path: &Path| validate_path("gameDir", path).unwrap_err().to_string();
        assert_eq!(said(dir.path()), refused("gameDir"));
        assert_eq!(said(&dir.path().join("unplugged").join("Xbox")), refused("gone"));
        let file = dir.path().join("game.zip");
        fs::write(&file, b"zip").unwrap();
        assert_eq!(said(&file), refused("file"));
        write_game(dir.path(), &game_files(), false);
        validate_path("gameDir", dir.path()).unwrap();
    }

    #[test]
    fn the_whole_game_is_found_near_the_folder_chosen() {
        let temp = tempfile::tempdir().unwrap();
        let files = game_files();
        let games = temp.path().join("games");
        let whole = games.join("copy").join("The game");
        write_game(&whole, &files, true);
        let search = GameSearch { files: &files, env_dir: None, skip_check: false, nearby: Vec::new(), roots: Vec::new(), until: None, slow: |_| false };
        let beside = whole.with_file_name("Mandy");
        fs::create_dir_all(&beside).unwrap();
        // A folder too far in, too far out, and the one beside it.
        for wrong in [whole.join("data"), whole.join("data").join("ttdb").join("graphics"), games.clone(), beside.clone()] {
            assert_eq!(search.near(&wrong).as_deref(), Some(&*whole), "{}", wrong.display());
        }
        // The exe alone is no game either.
        write_game(&beside, &files, false);
        assert_eq!(search.near(&beside).as_deref(), Some(&*whole));

        // A folder with the game is the player's choice, even one with a file of another size; one that is not there is
        // refused for that.
        assert_eq!(search.near(&whole), None);
        let other = games.join("other packaging");
        write_game(&other, &files, true);
        fs::write(other.join("data/ttdb/graphics/a.ttpf"), b"longer").unwrap();
        assert_eq!(search.near(&other), None);
        assert_eq!(search.near(&games.join("copy").join("not there")), None);
        assert_eq!(search.near(Path::new("games")), None);
        // Nothing incomplete is offered, and nothing at all where the folder is pinned.
        let far = temp.path().join("far").join("a").join("b").join("c").join("d");
        fs::create_dir_all(&far).unwrap();
        assert_eq!(search.near(&far), None);
        assert_eq!(GameSearch { env_dir: Some(games.clone()), ..search }.near(&beside), None);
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
            until: None,
            slow: |_| false,
        }
    }

    /// The same game twice: on a drive that is too slow for it, found first, and deeper on a fast one.
    #[test]
    fn the_game_on_a_fast_drive_is_taken_before_a_copy_on_a_slow_one() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let (usb, inside) = (root.path().join("usb"), root.path().join("inside"));
        let (copy, game) = (usb.join("TheGame"), inside.join("Games").join("Xbox").join("TheGame"));
        write_game(&copy, &files, true);
        write_game(&game, &files, true);
        let slow = |dir: &Path| dir.components().any(|part| part.as_os_str() == "usb");
        let search = GameSearch { slow, ..search_in(&files, &[], &[&usb, &inside]) };
        assert_eq!((search.find(), search.find_complete()), (Some(game.clone()), Some(game.clone())));
        // With none of it known to be slow: the first one, as ever.
        assert_eq!(search_in(&files, &[], &[&usb, &inside]).find(), Some(copy.clone()));
        // The fast drive has only a part of it, or nothing: the slow one's is the game's folder all the same.
        fs::write(game.join("appdata0.rpf"), b"1").unwrap();
        assert_eq!((search.find(), search.find_complete()), (Some(copy.clone()), Some(copy.clone())));
        fs::remove_dir_all(&inside).unwrap();
        assert_eq!(search.find(), Some(copy));
    }

    /// Mandy started from Downloads, which holds a lone copy of the game's exe: the whole game found elsewhere is the
    /// game's folder, not Downloads (2.0.0 took Downloads, and PC Setup read 1 of 109 files).
    #[test]
    fn a_lone_exe_beside_the_launcher_loses_to_the_whole_game_elsewhere() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let downloads = root.path().join("Downloads");
        let documents = root.path().join("Documents");
        let game = documents.join("Xbox").join("TheGame");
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
        let other = root.path().join("Games").join("TheGame");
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

    /// The look at the drives, after the window: the game's folder for a config without one, with the leonida.exe and,
    /// on a first start only, the data folder it holds; nothing once the whole game is known.
    #[test]
    fn the_longer_look_gives_the_paths_that_change() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let (base, game) = (root.path().join("base"), root.path().join("Games").join("TheGame"));
        write_game(&game, &files, true);
        fs::create_dir_all(game.join("bin")).unwrap();
        fs::write(game.join("bin/leonida.exe"), "x").unwrap();
        fs::create_dir_all(game.join("data").join(TITLE_ID)).unwrap();
        let near = search_in(&files, &[], &[]);
        let far = search_in(&files, &[], &[&root.path().join("Games")]);
        let first = Config::initial_with(&base, &near, None);
        assert_eq!(first.paths.game_dir, PathBuf::new());
        assert!(first.found_game_with(&base, &near).is_none());
        let found = first.found_game_with(&base, &far).unwrap();
        assert_eq!(found.game_dir, game);
        assert_eq!(found.leonida_exe, game.join("bin/leonida.exe"));
        // The very paths a first start found when it looked everywhere at once.
        assert_eq!(found, Config::initial_with(&base, &far, None).paths);
        assert_eq!(found.data_dir, game.join("data"));
        // Saved once: the data folder is the player's, whatever the game's folder holds.
        first.save(&base).unwrap();
        assert_eq!(first.found_game_with(&base, &far).unwrap().data_dir, first.paths.data_dir);
        let known = Config { paths: found, ..first.clone() };
        assert!(known.found_game_with(&base, &far).is_none());
        // Pinned by LEONIDA_GAME_DIR; out of time.
        assert!(first.found_game_with(&base, &GameSearch { env_dir: Some(base.clone()), ..search_in(&files, &[], &[&game]) }).is_none());
        let late = GameSearch { until: Some(Instant::now()), ..search_in(&files, &[], &[&game]) };
        assert!(first.found_game_with(&base, &late).is_none());
    }

    /// The first levels of every root come before the depths of the first one.
    #[test]
    fn a_deep_drive_does_not_keep_the_next_one_waiting() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let (deep, near) = (root.path().join("c/a/b/TheGame"), root.path().join("d/TheGame"));
        write_game(&deep, &files, true);
        write_game(&near, &files, true);
        let search = search_in(&files, &[], &[&root.path().join("c"), &root.path().join("d")]);
        assert_eq!(search.find(), Some(near));
    }

    /// A config 2.0.0 saved with the lone exe's folder: replaced (and saved) by the folder with the whole game. Not
    /// while LEONIDA_GAME_DIR is set or the size check is turned off, and not when no whole game is found.
    #[test]
    fn a_saved_incomplete_game_folder_is_replaced_by_the_whole_game() {
        let root = tempfile::tempdir().unwrap();
        let files = game_files();
        let downloads = root.path().join("Downloads");
        let documents = root.path().join("Documents");
        let game = documents.join("Xbox").join("TheGame");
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
        let picked = root.path().join("Elsewhere").join("TheGame");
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
