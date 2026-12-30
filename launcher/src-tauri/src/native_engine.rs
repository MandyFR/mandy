//! The native engine (docs/native-engine.md): the second engine: the window picks it for the cards it is good on, else the player. leonida.exe
//! plays with it when it is told [`SWITCH`], and starts the usual one with a reason when it cannot. Here: whether it is
//! there, what it has made on this PC, and the lines leonida.exe says of it.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde::Serialize;

use crate::{config::Config, process, report_log::time_of, stats::PrepareState};

/// Asks leonida.exe to play with the native engine (`apps/leonida/src/native.rs`).
pub const SWITCH: &str = "LEONIDA_NATIVE";
/// The program its game runs as, two below leonida.exe (`native/apps/game/src/play.rs`, `PROGRAM`).
#[cfg(any(not(windows), test))]
pub const GAME: &str = "leonida-native-game.exe";
/// `LaunchOptions::engine` when PLAY starts it.
pub const NATIVE: &str = "native";
/// Beside leonida.exe, the engine's own programs. The first is the one leonida.exe runs.
pub const FILES: [&str; 4] =
    ["native/leonida-native.exe", "native/leonida_native.dll", "native/make-pack.exe", "native/D3D12/D3D12Core.dll"];
/// Where a release holds [`FILES`]: launchers up to 2.2.1 leave out a folder they do not know, and take this one.
pub const SHIPPED_IN: &str = "scripts";
/// In the cache folder, all it makes there.
pub const FOLDER: &str = "native";
/// Beside the saves, the copies of them it makes before a start (`native/apps/game/src/kept.rs`).
pub const COPIES: &str = "saves-before-native";

// What it asks for before it makes something (`native/apps/game/src/play.rs`, `ROOM`), and what is left alone.
const PACK: u64 = 2 << 30;
const PIPELINES: u64 = 7 << 30;
pub const SPARE: u64 = 2 << 30;

/// What the window shows of it.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeEngine {
    /// Its programs lie beside leonida.exe, on a system that runs them: it can be chosen.
    there: bool,
    /// The last update went on without them, for one could not be written: an antivirus, as a rule (`updater::LEFT_OUT`).
    left_out: bool,
    /// It was here, and its program is not any more: an antivirus takes files later, too.
    gone: bool,
    /// A newer one could not be put in its place yet: Windows refused a file. The next start tries again.
    held: bool,
    /// The bytes it made on this PC.
    made: u64,
    /// Where the saves are copied before it has them.
    copies: PathBuf,
}

pub fn look(config: &Config, size: impl Fn(&Path) -> u64) -> NativeEngine {
    NativeEngine {
        there: is_there(&config.paths.leonida_exe),
        left_out: config.paths.leonida_exe.parent().is_some_and(left_out),
        gone: config.paths.leonida_exe.parent().is_some_and(gone),
        held: config.paths.leonida_exe.parent().is_some_and(waits),
        made: folder(config).map_or(0, |folder| size(&folder)),
        copies: config.paths.data_dir.join("7952987A").join(COPIES),
    }
}

/// Puts the engine's programs in their place in `dir`, the folder of leonida.exe, when an update or an unpacked zip left
/// them in [`SHIPPED_IN`]: all of them or none. Told in `log` when they stay there; the next start tries again.
pub fn settle(dir: &Path, log: &dyn Fn(&str)) {
    let shipped = dir.join(SHIPPED_IN);
    if !waits(dir) {
        // What was held as the others went (by an antivirus, for a moment) is in its place too: it goes now, for it would be
        // taken for an update that left the engine out ([`left_out`]).
        for file in FILES {
            if let (Ok(rest), Ok(placed)) = (fs::read(shipped.join(file)), fs::read(dir.join(file)))
                && rest == placed
            {
                let _ = fs::remove_file(shipped.join(file));
            }
        }
        return;
    }
    let placed = crate::updater::ensure_game_closed(dir).and_then(|()| {
        // (One that lies there already, as after a way back and forth between two versions, is not asked to give way: Windows
        // may refuse that, while an antivirus or a program still running has it.)
        let mut files = Vec::new();
        for file in FILES {
            let new = fs::read(shipped.join(file))?;
            if fs::read(dir.join(file)).ok().as_ref() != Some(&new) {
                files.push((PathBuf::from(file), new));
            }
        }
        if files.is_empty() { Ok(()) } else { crate::replace::replace_all(dir, &files, |_, _| {}) }
    });
    match placed {
        Ok(()) => {
            for file in FILES {
                let _ = fs::remove_file(shipped.join(file));
            }
            let _ = fs::remove_file(dir.join(crate::updater::LEFT_OUT));
            // Only once they are empty.
            for folder in ["native/D3D12", "native", ""] {
                let _ = fs::remove_dir(shipped.join(folder));
            }
        }
        Err(error) => log(&format!("The native engine is not in its place yet: {error:#}")),
    }
}

/// Not while a newer one waits for its place, nor where the update went on without one: this leonida.exe is not the one the
/// old one was made with. (On Linux it runs
/// under Proton, as the usual one does.)
pub fn is_there(leonida_exe: &Path) -> bool {
    leonida_exe.parent().is_some_and(|dir| dir.join(FILES[0]).is_file() && !waits(dir) && !left_out(dir))
}

/// Its folder is there and the program leonida.exe would run is not, with no update that left it out.
fn gone(dir: &Path) -> bool {
    dir.join("native").is_dir() && !dir.join(FILES[0]).is_file() && !waits(dir) && !left_out(dir)
}

/// The last update left it out (`updater::LEFT_OUT`), or some of its programs went after they were written, as an antivirus
/// takes them: then they do not come to their place, and what lies there is the older one.
fn left_out(dir: &Path) -> bool {
    let shipped = FILES.iter().filter(|file| dir.join(SHIPPED_IN).join(file).is_file()).count();
    dir.join(crate::updater::LEFT_OUT).is_file() || (1..FILES.len()).contains(&shipped)
}

/// All its programs lie where a release holds them ([`SHIPPED_IN`]).
fn waits(dir: &Path) -> bool {
    FILES.iter().all(|file| dir.join(SHIPPED_IN).join(file).is_file())
}

fn folder(config: &Config) -> Option<PathBuf> {
    let cache = process::run_cache_dir(config);
    (!cache.as_os_str().is_empty()).then(|| cache.join(FOLDER))
}

/// The next PLAY is for it. (Chosen, but its programs are gone: leonida.exe says so, and the window.) On a Mac it always is.
pub fn chosen(config: &Config) -> bool {
    cfg!(target_os = "macos") || config.launch.engine == NATIVE
}

fn has_pack(folder: &Path) -> bool {
    // (Without the note it is one that was begun.)
    folder.join("program/render.pack").is_file() && folder.join("program/render.pack.from").is_file()
}

/// `ready-<number>.bin`: once everything is compiled for a card and driver (`render/prepare.rs`).
fn has_pipelines(folder: &Path) -> bool {
    let ready = |name: &str| name.starts_with("ready-") && name.ends_with(".bin");
    let files = [folder.join("pipelines/pc"), folder.join("pipelines")];
    files.iter().flat_map(fs::read_dir).flatten().flatten().any(|entry| entry.file_name().to_str().is_some_and(ready))
}

/// Whether its next start prepares something first, as far as what lies there says it: a new driver is only known to it.
pub fn state(config: &Config) -> PrepareState {
    match folder(config) {
        None => PrepareState::Unknown,
        Some(folder) if has_pack(&folder) && has_pipelines(&folder) => PrepareState::Prepared,
        Some(_) => PrepareState::NotPrepared,
    }
}

/// What its start writes, and where (`start_check.rs`).
pub fn needs(config: &Config) -> Vec<(PathBuf, u64)> {
    let Some(folder) = folder(config) else { return Vec::new() };
    let mut needs = Vec::new();
    if !has_pack(&folder) {
        needs.push((folder.join("program"), PACK));
    }
    if !has_pipelines(&folder) {
        needs.push((folder.join("pipelines"), PIPELINES));
    }
    needs
}

/// Whether `command` starts the game with it, as leonida.exe reads the switch.
pub fn is_asked(command: &Command) -> bool {
    let value = command.get_envs().filter(|(name, _)| name.eq_ignore_ascii_case(SWITCH)).last().and_then(|(_, value)| value);
    let value = value.map(|value| value.to_string_lossy().trim().to_ascii_lowercase());
    value.is_some_and(|value| !matches!(value.as_str(), "" | "0" | "off" | "no" | "false"))
}

/// A line of leonida.exe about it.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// It is started.
    Asked,
    /// The game's shaders are made ready, for minutes.
    Prepares,
    /// All is ready, and the game runs.
    Begins,
    /// The game was played and ended badly: Windows' code, and why, where that is known.
    Ended { code: Option<i32>, why: Option<String> },
    /// The usual engine plays instead, for this reason.
    Unused(String),
}

pub fn said(line: &str) -> Option<Said> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("native engine  ") {
        if rest.starts_with("asked for (") {
            return Some(Said::Asked);
        }
        let why = rest.strip_prefix("not used: ")?.trim_end_matches(". The usual engine starts (LEONIDA_NATIVE)");
        return Some(Said::Unused(why.to_owned()));
    }
    let rest = line.strip_prefix("native: ")?;
    if rest == "the game begins" {
        return Some(Said::Begins);
    }
    if rest.starts_with("the game's shaders are made ready for this card") {
        return Some(Said::Prepares);
    }
    // As the standard library writes an ExitStatus: `exit code: 0xc0000005`, `exit code: 1`.
    let ended = rest.strip_prefix("the game ended with exit code: ")?;
    let (code, why) = ended.split_once(": ").map_or((ended, None), |(code, why)| (code, Some(why.to_owned())));
    let code = match code.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok().map(|code| code as i32),
        None => code.parse().ok(),
    };
    Some(Said::Ended { code, why })
}

/// The module and offset it crashed at, of a [`Said::Ended`]'s reason, as the usual engine's line on a crash has them.
pub fn fault(code: Option<i32>, why: &str) -> Option<String> {
    let at = why.strip_prefix("a crash at ")?;
    Some(format!("unhandled exception {:#010x} at {at}", code? as u32))
}

/// What its game wrote of its crash: the line of it with what the title said last, and the calls on the way there.
#[derive(Debug, Default, PartialEq)]
pub struct Crash {
    pub fault: Vec<String>,
    pub frames: Vec<String>,
}

/// The last crash in its `native-crashes.log`, of a game that began at `since` (seconds since 1970) or later: leonida.exe hands on where it was, and no more.
pub fn last_crash(config: &Config, since: u64) -> Option<Crash> {
    let bytes = fs::read(config.paths.data_dir.join("7952987A/native-crashes.log")).ok()?;
    let end = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(256 << 10)..]).into_owned();
    crash_in(&end, since)
}

/// Each entry begins with `unix time <seconds>, process <number>` (`native/crates/leonida-native-loader/src/crash.rs`).
fn crash_in(log: &str, since: u64) -> Option<Crash> {
    const BEGINS: &str = "unix time ";
    let entry = &log[log.rfind(&format!("\n{BEGINS}")).map_or(0, |at| at + 1)..];
    let time: u64 = entry.strip_prefix(BEGINS)?.split_once(',')?.0.parse().ok()?;
    if time < since {
        return None;
    }
    let mut crash = Crash::default();
    for line in entry.lines().map(str::trim) {
        if let Some(at) = line.find("unhandled exception 0x").filter(|_| crash.fault.is_empty()) {
            crash.fault.push(line[at..].to_owned());
        } else if !crash.fault.is_empty() && crash.fault.len() < 4 && line.to_ascii_lowercase().starts_with("title said:") {
            crash.fault.push(line.to_owned());
        } else if line.starts_with('#') && crash.frames.len() < 40 {
            crash.frames.push(line.to_owned());
        }
    }
    (!crash.fault.is_empty()).then_some(crash)
}

/// The mods its log says were loaded.
pub fn mods(log: &str) -> Vec<String> {
    let name = |line: &str| Some(line.split_once("mod loaded mod_name=")?.1.split_once(" path=")?.0.trim_matches('"').to_owned());
    log.lines().filter_map(name).filter(|name| !name.is_empty()).collect()
}

/// [`mods`] of its last game.
pub fn last_mods(config: &Config) -> Vec<String> {
    let log = folder(config).and_then(|folder| fs::read(folder.join("logs/native.log")).ok());
    log.map_or_else(Vec::new, |log| mods(&String::from_utf8_lossy(&log)))
}

/// Pictures a second of a game by its log: what it computed, and what was shown with the generated ones; each the middle one of its five-second lines. (Its
/// menus and what loads run at hundreds: they are left out.)
fn pictures(log: &str) -> Option<(u32, u32)> {
    const MOST: f64 = 125.0;
    let line = |line: &str| {
        let rest = line.split_once("render::frames: ")?.1;
        let made: f64 = rest.split_once(" fps, ")?.0.parse().ok()?;
        let shown = rest.split_once(" fps with generated ones").and_then(|(before, _)| before.rsplit(' ').next()?.parse().ok());
        (made <= MOST).then_some((made, shown.unwrap_or(made)))
    };
    let mut all: Vec<(f64, f64)> = log.lines().skip_while(|text| !text.contains("render::frames: runs as: ")).filter_map(line).collect();
    // (Less than half a minute is no game yet.)
    if all.len() < 6 {
        return None;
    }
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (made, shown) = all[all.len() / 2];
    Some((made.round() as u32, shown.round() as u32))
}

/// [`pictures`] of its last game.
pub fn last_pictures(config: &Config) -> Option<(u32, u32)> {
    let log = folder(config).and_then(|folder| fs::read(folder.join("logs/native.log")).ok())?;
    pictures(&String::from_utf8_lossy(&log))
}

/// Whether its log says that something of the game's files was damaged in memory and fine on the drive
/// (`native/crates/leonida-native-pc/src/system/reads.rs`).
fn says_damaged(log: &str) -> bool {
    log.lines().any(|line| line.contains(" are damaged in the PC's memory (") && line.contains("on the drive they are as they should be"))
}

/// [`says_damaged`] of its last game.
pub fn memory_damaged(config: &Config) -> bool {
    let log = folder(config).and_then(|folder| fs::read(folder.join("logs/native.log")).ok());
    log.is_some_and(|log| says_damaged(&String::from_utf8_lossy(&log)))
}

/// Its log for the Console and a report, for what leonida.exe says of it is a few lines alone: the first `first` lines, with the card and the
/// settings, and the last `lines`.
pub fn log_ends(config: &Config, first: usize, lines: usize) -> Vec<String> {
    let Some(path) = folder(config).map(|folder| folder.join("logs/native.log")) else { return Vec::new() };
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<&str> = text.lines().collect();
    if all.len() <= first + lines {
        return all.into_iter().map(str::to_owned).collect();
    }
    let between = format!("[{} lines left out]", all.len() - first - lines);
    let (begins, ends) = (&all[..first], &all[all.len() - lines..]);
    begins.iter().copied().chain([between.as_str()]).chain(ends.iter().copied()).map(str::to_owned).collect()
}

/// [`log_ends`] for a report on a game that never ended, for the PC was restarted: its log if that began no earlier than
/// `began` (empty: not known), and then that of the program that compiled its pipelines, the last there is of that time.
pub fn log_since(config: &Config, began: &str) -> Vec<String> {
    const FIRST: usize = 150;
    const LINES: usize = 400;
    let Some(logs) = folder(config).map(|folder| folder.join("logs")) else { return Vec::new() };
    let of_then = |path: &Path| {
        let text = String::from_utf8_lossy(&fs::read(path).ok()?).into_owned();
        let time = text.lines().map(time_of).find(|time| !time.is_empty())?.to_owned();
        (time.as_str() >= began).then_some((time, text))
    };
    let compiled = fs::read_dir(&logs).into_iter().flatten().flatten().filter(|file| file.file_name().to_string_lossy().starts_with("native-pipelines"));
    let compiled = compiled.filter_map(|file| of_then(&file.path())).max();
    let told = of_then(&logs.join("native.log")).map_or_else(Vec::new, |_| log_ends(config, FIRST, LINES));
    let ends = compiled.map_or_else(Vec::new, |(_, text)| {
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(FIRST)..].iter().map(|line| (*line).to_owned()).collect()
    });
    let between = (!ends.is_empty()).then(|| "[of its pipelines]".to_owned());
    told.into_iter().chain(between).chain(ends).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's own words, as its source has them.
    #[test]
    fn damaged_memory_is_found_in_the_log() {
        let line = "2026-12-29T12:00:14Z  WARN leonida_native_pc::system::reads: files: 36359 bytes of a.rpf at 0x1183ba60 are damaged in the PC's memory (a packed stream: Error(1)); on the drive they are as they should be, and were taken from there";
        assert!(says_damaged(&format!("one\n{line}\ntwo")) && !says_damaged("files: 1 bytes of a.rpf at 0x10 are damaged"));
        let source = include_str!("../../../native/crates/leonida-native-pc/src/system/reads.rs");
        assert!(source.contains("are damaged in the PC's memory ({why}); on the drive they are as they should be, and were taken from there"));
    }

    /// After a way back to an older version and forth again the same files lie there: one that Windows would not let go is not
    /// asked for. One that is another keeps the engine waiting, whole.
    #[cfg(windows)]
    #[test]
    fn a_file_that_is_held_is_only_in_the_way_of_another() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let write = |name: &str, text: &str| {
            fs::create_dir_all(at(name).parent().unwrap()).unwrap();
            fs::write(at(name), text).unwrap();
        };
        let come = |text: &str| FILES.iter().for_each(|file| write(&format!("{SHIPPED_IN}/{file}"), text));
        FILES.iter().for_each(|file| write(file, "same"));
        write(FILES[0], "older");
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(at(FILES[2])).unwrap();
        come("same");
        settle(dir.path(), &|line| panic!("{line}"));
        assert!(!waits(dir.path()) && is_there(&at("leonida.exe")));
        assert_eq!(fs::read(at(FILES[0])).unwrap(), b"same");
        let said = std::cell::Cell::new(0);
        come("new");
        settle(dir.path(), &|_| said.set(said.get() + 1));
        assert!(said.get() == 1 && waits(dir.path()) && !is_there(&at("leonida.exe")));
        assert!(FILES.iter().all(|file| fs::read(at(file)).unwrap() == b"same"));
        drop(held);
        settle(dir.path(), &|line| panic!("{line}"));
        assert!(is_there(&at("leonida.exe")) && fs::read(at(FILES[2])).unwrap() == b"new");
    }

    /// As the launcher of 2.2.1 leaves them: the next one puts them in their place, over those of an older version.
    #[test]
    fn what_an_older_launcher_left_goes_to_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let write = |name: &str, text: &str| {
            fs::create_dir_all(at(name).parent().unwrap()).unwrap();
            fs::write(at(name), text).unwrap();
        };
        let settled = || settle(dir.path(), &|line| panic!("{line}"));
        settled();
        assert!(!at("native").exists());
        write(FILES[0], "old");
        write("scripts/mine.ps1", "a player's");
        for file in &FILES[1..] {
            write(&format!("scripts/{file}"), "new");
        }
        settled();
        assert_eq!(fs::read_to_string(at(FILES[0])).unwrap(), "old", "not all there: left alone");
        assert!(!is_there(&at("leonida.exe")) && left_out(dir.path()), "one was taken: the old one is not offered");
        write(&format!("scripts/{}", FILES[0]), "new");
        assert!(!is_there(&at("leonida.exe")), "the old one is not offered with the new leonida.exe");
        // As after an update that went on without them, and one of the older ones could not go.
        write(crate::updater::LEFT_OUT, "why");
        settled();
        assert!(!at(crate::updater::LEFT_OUT).exists());
        for file in FILES {
            assert_eq!(fs::read_to_string(at(file)).unwrap(), "new", "{file}");
        }
        assert!(!at("scripts/native").exists());
        assert!(at("scripts/mine.ps1").is_file());
        assert!(is_there(&at("leonida.exe")));
        // One that was held as the others went is no engine left out; one of another kind is.
        write(&format!("scripts/{}", FILES[2]), "new");
        write(&format!("scripts/{}", FILES[3]), "newer");
        settled();
        assert!(!at(&format!("scripts/{}", FILES[2])).exists() && left_out(dir.path()));
        write(&format!("scripts/{}", FILES[3]), "new");
        settled();
        assert!(is_there(&at("leonida.exe")) && !left_out(dir.path()));
        // Its program is taken later: that is told, and not as an update's doing.
        assert!(!gone(dir.path()));
        fs::rename(at(FILES[0]), at("taken")).unwrap();
        assert!(gone(dir.path()) && !left_out(dir.path()) && !is_there(&at("leonida.exe")));
        fs::rename(at("taken"), at(FILES[0])).unwrap();
        write(crate::updater::LEFT_OUT, "why");
        assert!(!is_there(&at("leonida.exe")));
    }

    #[test]
    fn its_lines_are_read() {
        assert_eq!(said("native engine  asked for (LEONIDA_NATIVE=1)"), Some(Said::Asked));
        assert_eq!(said("native: the game's shaders are made ready for this card, once: this takes minutes"), Some(Said::Prepares));
        assert_eq!(said("native: the game begins"), Some(Said::Begins));
        let unused = said("native engine  not used: the game is running already. The usual engine starts (LEONIDA_NATIVE)");
        assert_eq!(unused, Some(Said::Unused("the game is running already".into())));
        let ended = |code: u32, why: Option<&str>| Some(Said::Ended { code: Some(code as i32), why: why.map(str::to_owned) });
        assert_eq!(said("native: the game ended with exit code: 1"), ended(1, None));
        assert_eq!(said("native: the game ended with exit code: 0x887a0005"), ended(0x887A_0005, None));
        let crash = said("native: the game ended with exit code: 0xc0000005: a crash at nvwgf2umx.dll+0x12ab");
        assert_eq!(crash, ended(0xC000_0005, Some("a crash at nvwgf2umx.dll+0x12ab")));
        for other in ["native: ready in 339 s, 983 MB", "native engine  something else", "the game begins", ""] {
            assert_eq!(said(other), None, "{other}");
        }
        assert_eq!(
            fault(Some(0xC000_0005_u32 as i32), "a crash at nvwgf2umx.dll+0x12ab").as_deref(),
            Some("unhandled exception 0xc0000005 at nvwgf2umx.dll+0x12ab")
        );
        assert_eq!(fault(Some(3), "the card was lost"), None);
    }

    /// These lines are leonida.exe's and the engine's own.
    #[test]
    fn its_lines_are_those_that_are_written() {
        let leonida = include_str!("../../../apps/leonida/src/native.rs");
        assert!(leonida.contains(r#"println!("native engine  not used: {why}. The usual engine starts ({SWITCH})")"#));
        assert!(leonida.contains(r#"println!("native engine  asked for ({SWITCH}=1)")"#));
        assert!(leonida.contains(&format!("const SWITCH: &str = \"{SWITCH}\"")));
        let play = include_str!("../../../native/apps/game/src/play.rs");
        for line in ["native: the game begins\"", "native: the game's shaders are made ready for this card", "native: the game ended with {ended}{}"] {
            assert!(play.contains(line), "{line}");
        }
        assert!(play.contains(&format!("const PROGRAM: &str = \"{GAME}\"")));
        assert!(play.contains("const ROOM: [u64; 3] = [2 * GIB, 7 * GIB, 2 * GIB];"));
        assert_eq!([PACK, PIPELINES, SPARE].map(|room| room >> 30), [2, 7, 2]);
        assert!(include_str!("../../../native/apps/game/src/kept.rs").contains(&format!("const FOLDER: &str = \"{COPIES}\"")));
    }

    #[test]
    fn its_last_crash_is_read_with_its_calls() {
        let log = "unix time 100, process 7\nmandy: unhandled exception 0xc0000005 at old.dll+0x1\n  #0  old.dll+0x1\n\n\
                   unix time 200, process 8\nmandy: unhandled exception 0xc0000005 at ntdll.dll+0x10 (read 0x0: nothing mapped there)\n  rax 0x0 rbx 0x0\n  \
                   #0  ntdll.dll+0x10\n  #1  leonida-native-game.exe+0x4e2b10\n  title said: the last words\n\n";
        let crash = crash_in(log, 200).unwrap();
        assert_eq!(crash.fault, ["unhandled exception 0xc0000005 at ntdll.dll+0x10 (read 0x0: nothing mapped there)", "title said: the last words"]);
        assert_eq!(crash.frames, ["#0  ntdll.dll+0x10", "#1  leonida-native-game.exe+0x4e2b10"]);
        assert_eq!(crash_in(log, 201), None, "of a game before");
        assert_eq!((crash_in("", 0), crash_in("unix time 5, process 1\nmandy: panic on thread x", 0)), (None, None));
        // The line is the engine's own.
        let engine = include_str!("../../../native/crates/leonida-native-loader/src/crash.rs");
        assert!(engine.contains(r#""unix time {now}, process {}\n{text}""#) && engine.contains(r#""mandy: {what} {:#010x} at {}{detail}""#));
        assert!(include_str!("../../../native/crates/leonida-native-pc/src/start.rs").contains(r#"join("native-crashes.log")"#));
    }

    #[test]
    fn a_games_pictures_a_second_are_the_middle_ones_of_play() {
        let made = |fps: f64, shown: &str| format!("T INFO x::render::frames: {fps:.1} fps, 30.0 ms a frame, the longest 50.0 ms, 2 long; {shown}11642 of 12661 MiB on the card\n");
        let play = |all: &[(f64, u32)]| all.iter().map(|(fps, shown)| made(*fps, &format!("{shown} fps with generated ones; "))).collect::<String>();
        let menus = made(400.0, "");
        let begins = "T INFO x::render::frames: runs as: Xbox Series X, 2304x1440\n";
        let game = play(&[(26.4, 54), (27.0, 55), (12.0, 20), (30.2, 60), (28.1, 56), (27.6, 55)]);
        assert_eq!(pictures(&format!("{menus}{begins}{menus}{game}")), Some((28, 55)));
        assert_eq!(pictures(&format!("{begins}{}", made(41.3, "").repeat(6))), Some((41, 41)), "none are generated");
        assert_eq!(pictures(&format!("{begins}{}", play(&[(30.0, 60); 5]))), None, "too short");
        assert_eq!((pictures(""), pictures(&game)), (None, None), "it never began");
        // The lines are the engine's own.
        let engine = [include_str!("../../../native/crates/leonida-native-pc/src/render/figures.rs"), include_str!("../../../native/crates/leonida-native-pc/src/render/frames.rs")];
        assert!(engine[0].contains("\"runs as: ") && engine[1].contains("{n} fps with generated ones"));
    }

    #[test]
    fn its_mods_are_named() {
        let log = "11:02:03 INFO x: mods: loading a, b\n11:02:03 INFO x: mod loaded mod_name=my mod path=C:\\m\\my mod.dll\n11:02:03 WARN x: mod failed to load mod_name=b path=C:\\m\\b.dll error=5\n";
        assert_eq!(mods(log), ["my mod"]);
        assert!(include_str!("../../../apps/leonida/src/mod_files.rs").contains(r#"tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded")"#));
    }

    #[test]
    fn what_it_made_says_what_its_next_start_makes() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        assert_eq!((state(&config), needs(&config).len()), (PrepareState::Unknown, 0), "no cache folder chosen");
        config.paths.cache_dir = dir.path().to_owned();
        let native = dir.path().join(FOLDER);
        let sizes = |config: &Config| needs(config).iter().map(|(_, bytes)| bytes >> 30).collect::<Vec<_>>();
        assert_eq!((state(&config), sizes(&config)), (PrepareState::NotPrepared, vec![2, 7]));
        fs::create_dir_all(native.join("program")).unwrap();
        fs::write(native.join("program/render.pack"), b"pack").unwrap();
        assert_eq!(sizes(&config), [2, 7], "one that nobody says is whole");
        fs::write(native.join("program/render.pack.from"), b"for").unwrap();
        fs::create_dir_all(native.join("pipelines/pc")).unwrap();
        fs::write(native.join("pipelines/pc/code.bin"), b"half").unwrap();
        assert_eq!((state(&config), sizes(&config)), (PrepareState::NotPrepared, vec![7]));
        fs::write(native.join("pipelines/pc/ready-0123456789abcdef.bin"), b"").unwrap();
        assert_eq!((state(&config), sizes(&config).len()), (PrepareState::Prepared, 0));
        config.launch.engine = NATIVE.into();
        assert!(chosen(&config) && chosen(&Config::default()) == cfg!(target_os = "macos"));
    }

    #[test]
    fn the_switch_is_read_as_the_game_reads_it() {
        let mut command = Command::new("leonida.exe");
        assert!(!is_asked(&command));
        for (value, asked) in [("1", true), ("on", true), (" Off ", false), ("0", false), ("", false)] {
            assert_eq!(is_asked(command.env(SWITCH, value)), asked, "{value}");
        }
    }

    #[test]
    fn the_end_of_its_log_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.cache_dir = dir.path().to_owned();
        assert!(log_ends(&config, 0, 2).is_empty());
        let logs = dir.path().join("native/logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("native.log"), "one\ntwo\nthree\n").unwrap();
        assert_eq!(log_ends(&config, 0, 2), ["[1 lines left out]", "two", "three"]);
        assert_eq!(log_ends(&config, 1, 1), ["one", "[1 lines left out]", "three"]);
        assert_eq!(log_ends(&config, 1, 2), ["one", "two", "three"]);
        assert_eq!(log_ends(&config, 5, 20).len(), 3);
    }

    #[test]
    fn a_game_that_never_ended_has_the_logs_of_its_own_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.cache_dir = dir.path().to_owned();
        assert!(log_since(&config, "").is_empty());
        let logs = dir.path().join("native/logs");
        fs::create_dir_all(&logs).unwrap();
        let write = |name: &str, hour: u32| fs::write(logs.join(name), format!("2026-12-28T{hour}:00:00.000000Z  INFO {name}\n")).unwrap();
        write("native.log", 17);
        write("native-pipelines.log", 12);
        write("native-pipelines10.log", 18);
        write("native-pipelines2.log", 16);
        let said = |began: &str| log_since(&config, began).join("|");
        let now = said("2026-12-28T16:59:00.000000Z");
        assert!(now.contains("INFO native.log|[of its pipelines]|") && now.ends_with("INFO native-pipelines10.log"), "{now}");
        assert_eq!(said("").matches("INFO").count(), 2);
        assert!(!said("2026-12-28T17:30:00.000000Z").contains("native.log"), "an older game's");
        assert!(said("2026-12-28T19:00:00.000000Z").is_empty());
    }
}
