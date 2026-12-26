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
/// In front of its one line that says why the game did not begin with it, and the code it ends with then (`native/apps/game/src/play.rs`).
const WHY: &str = "native: not here: ";
const CANNOT: i32 = 77;

/// The folder of the title's saves, under the data folder.
const TITLE: &str = "7952987A";

/// What the other engine is told by names of its own, from what this one was told.
const TOLD: [(&str, &str); 3] = [
    ("LEONIDA_DLSS_PATH", "LEONIDA_NATIVE_DLSS_PATH"),
    ("LEONIDA_FSR_PATH", "LEONIDA_NATIVE_FSR_PATH"),
    ("LEONIDA_SUBRENDER_WORKERS", "LEONIDA_NATIVE_SUBRENDER_WORKERS"),
];

/// Plays the game with the other engine if the player asked for it: what the process is to end with then. `None`: this engine goes on, and where the
/// other one was asked for, one line says why.
pub(crate) fn play(exe: &Path, series_s: Option<bool>) -> Option<i32> {
    if !leonida_core::switch::on(SWITCH) {
        return None;
    }
    match run(exe, series_s) {
        Ok(code) => Some(code),
        Err(why) => {
            println!("native engine  not used: {why}. The usual engine starts ({SWITCH})");
            None
        }
    }
}

fn run(exe: &Path, series_s: Option<bool>) -> Result<i32, String> {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())).ok_or("this program does not know where it is")?;
    let folder = std::env::var_os(FOLDER).filter(|v| !v.is_empty()).map_or_else(|| beside.join("native"), PathBuf::from);
    let program = folder.join(PROGRAM);
    if !program.is_file() {
        return Err(format!("{} is not there", program.display()));
    }
    let config = Config::load().map_err(|e| format!("{e:#}"))?;
    let mut other = Command::new(&program);
    other
        .arg("play")
        .arg(exe)
        .env("LEONIDA_NATIVE_CACHE_DIR", config.cache_dir.join("native"))
        .env("LEONIDA_NATIVE_DATA_DIR", &config.data_dir)
        .envs(told(|name| std::env::var(name).ok()));
    if let Some(series_s) = series_s {
        other.env("LEONIDA_NATIVE_CONSOLE", if series_s { "series-s" } else { "series-x" });
    }
    // (It runs from the cache, where nothing of NVIDIA's or AMD's lies beside it.)
    for (ours, theirs, name) in [("LEONIDA_DLSS_PATH", "LEONIDA_NATIVE_DLSS_PATH", "dlss"), ("LEONIDA_FSR_PATH", "LEONIDA_NATIVE_FSR_PATH", "fsr")] {
        let folder = beside.join(name);
        if std::env::var_os(ours).is_none() && folder.is_dir() {
            other.env(theirs, folder);
        }
    }
    println!("native engine  asked for ({SWITCH}=1)");
    let mut child = other.stdin(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(|e| format!("{}: {e}", program.display()))?;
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
    outcome(ended.code(), why)
}

/// The variables of [`TOLD`] that are set.
fn told(of: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    TOLD.iter().filter_map(|&(ours, theirs)| Some((theirs, of(ours).filter(|v| !v.trim().is_empty())?))).collect()
}

/// 0 and 1 are the ends of a game that was played. Anything else came before it: a driver may end that program where it is only asked something.
fn outcome(code: Option<i32>, why: Option<String>) -> Result<i32, String> {
    match code {
        Some(code @ (0 | 1)) if why.is_none() => Ok(code),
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
    fn what_was_told_this_engine_is_told_the_other_by_its_names() {
        let told = told(|name| match name {
            "LEONIDA_DLSS_PATH" => Some(r"D:\dlss".into()),
            "LEONIDA_FSR_PATH" => Some(" ".into()),
            _ => None,
        });
        assert_eq!(told, [("LEONIDA_NATIVE_DLSS_PATH", r"D:\dlss".to_owned())]);
    }

    #[test]
    fn the_other_engine_is_off_by_itself() {
        // (No test sets the switch.)
        assert!(std::env::var_os(SWITCH).is_some() || play(Path::new("no game here"), None).is_none());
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
