//! The native engine (docs/native-engine.md): the second engine: the window picks it for the cards it is good on, else the player. leonida.exe
//! plays with it when it is told [`SWITCH`], and starts the usual one with a reason when it cannot. Here: whether it is
//! there, what it has made on this PC, and the lines leonida.exe says of it.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
    time::SystemTime,
};

use regex::Regex;
use serde::Serialize;

use crate::{config::Config, process, report_log::time_of, stats::PrepareState};

/// Asks leonida.exe to play with the native engine (`apps/leonida/src/native.rs`).
pub const SWITCH: &str = "LEONIDA_NATIVE";
/// The program its game runs as, two below leonida.exe (`native/apps/game/src/play.rs`, `PROGRAM`).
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

pub(crate) fn folder(config: &Config) -> Option<PathBuf> {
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

/// What its game wrote of its crash that a report may have: where it was and what it read or wrote there, what was in the
/// registers, and the calls on the way there. The file has more, words of the game's memory and what the game said: that
/// stays in it, for each line here is taken by what it has to be, and a module by its file's name alone.
#[derive(Debug, Default, PartialEq)]
pub struct Crash {
    pub fault: String,
    /// Where it was, as in `fault`.
    place: String,
    pub registers: Vec<String>,
    pub frames: Vec<String>,
    /// What the game said last, 24 lines at the most, the oldest first, and then what the exception says: for the player's screen (the first)
    /// and to choose an advice by, and never in a log or a report.
    pub words: Vec<String>,
}

impl Crash {
    /// Its lines for a report in their order, 43 at the most.
    pub fn told(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.fault).chain(&self.registers).chain(&self.frames).map(String::as_str)
    }
}

fn crash_log(config: &Config) -> PathBuf {
    config.paths.data_dir.join("7952987A/native-crashes.log")
}

/// How long its `native-crashes.log` is, which every game adds to: asked before a game starts, for [`last_crash`].
pub fn crashes_written(config: &Config) -> u64 {
    fs::metadata(crash_log(config)).map_or(0, |file| file.len())
}

/// What the log says where a crash was written down and none matches how the game ended.
const ANOTHER: &str = "The native engine wrote a crash down, but none that matches how this game ended: its registers and calls are left out.";

/// The crash of a game before whose start [`crashes_written`] said `before`. leonida.exe hands on where it was, and no more: that line of it (`told`, a
/// [`fault`]) or, where it knew no place, the exit code says which crash it is. Where one was written down and
/// none fits, [`ANOTHER`] is to be said: its lines are not left out without a word.
pub fn last_crash(config: &Config, before: u64, told: Option<&str>, code: Option<i32>) -> Option<Result<Crash, &'static str>> {
    let bytes = fs::read(crash_log(config)).ok()?;
    // (A file that is shorter now was thrown away since, and is all of this game.)
    let new = usize::try_from(before).ok().and_then(|before| bytes.get(before..)).unwrap_or(&bytes);
    let crashes = crashes_in(&String::from_utf8_lossy(&new[new.len().saturating_sub(256 << 10)..]));
    let another = (!crashes.is_empty()).then_some(Err(ANOTHER));
    let fits = |crash: &Crash| match told {
        Some(told) => happened_at(told, crash),
        None => code.is_some_and(|code| crash.fault.starts_with(&format!("unhandled exception {:#010x} ", code as u32))),
    };
    crashes.into_iter().find(fits).map(Ok).or(another)
}

/// Whether `told`, a line on an exception, names the place of `crash`. (After a stop, `int3`, the thread may be said to stand behind it.)
fn happened_at(told: &str, crash: &Crash) -> bool {
    let Some(at) = told.split_once(" at ").and_then(|(_, at)| place(at.trim())) else { return false };
    let before = || {
        let (module, number) = at.rsplit_once("0x")?;
        Some(format!("{module}{:#x}", u64::from_str_radix(number, 16).ok()?.checked_sub(1)?))
    };
    at == crash.place || crash.fault.starts_with("unhandled exception 0x80000003 ") && before().as_ref() == Some(&crash.place)
}

/// All the crashes there are, in their order: a game can begin anew, and its threads can crash together. (Each entry begins with
/// `unix time <seconds>, process <number>`: `native/crates/leonida-native-loader/src/crash.rs`.)
pub(crate) fn crashes_in(log: &str) -> Vec<Crash> {
    let mut found: Vec<(&str, Crash)> = Vec::new();
    // Whether the lines are those of the last one found, and whether its process had crashed before: then the calls of the other may come first.
    let (mut process, mut its, mut mixed, mut heard) = ("", false, false, 0);
    // (A line without its end was cut off, and a number in it would be another.)
    for line in log.split_inclusive('\n').filter_map(|line| line.strip_suffix('\n')).map(str::trim) {
        if let Some(begins) = line.strip_prefix("unix time ") {
            (process, its) = (begins.split_once(", process ").map_or("", |(_, process)| process), false);
        } else if let Some(crash) = exception(line) {
            (its, mixed, heard) = (true, found.iter().any(|(of, _)| *of == process), 0);
            found.push((process, crash));
        } else if let Some((_, crash)) = found.last_mut().filter(|_| its) {
            if line.is_empty() {
                // (An entry ends so. Before this one has its calls, it may be the end of the other's.)
                its = crash.frames.is_empty();
            } else if is_registers(line) && crash.registers.len() < 2 {
                crash.registers.push(line.to_owned());
            } else if let Some((at, frame)) = call(line, crash.frames.len()) {
                if !mixed || !crash.frames.is_empty() || at == crash.place {
                    crash.frames.push(frame);
                }
            } else if let Some(said) = line.strip_prefix("title said:").map(str::trim).filter(|said| heard < 24 && !said.is_empty()) {
                crash.words.insert(heard, said.to_owned());
                heard += 1;
            }
        }
    }
    found.into_iter().map(|(_, crash)| crash).collect()
}

/// `mandy: unhandled exception <code> at <place> (<more>)`; what the exception says goes to the words.
fn exception(line: &str) -> Option<Crash> {
    static LINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^mandy: (unhandled exception 0x[0-9a-f]{8}) at (.*?0x[0-9a-f]{1,16})(?: \((.*))?$").unwrap());
    let found = LINE.captures(line)?;
    let more = found.get(3).map_or("", |more| more.as_str());
    let more = more.strip_suffix(')').unwrap_or(more);
    let words = more.strip_prefix("C++ ").and_then(|thrown| thrown.split_once(": ")).map(|(_, words)| words.trim_end_matches(" thrown").to_owned());
    let more = more_of_it(more).map_or_else(String::new, |more| format!(" ({more})"));
    let place = place(&found[2])?;
    Some(Crash { fault: format!("{} at {place}{more}", &found[1]), place, words: words.into_iter().collect(), ..Crash::default() })
}

/// What Windows says of memory (`memory_at` there).
const MEMORY: [&str; 12] = [
    "nothing mapped there", "reserved, never committed", "a guard page", "outside the address space", "no access", "read-only", "read-write",
    "copy-on-write", "execute-only", "read-execute", "read-write-execute", "copy-on-write, executable",
];

/// What was read or written, or what was thrown: a number, or the C++ library's own name for it. Not what an exception
/// says, nor another name, nor the code there: those are the game's.
fn more_of_it(more: &str) -> Option<String> {
    if let Some(thrown) = more.strip_prefix("C++ ") {
        let what = thrown.split_once(": ").map_or_else(|| thrown.strip_suffix(" thrown"), |(what, _)| Some(what))?;
        let number = what.split_once(" = ").is_some_and(|(kind, value)| matches!(kind, ".H" | ".I" | ".J" | ".K") && is_number(value));
        let plain = |name: &str| name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'@'));
        let library = what.strip_prefix(".?A").is_some_and(|name| name.ends_with("@std@@") && plain(name));
        return (number || library).then(|| format!("C++ {what} thrown"));
    }
    let (kind, rest) = more.split_once(' ').filter(|(kind, _)| matches!(*kind, "read" | "write" | "execute"))?;
    let (address, memory) = rest.split_once(": ").filter(|(address, _)| is_number(address))?;
    let (memory, within) = memory.split_once(", in ").map_or((memory, None), |(memory, within)| (memory, Some(within)));
    let known = MEMORY.contains(&memory) || memory.strip_prefix("protection ").is_some_and(is_number);
    let within = within.map_or_else(|| Some(String::new()), |within| Some(format!(", in {}", place(within)?)))?;
    known.then(|| format!("{kind} {address}: {memory}{within}"))
}

/// `<module>+0x<offset>`, or an address in no module. Of a module its file's name: what is no such name is left out.
fn place(text: &str) -> Option<String> {
    let (module, number) = text.rsplit_once('+').map_or((None, text), |(module, number)| (Some(module), number));
    if !is_number(number) {
        return None;
    }
    let Some(module) = module else { return Some(number.to_owned()) };
    let file = module.rsplit(['\\', '/', ':']).next().unwrap_or_default();
    let named = Path::new(file).extension().is_some_and(|kind| kind.len() <= 4 && kind.to_string_lossy().bytes().all(|c| c.is_ascii_alphanumeric()));
    Some(format!("{}+{number}", if named { file } else { "?" }))
}

/// `#<number>  <place>`, the call that comes next after `before` others: its place, and the line.
fn call(line: &str, before: usize) -> Option<(String, String)> {
    let (_, at) = line.strip_prefix('#')?.split_once(' ').filter(|(number, _)| before < 40 && number.parse() == Ok(before))?;
    let at = place(at.trim_start())?;
    let line = format!("#{before:<2} {at}");
    Some((at, line))
}

/// One of the two lines with all of the registers.
fn is_registers(line: &str) -> bool {
    const NAMES: [[&str; 8]; 2] = [["rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rsp", "rbp"], ["r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]];
    let words: Vec<&str> = line.split(' ').collect();
    words.len() == 16 && NAMES.iter().any(|names| names.iter().zip(words.chunks(2)).all(|(name, has)| has[0] == *name && is_number(has[1])))
}

/// `0x` and up to 16 digits.
fn is_number(word: &str) -> bool {
    word.strip_prefix("0x").is_some_and(|digits| (1..=16).contains(&digits.len()) && digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
}

/// The mods its log says were loaded.
pub fn mods(log: &str) -> Vec<String> {
    let name = |line: &str| Some(line.split_once("mod loaded mod_name=")?.1.split_once(" path=")?.0.trim_matches('"').to_owned());
    log.lines().filter_map(name).filter(|name| !name.is_empty()).collect()
}

/// [`mods`] of its last game.
pub fn last_mods(config: &Config, before: &LogBefore) -> Vec<String> {
    log_of_this_game(config, before).map_or_else(Vec::new, |log| mods(&log))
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

/// The game's file its log calls damaged on the drive (`reads.rs`, `tell_of`), by its name without the folders. Of several the last, which is the
/// nearest to the game's end: the full check in PC Setup finds the others.
fn says_damaged_file(log: &str) -> Option<String> {
    let named = |line: &str| {
        let name = line.split_once(" damaged game file: ")?.1.split_once("; the game may hang")?.0.rsplit(['\\', '/']).next()?;
        (!name.is_empty()).then(|| name.to_owned())
    };
    log.lines().filter_map(named).next_back()
}

/// A mod changes what is read from files (`native/crates/leonida-native-pc/src/system/file_reads.rs`). The engine cannot ask the drive again then, so
/// what it calls a damaged file may be fine there.
fn says_a_mod_reads(log: &str) -> bool {
    log.contains("mods: one of them changes what is read from files")
}

/// When its log was written last and how long it was, before a game is started: what is another then is that game's. (Not by the clock, which may have
/// been set right between two games.)
#[derive(PartialEq)]
pub struct LogBefore(Option<(SystemTime, u64)>);

pub fn log_before(config: &Config) -> LogBefore {
    let log = folder(config).and_then(|folder| fs::metadata(folder.join("logs/native.log")).ok());
    LogBefore(log.and_then(|log| Some((log.modified().ok()?, log.len()))))
}

/// Its log, if the game that was started after `before` wrote it: one that ended before it began a log leaves that of the game before it there.
fn log_of_this_game(config: &Config, before: &LogBefore) -> Option<String> {
    let log = (log_before(config) != *before).then(|| fs::read(folder(config)?.join("logs/native.log")).ok())??;
    Some(String::from_utf8_lossy(&log).into_owned())
}

/// [`says_damaged`] of that game.
pub fn memory_damaged(config: &Config, before: &LogBefore) -> bool {
    log_of_this_game(config, before).is_some_and(|log| says_damaged(&log))
}

/// [`says_damaged_file`] of that game, unless a mod may be why.
pub fn damaged_file(config: &Config, before: &LogBefore) -> Option<String> {
    let log = log_of_this_game(config, before)?;
    if says_a_mod_reads(&log) { None } else { says_damaged_file(&log) }
}

/// [`log_ends`] of that game: nothing where it wrote none.
pub fn log_ends_since(config: &Config, before: &LogBefore, first: usize, lines: usize) -> Vec<String> {
    if log_before(config) == *before { Vec::new() } else { log_ends(config, first, lines) }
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
    use std::time::Duration;

    use super::*;

    /// The engine's own words, as its source has them.
    #[test]
    fn damaged_memory_is_found_in_the_log() {
        let line = "2026-12-29T12:00:14Z  WARN leonida_native_pc::system::reads: files: 36359 bytes of a.rpf at 0x1183ba60 are damaged in the PC's memory (a packed stream: Error(1)); on the drive they are as they should be, and were taken from there";
        assert!(says_damaged(&format!("one\n{line}\ntwo")) && !says_damaged("files: 1 bytes of a.rpf at 0x10 are damaged"));
        let source = include_str!("../../../native/crates/leonida-native-pc/src/system/reads.rs");
        assert!(source.contains("are damaged in the PC's memory ({why}); on the drive they are as they should be, and were taken from there"));
    }

    #[test]
    fn a_damaged_file_of_the_game_is_found_in_the_log_by_its_name() {
        let line = |name: &str| format!("2026-12-31T10:21:53Z ERROR leonida_native_pc::system::reads: damaged game file: {name}; the game may hang until an undamaged copy is in its place\n");
        let of = |log: &str| says_damaged_file(log);
        assert_eq!(of(&format!("one\n{}two\n", line("a.rpf"))).as_deref(), Some("a.rpf"));
        // The name alone, for a folder's can be the player's own.
        for name in ["a folder\\another\\b c.rpf", "a folder/b c.rpf"] {
            assert_eq!(of(&line(name)).as_deref(), Some("b c.rpf"), "{name}");
        }
        assert_eq!(of(&(line("a.rpf") + "one\n" + &line("b.rpf"))).as_deref(), Some("b.rpf"), "the nearest to the end");
        // What was fine on the drive, and what could not be read for another reason, is no damaged file.
        for other in [
            "",
            "files: 36359 bytes of a.rpf at 0x10 are damaged in the PC's memory (a packed stream: Error(1)); on the drive they are as they should be, and were taken from there",
            "files: 36359 bytes of a.rpf at 0x10 (Zlib, 65536 unpacked) cannot be read: the file is gone",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
        // The engine's own words.
        let source = include_str!("../../../native/crates/leonida-native-pc/src/system/reads.rs");
        assert!(source.contains("\"damaged game file: {name}; the game may hang until an undamaged copy is in its place\""));
    }

    /// A game that ended before it began its log is not told what the game before it had.
    #[test]
    fn an_older_games_log_says_nothing_of_this_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.cache_dir = dir.path().to_owned();
        let before = log_before(&config);
        assert!(damaged_file(&config, &before).is_none() && !memory_damaged(&config, &before), "there is no log");
        let logs = dir.path().join("native/logs");
        fs::create_dir_all(&logs).unwrap();
        let log = logs.join("native.log");
        let said = " damaged game file: a.rpf; the game may hang until\nfiles: 1 bytes of b.rpf at 0x10 are damaged in the PC's memory (why); on the drive they are as they should be\n mod loaded mod_name=\"m\" path=m\n";
        fs::write(&log, said).unwrap();
        let named = |before: &LogBefore| (damaged_file(&config, before), memory_damaged(&config, before), last_mods(&config, before), log_ends_since(&config, before, 9, 9).len());
        let all = |lines| (Some("a.rpf".to_owned()), true, vec!["m".to_owned()], lines);
        assert_eq!(named(&before), all(3), "the first log there is");
        // The next game ends before it begins one: that log is an older game's, whatever the clock says.
        let written = |at: SystemTime| fs::File::options().write(true).open(&log).unwrap().set_modified(at).unwrap();
        for at in [Duration::ZERO, Duration::from_secs(3600)] {
            written(SystemTime::now() + at);
            assert_eq!(named(&log_before(&config)), (None, false, Vec::new(), 0), "{at:?}");
        }
        // Another one writes it anew: with the clock set back since, and with as many bytes, or at the same moment.
        let before = log_before(&config);
        written(SystemTime::now() - Duration::from_secs(3600));
        assert_eq!(named(&before), all(3));
        let (before, at) = (log_before(&config), fs::metadata(&log).unwrap().modified().unwrap());
        fs::write(&log, format!("{said}more\n")).unwrap();
        written(at);
        assert_eq!(named(&before), all(4));
    }

    /// With such a mod the engine calls a file damaged that may be fine on the drive: the mods are to be named then, and not the file.
    #[test]
    fn no_damaged_file_is_named_where_a_mod_changes_what_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.cache_dir = dir.path().to_owned();
        let before = log_before(&config);
        let logs = dir.path().join("native/logs");
        fs::create_dir_all(&logs).unwrap();
        let mods = "mods: one of them changes what is read from files: no unpacked textures are kept or taken from before";
        let file = "damaged game file: a.rpf; the game may hang until";
        for (log, named) in [(format!(" {file}\n"), Some("a.rpf")), (format!(" {mods}\n {file}\n"), None)] {
            fs::write(logs.join("native.log"), log).unwrap();
            assert_eq!(damaged_file(&config, &before).as_deref(), named);
        }
        // The engine's own words.
        let source = include_str!("../../../native/crates/leonida-native-pc/src/system/file_reads.rs");
        assert!(source.contains(&format!("\"{mods}\"")));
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

    /// The first crash there is.
    fn crash_in(log: &str) -> Option<Crash> {
        crashes_in(log).into_iter().next()
    }

    const RAX: &str = "rax 0x10 rbx 0x7ff612345678 rcx 0x0 rdx 0x2 rsi 0x1f0 rdi 0x1f1 rsp 0xd3f5aff0 rbp 0x0";
    const R8: &str = "r8 0x0 r9 0x1 r10 0x2 r11 0x246 r12 0x0 r13 0x0 r14 0x3 r15 0xffffffffffffffff";

    #[test]
    fn its_last_crash_is_read_with_its_registers_and_its_calls() {
        let log = format!(
            "unix time 200, process 8\nmandy: unhandled exception 0xc0000005 at ntdll.dll+0x10 (read 0x2c: nothing mapped there)\n  {RAX}\n  {R8}\n  \
             #0  ntdll.dll+0x10\n  #1  leonida-native-game.exe+0x4e2b10\n  #2  0x1f0a2b3c\n\n"
        );
        let crash = crash_in(&log).unwrap();
        assert_eq!(crash.fault, "unhandled exception 0xc0000005 at ntdll.dll+0x10 (read 0x2c: nothing mapped there)");
        assert_eq!(crash.registers, [RAX, R8]);
        assert_eq!(crash.frames, ["#0  ntdll.dll+0x10", "#1  leonida-native-game.exe+0x4e2b10", "#2  0x1f0a2b3c"]);
        assert_eq!(crash.told().count(), 6);
        assert_eq!((crash_in(""), crash_in("unix time 5, process 1\nmandy: panic on thread x\n")), (None, None));
        // The lines are the engine's own.
        let engine = include_str!("../../../native/crates/leonida-native-loader/src/crash.rs");
        for line in [
            r#""unix time {now}, process {}\n{text}""#,
            r#""mandy: {what} {:#010x} at {}{detail}""#,
            r#""  rax {:#x} rbx {:#x} rcx {:#x} rdx {:#x} rsi {:#x} rdi {:#x} rsp {:#x} rbp {:#x}""#,
            r#""  r8 {:#x} r9 {:#x} r10 {:#x} r11 {:#x} r12 {:#x} r13 {:#x} r14 {:#x} r15 {:#x}""#,
            r##""  #{i:<2} {place}""##,
            r#"" ({kind} {:#x}: {})""#,
            "MAX_FRAMES: usize = 40;",
        ] {
            assert!(engine.contains(line), "{line}");
        }
        for memory in MEMORY {
            assert!(engine.contains(&format!("\"{memory}\"")), "{memory}");
        }
        // More calls than the engine writes are not taken.
        let calls: String = (0..50).map(|n| format!("  #{n:<2} a.dll+{n:#x}\n")).collect();
        assert_eq!(crash_in(&format!("unix time 1, process 1\nmandy: unhandled exception 0xc0000005 at a.dll+0x0\n  {RAX}\n  {R8}\n{calls}")).unwrap().told().count(), 43);
        assert!(include_str!("../../../native/crates/leonida-native-pc/src/start.rs").contains(r#"join("native-crashes.log")"#));
    }

    /// What else the file holds stays there: words of the game's memory, what the game said, and folders.
    #[test]
    fn nothing_but_places_and_registers_is_taken_of_a_crash() {
        let log = format!(
            "unix time 7, process 3\nmandy: unhandled exception 0xc0000005 at C:\\Users\\Jane Doe\\mods\\a b.dll+0x10 (write 0x7ff6: read-only, in C:/Users/Jane Doe/x.dll+0x7)\n  \
             {RAX}\n  {R8}\n  #0  C:\\Users\\Jane Doe\\mods\\a b.dll+0x10\n  #1  Jane Doe+0x20\n  #2  leonida-native-game.exe+0x30 the secret word\n  \
             #3  leonida-native-game.exe+0x40\n  the title's thread-local block at 0x10, +0x180 to +0x1c8: 0x41424344 0x45464748\n  \
             fault guard: the title went on: something\n  at rax: 0x6d6f6d 0x7463 [leonida-native-game.exe+0x9] - (the player's car)\n  \
             title said: the last words\n  title said:   #4  leonida-native-game.exe+0x50\n  title said: {RAX}\n\n"
        );
        let crash = crash_in(&log).unwrap();
        let told: Vec<_> = crash.told().collect();
        assert_eq!(
            told,
            [
                "unhandled exception 0xc0000005 at a b.dll+0x10 (write 0x7ff6: read-only, in x.dll+0x7)",
                RAX,
                R8,
                "#0  a b.dll+0x10",
                "#1  ?+0x20",
            ],
            "and no call after one that is not whole"
        );
        assert_eq!(crash.words, ["the last words", "#4  leonida-native-game.exe+0x50", RAX], "for the screen");
    }

    /// The end of the line on the exception: an address, or a number, or the C++ library's name for what was thrown.
    #[test]
    fn what_was_thrown_is_named_without_its_message() {
        for (detail, kept) in [
            (" (C++ .J = 0x887a0005 thrown)", " (C++ .J = 0x887a0005 thrown)"),
            (" (C++ .?AVbad_alloc@std@@: a word of the game thrown)", " (C++ .?AVbad_alloc@std@@ thrown)"),
            (" (C++ .?AVruntime_error@std@@ thrown)", " (C++ .?AVruntime_error@std@@ thrown)"),
            (" (C++ .?AVruntime_error@std@@: a word\nin two lines thrown)", " (C++ .?AVruntime_error@std@@ thrown)"),
            (" (C++ .?AVsecretThing@@: a word thrown)", ""),
            (" (code 48 8b 01)", ""),
            (" (read 0x2c: a word of the game)", ""),
            (" (read 0x2c: outside the address space)", " (read 0x2c: outside the address space)"),
            (" (execute 0x2c: protection 0x240)", " (execute 0x2c: protection 0x240)"),
            ("", ""),
        ] {
            let log = format!("unix time 7, process 3\nmandy: unhandled exception 0xe06d7363 at KERNELBASE.dll+0x10{detail}\n");
            assert_eq!(crash_in(&log).unwrap().fault, format!("unhandled exception 0xe06d7363 at KERNELBASE.dll+0x10{kept}"), "{detail}");
        }
        // What it says is for the screen, where the game itself said nothing.
        let thrown = "unix time 7, process 3\nmandy: unhandled exception 0xe06d7363 at KERNELBASE.dll+0x10 (C++ .?AVsecretThing@@: a word thrown)\n";
        assert_eq!(crash_in(thrown).unwrap().words, ["a word"]);
        let said = "  title said:\n  title said: one\n  title said: two\n  title said: three\n  title said: four\n";
        assert_eq!(crash_in(&format!("{thrown}{said}")).unwrap().words, ["one", "two", "three", "four", "a word"]);
        assert_eq!(crash_in(&format!("{thrown}{}", said.repeat(9))).unwrap().words.len(), 24 + 1);
    }

    /// Only what this game wrote counts, whatever the clock says, and of that the crash leonida.exe tells of.
    #[test]
    fn the_crash_is_this_game_s() {
        let folder = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.data_dir = folder.path().to_owned();
        assert_eq!(crashes_written(&config), 0, "no file yet");
        assert_eq!(last_crash(&config, 0, None, Some(1)), None);
        let file = folder.path().join("7952987A/native-crashes.log");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let begins = |process: u32, code: &str, place: &str| format!("unix time 100, process {process}\nmandy: unhandled exception {code} at {place}\n  {RAX}\n  {R8}\n");
        let entry = |process: u32, place: &str| begins(process, "0xc0000005", place);
        let add = |text: &str| fs::write(&file, fs::read_to_string(&file).unwrap_or_default() + text).unwrap();
        let said = |before: u64, place: &str| last_crash(&config, before, Some(&format!("unhandled exception 0xc0000005 at {place}")), None);
        let coded = |before: u64, code: u32| last_crash(&config, before, None, Some(code as i32));
        let of = |before: u64, place: &str| said(before, place).and_then(Result::ok);
        let by = |before: u64, code: u32| coded(before, code).and_then(Result::ok).map(|crash| crash.place);
        // Of a game before, whatever its time.
        add(&(entry(1, "a.dll+0x1") + "  #0  a.dll+0x1\n\n"));
        let before = crashes_written(&config);
        assert_eq!((said(before, "a.dll+0x1"), coded(before, 0xC000_0005)), (None, None), "nothing was written: nothing is said");
        // This one crashed as it left and never got to its calls; the game begun anew crashed elsewhere. leonida.exe tells of the first.
        add(&entry(2, "a.dll+0x2"));
        add(&(entry(3, "b.dll+0x3") + "  #0  b.dll+0x3\n\n"));
        assert_eq!(of(before, "a.dll+0x2").unwrap().frames, [""; 0]);
        assert_eq!(of(before, "b.dll+0x3").unwrap().frames, ["#0  b.dll+0x3"]);
        assert_eq!(by(before, 0xC000_0005).as_deref(), Some("a.dll+0x2"));
        // It ended in another way: a lost card, or at a place no entry has. No crash is named for it.
        assert_eq!((by(before, 0x887A_0005), of(before, "c.dll+0x2"), of(before, "a.dll+0x1"), of(before, "a.dll+0x3")), (None, None, None, None));
        // But that there was one is said.
        assert_eq!((coded(before, 0x887A_0005), said(before, "c.dll+0x2")), (Some(Err(ANOTHER)), Some(Err(ANOTHER))));
        // Two threads crashed together: the calls of the first come behind the beginning of the second, and are nobody's then.
        add(&(entry(4, "d.dll+0x4") + &entry(4, "e.dll+0x5") + "  #0  d.dll+0x4\n  #1  d.dll+0x44\n\n  #0  e.dll+0x5\n  #1  e.dll+0x55\n\n"));
        assert_eq!(of(before, "d.dll+0x4").unwrap().frames, [""; 0]);
        assert_eq!(of(before, "e.dll+0x5").unwrap().frames, ["#0  e.dll+0x5", "#1  e.dll+0x55"]);
        // The other way round: the calls of the second end with its entry, and those of the first behind them are nobody's, though there are more.
        add(&(entry(7, "h.dll+0x7") + &entry(7, "i.dll+0x8") + "  #0  i.dll+0x8\n  #1  i.dll+0x88\n\n  #0  h.dll+0x7\n  #1  h.dll+0x77\n  #2  h.dll+0x777\n\n"));
        assert_eq!(of(before, "i.dll+0x8").unwrap().frames, ["#0  i.dll+0x8", "#1  i.dll+0x88"]);
        assert_eq!(of(before, "h.dll+0x7").unwrap().frames, [""; 0]);
        // Behind a stop, and only there, the place may be told as the next one.
        add(&begins(5, "0x80000003", "f.dll+0xf"));
        assert_eq!((of(before, "f.dll+0x10").unwrap().place.as_str(), of(before, "a.dll+0x3")), ("f.dll+0xf", None));
        assert_eq!(by(before, 0x8000_0003).as_deref(), Some("f.dll+0xf"));
        // The file was thrown away while the game ran.
        fs::write(&file, entry(6, "g.dll+0x1")).unwrap();
        assert!(of(before, "g.dll+0x1").is_some());
    }

    /// A number that was cut off is another number.
    #[test]
    fn an_entry_that_was_cut_off_gives_its_whole_lines() {
        let whole = format!("unix time 7, process 3\nmandy: unhandled exception 0xc0000005 at a.dll+0x1234\n  {RAX}\n  {R8}\n  #0  a.dll+0x1234\n  #1  b.dll+0x5678\n");
        let lines = |text: &str| crash_in(text).map_or(0, |crash| crash.told().count());
        assert_eq!(lines(&whole), 5);
        for cut in 0..whole.len() {
            let had = whole[..cut].matches('\n').count().saturating_sub(1);
            assert_eq!(lines(&whole[..cut]), had, "{cut}");
        }
        // The registers stand together, or not at all where one is not a number.
        let odd = whole.replace("rcx 0x0", "rcx the");
        assert_eq!(crash_in(&odd).unwrap().registers, [R8]);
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
