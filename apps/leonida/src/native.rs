//! `LEONIDA_NATIVE=1`: the second engine (`native/`, docs/native-engine.md) plays, and this one stays the player's if anything is missing for it.
//!
//! That engine is a set of programs of its own, in `native\` beside `leonida.exe`: all this module knows of it is one program to run, what that
//! prints, and what it ends with. Off by default, and nothing of it is looked at then.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use leonida_core::Config;

const SWITCH: &str = "LEONIDA_NATIVE";
/// Another folder with that engine, for whoever builds it.
const FOLDER: &str = "LEONIDA_NATIVE_FOLDER";
const PROGRAM: &str = "leonida-native.exe";
/// The game itself, which [`PROGRAM`] makes and runs (`native/apps/game/src/play.rs`): called as this program is, so that whoever knows the game by its
/// name (a tool that measures, the driver) knows it with either engine.
#[cfg_attr(not(windows), allow(dead_code))]
const GAME: &str = "leonida.exe";
/// In front of its one line that says why the game did not begin with it, and the code it ends with then (`native/apps/game/src/play.rs`).
const WHY: &str = "native: not here: ";
const CANNOT: i32 = 77;
/// The words of [`PROGRAM`]: the game is played, or all that it needs before that is made and nothing more.
const PLAY: &str = "play";
const PREPARE: &str = "prepare";
/// What the other program ends with when something is left to prepare (`leonida_native_pc::render::NOT_WHOLE`).
const NOT_WHOLE: i32 = 75;

/// The folder of the title's saves, under the data folder.
const TITLE: &str = "7952987A";

/// What the other engine is told by names of its own, from what this one was told.
const TOLD: [(&str, &str); 20] = [
    ("LEONIDA_DLSS_PATH", "LEONIDA_NATIVE_DLSS_PATH"),
    ("LEONIDA_FSR_PATH", "LEONIDA_NATIVE_FSR_PATH"),
    ("LEONIDA_STREAMLINE_DIR", "LEONIDA_NATIVE_STREAMLINE_DIR"),
    ("LEONIDA_SUBRENDER_WORKERS", "LEONIDA_NATIVE_SUBRENDER_WORKERS"),
    ("LEONIDA_DSTORAGE_CACHE_GB", "LEONIDA_NATIVE_DSTORAGE_CACHE_GB"),
    ("LEONIDA_CONTROLS_INI", "LEONIDA_NATIVE_CONTROLS_INI"),
    // Options of the settings file: a variable goes over it in this engine, and so it does in the other. (The file itself is read there:
    // `native/crates/leonida-native-pc/src/settings/carried.rs`.)
    ("LEONIDA_RESOLUTION", "LEONIDA_NATIVE_RESOLUTION"),
    ("LEONIDA_DISPLAY_MODE", "LEONIDA_NATIVE_DISPLAY_MODE"),
    ("LEONIDA_VSYNC", "LEONIDA_NATIVE_NO_TEARING"),
    ("LEONIDA_FRAME_RATE", "LEONIDA_NATIVE_FRAME_RATE"),
    ("LEONIDA_UPSCALER", "LEONIDA_NATIVE_UPSCALER"),
    ("LEONIDA_UPSCALER_SCALE", "LEONIDA_NATIVE_UPSCALER_SCALE"),
    ("LEONIDA_DLSS_PRESET", "LEONIDA_NATIVE_DLSS_PRESET"),
    ("LEONIDA_FRAME_GENERATION", "LEONIDA_NATIVE_FRAME_GENERATION"),
    ("LEONIDA_FRAME_GENERATOR", "LEONIDA_NATIVE_FRAME_GENERATOR"),
    ("LEONIDA_FG_BACKEND", "LEONIDA_NATIVE_FG_BACKEND"),
    ("LEONIDA_FG_FRAME_CAP", "LEONIDA_NATIVE_FG_FRAME_CAP"),
    ("LEONIDA_DLSS_RR", "LEONIDA_NATIVE_RR"),
    ("LEONIDA_RT", "LEONIDA_NATIVE_RAY_TRACING"),
    ("LEONIDA_DLSS_RR_PRESET", "LEONIDA_NATIVE_RR_PRESET"),
];

/// How the game is to start, as this program was told on its command line.
pub(crate) struct Asked<'a> {
    pub(crate) series_s: Option<bool>,
    /// MB of the card's memory, for what is streamed and in all.
    pub(crate) stream_budget: Option<u64>,
    pub(crate) card_budget: Option<u64>,
    /// What the title itself is told.
    pub(crate) title_args: &'a [String],
}

/// Plays the game with the other engine if the player asked for it: what the process is to end with then. `None`: this engine goes on, and where the
/// other one was asked for, one line says why.
pub(crate) fn play(exe: &Path, asked: &Asked) -> Option<i32> {
    if !leonida_core::switch::on(SWITCH) {
        return None;
    }
    or_why_not(run(exe, asked, PLAY))
}

/// Makes what the other engine needs before a game (its programs and pipelines) if the player asked for it, and starts no game. `None`: the player
/// asked for this engine. (Where the other one cannot prepare, nothing is prepared: an hour of this one's
/// pipelines is not what was asked for.)
pub(crate) fn prepare(exe: &Path) -> Option<anyhow::Result<()>> {
    if !leonida_core::switch::on(SWITCH) {
        return None;
    }
    let ended = run(exe, &Asked { series_s: None, stream_budget: None, card_budget: None, title_args: &[] }, PREPARE);
    Some(prepared(ended))
}

/// The launcher shows the player what an error says.
fn prepared(ended: Result<i32, String>) -> anyhow::Result<()> {
    match ended {
        Ok(0) => Ok(()),
        Ok(NOT_WHOLE) => anyhow::bail!("not everything is prepared for Native yet. What is done is kept: Compile only again goes on from there"),
        Ok(code) => anyhow::bail!("Native could not prepare its shaders (code {code:#x}): its log says more"),
        Err(why) => anyhow::bail!("nothing was prepared for Native: {why}"),
    }
}

fn or_why_not(ended: Result<i32, String>) -> Option<i32> {
    ended.inspect_err(|why| println!("native engine  not used: {why}. The usual engine starts ({SWITCH})")).ok()
}

/// This process and those it starts are the usual engine's.
pub(crate) fn not_asked_of(child: &mut Command) {
    child.env_remove(SWITCH);
}

fn run(exe: &Path, asked: &Asked, what: &str) -> Result<i32, String> {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())).ok_or("this program does not know where it is")?;
    let folder = std::env::var_os(FOLDER).filter(|v| !v.is_empty()).map_or_else(|| beside.join("native"), PathBuf::from);
    let program = folder.join(PROGRAM);
    if !program.is_file() {
        return Err(format!("{} is not there", program.display()));
    }
    let config = Config::load().map_err(|e| format!("{e:#}"))?;
    let mut other = Command::new(&program);
    other
        .arg(what)
        .arg(exe)
        .env("LEONIDA_NATIVE_CACHE_DIR", config.cache_dir.join("native"))
        .env("LEONIDA_NATIVE_DATA_DIR", &config.data_dir)
        // (Where the player's mods are looked for: `mod_files.rs`, `crates/leonida-lua`.)
        .env("LEONIDA_PROGRAM_DIR", &beside)
        .envs(told(|name| std::env::var(name).ok()));
    other.envs(as_asked(asked));
    if let Some(display) = leonida_gpu::windowplace::asked_device() {
        other.env("LEONIDA_NATIVE_DISPLAY", display);
    }
    // (The player's keys: the other engine takes them over the first time. It finds those beside the settings by itself.)
    let root = beside.parent().unwrap_or(&beside);
    if std::env::var_os("LEONIDA_CONTROLS_INI").is_none_or(|v| v.is_empty())
        && let Some(controls) = [root.join("controls.ini"), root.join("data").join(TITLE).join("controls.ini"), beside.join("controls.ini")]
            .into_iter()
            .find(|controls| controls.is_file())
    {
        other.env("LEONIDA_NATIVE_CONTROLS_INI", controls);
    }
    // (It runs from the cache, where nothing of NVIDIA's, AMD's or Intel's lies beside it. What it looks for beside this program by itself: Intel's
    // libraries, there or in `xess`, and `dittosr`.)
    other.env("LEONIDA_NATIVE_BESIDE", &beside);
    for (ours, theirs, name) in [
        ("LEONIDA_DLSS_PATH", "LEONIDA_NATIVE_DLSS_PATH", "dlss"),
        ("LEONIDA_FSR_PATH", "LEONIDA_NATIVE_FSR_PATH", "fsr"),
    ] {
        let folder = beside.join(name);
        if std::env::var_os(ours).is_none() && folder.is_dir() {
            other.env(theirs, folder);
        }
    }
    // (An MFG Unlocker of the player's in a folder of ours, known by what its file says it is. `LEONIDA_MFG_UNLOCKER`, which goes over as it is, says
    // whether it is wanted: the other engine settles that with the card.)
    #[cfg(windows)]
    if let Some(found) = &crate::fgtools::found().unlocker {
        other.env("LEONIDA_NATIVE_MFG_UNLOCKER_FOUND", &found.dll);
    }
    // (Microsoft's C++ runtime may lie beside this program alone. Last of all places: whatever Windows itself has comes first.)
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Ok(path) = std::env::join_paths(std::env::split_paths(&path).chain([beside.clone()])) {
        other.env("PATH", path);
    }
    println!("native engine  asked for ({SWITCH}=1)");
    let mut child = start(other.stdin(Stdio::null()).stdout(Stdio::piped())).map_err(|e| format!("{}: {e}", program.display()))?;
    let mut why = None;
    if let Some(says) = child.stdout.take() {
        for line in BufReader::new(says).lines().map_while(Result::ok) {
            match line.strip_prefix(WHY) {
                Some(text) => why = Some(text.trim().to_owned()),
                None => println!("{line}"),
            }
        }
    }
    let ended = child.wait().map_err(|e| format!("{}: {e}", program.display()))?;
    // (A game that begins anew starts the next one before it ends, and that one belongs to nobody any more.)
    while game_runs() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    outcome(ended.code(), why)
}

/// Starts it so that everything it starts ends with this process, however this one ends: the game never goes on with the saves alone.
fn start(program: &mut Command) -> std::io::Result<std::process::Child> {
    #[cfg(windows)]
    return crate::warm::spawn_in_job(program);
    #[cfg(not(windows))]
    program.spawn()
}

fn game_runs() -> bool {
    #[cfg(windows)]
    return crate::warm::runs_in_job(GAME);
    #[cfg(not(windows))]
    false
}

/// What the command line says, in the other engine's words.
fn as_asked(asked: &Asked) -> Vec<(&'static str, String)> {
    let mut told = Vec::new();
    if let Some(series_s) = asked.series_s {
        told.push(("LEONIDA_NATIVE_CONSOLE", if series_s { "series-s" } else { "series-x" }.to_owned()));
    }
    for (name, mb) in [("LEONIDA_NATIVE_STREAM_BUDGET_MB", asked.stream_budget), ("LEONIDA_NATIVE_CARD_BUDGET_MB", asked.card_budget)] {
        told.extend(mb.map(|mb| (name, mb.to_string())));
    }
    if asked.title_args.iter().any(|a| a == "-skipToIIS") {
        told.push(("LEONIDA_NATIVE_SKIP_INTRO", "on".to_owned()));
    }
    told
}

/// The variables of [`TOLD`] that are set.
fn told(of: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    TOLD.iter().filter_map(|&(ours, theirs)| Some((theirs, of(ours).filter(|v| !v.trim().is_empty())?))).collect()
}

/// 0 and 1 are the ends of a game that was played. Anything else came before it: a driver may end that program where it is only asked something.
fn outcome(code: Option<i32>, why: Option<String>) -> Result<i32, String> {
    match code {
        Some(code @ (0 | 1 | NOT_WHOLE)) if why.is_none() => Ok(code),
        Some(CANNOT) | Some(0 | 1) => Err(why.unwrap_or_else(|| "it did not say why".into())),
        Some(code) => Err(why.unwrap_or_else(|| format!("its program ended with {code:#x}"))),
        None => Err(why.unwrap_or_else(|| "its program was ended".into())),
    }
}

/// Holds the file that says somebody plays with these saves, for as long as this process lives. Others of this engine may hold it too, as they always
/// could play side by side; the other engine wants it for itself and does not begin (`native/`'s `system/alone.rs`). An error: that one plays now.
#[cfg(windows)]
pub(crate) fn hold_saves() -> Result<(), String> {
    static HELD: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
    let Ok(config) = Config::load() else { return Ok(()) };
    let Ok(folder) = config.data_subdir(TITLE) else { return Ok(()) };
    if let Some(file) = held(&folder.join("playing"))? {
        let _ = HELD.set(file);
    }
    Ok(())
}

/// The file, open for everybody of this engine. `Ok(None)`: it cannot be had for another reason than a game, which is none not to play.
#[cfg(windows)]
fn held(playing: &Path) -> Result<Option<std::fs::File>, String> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARED: i32 = 32; // ERROR_SHARING_VIOLATION
    const READ_AND_WRITE: u32 = 3;
    match std::fs::File::options().write(true).create(true).truncate(false).share_mode(READ_AND_WRITE).open(playing) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.raw_os_error() == Some(SHARED) => Err("the game is running already, with the native engine: two games would write over each other's saves".into()),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_game_that_was_played_counts() {
        assert_eq!((outcome(Some(0), None), outcome(Some(1), None)), (Ok(0), Ok(1)));
        assert_eq!(outcome(Some(CANNOT), Some("no mesh shaders".into())), Err("no mesh shaders".into()));
        assert!(outcome(Some(CANNOT), None).is_err() && outcome(None, None).is_err());
        assert!(outcome(Some(-1_073_741_819), None).is_err_and(|why| why.contains("0xc0000005")), "a driver that ended it");
    }

    #[test]
    fn a_preparation_says_what_is_left_to_do() {
        let said = |ended| prepared(ended).map_err(|e| e.to_string());
        assert_eq!(said(Ok(0)), Ok(()));
        assert!(said(Ok(NOT_WHOLE)).is_err_and(|e| e.contains("again")));
        assert!(said(Ok(1)).is_err());
        assert_eq!(said(Err("the disk is full".into())), Err("nothing was prepared for Native: the disk is full".into()));
    }

    #[test]
    fn what_was_told_this_engine_is_told_the_other_by_its_names() {
        let told = told(|name| match name {
            "LEONIDA_DLSS_PATH" => Some(r"D:\dlss".into()),
            "LEONIDA_FSR_PATH" => Some(" ".into()),
            "LEONIDA_VSYNC" => Some("1".into()),
            _ => None,
        });
        assert_eq!(told, [("LEONIDA_NATIVE_DLSS_PATH", r"D:\dlss".to_owned()), ("LEONIDA_NATIVE_NO_TEARING", "1".to_owned())]);
    }

    #[test]
    fn the_command_line_is_said_in_its_words() {
        let title_args = ["-skipToIIS".to_owned()];
        let told = as_asked(&Asked { series_s: Some(true), stream_budget: Some(4000), card_budget: None, title_args: &title_args });
        let told: Vec<(&str, &str)> = told.iter().map(|(name, value)| (*name, value.as_str())).collect();
        assert_eq!(told, [("LEONIDA_NATIVE_CONSOLE", "series-s"), ("LEONIDA_NATIVE_STREAM_BUDGET_MB", "4000"), ("LEONIDA_NATIVE_SKIP_INTRO", "on")]);
    }

    #[test]
    fn the_other_engine_is_off_by_itself() {
        // (No test sets the switch.)
        let asked = Asked { series_s: None, stream_budget: None, card_budget: None, title_args: &[] };
        assert!(std::env::var_os(SWITCH).is_some() || play(Path::new("no game here"), &asked).is_none());
        assert!(as_asked(&asked).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn two_of_this_engine_may_play_and_the_other_one_keeps_them_out() {
        use std::os::windows::fs::OpenOptionsExt;
        let at = std::env::temp_dir().join(format!("leonida-native-hold-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let playing = at.join("playing");
        let two = [held(&playing).unwrap(), held(&playing).unwrap()];
        assert!(two.iter().all(Option::is_some));
        let alone = || std::fs::File::options().write(true).create(true).truncate(true).share_mode(0).open(&playing);
        assert!(alone().is_err(), "the other engine waits for both");
        drop(two);
        let other = alone().unwrap();
        assert!(held(&playing).is_err_and(|why| why.contains("running already")));
        drop(other);
        std::fs::remove_dir_all(&at).unwrap();
    }
}
