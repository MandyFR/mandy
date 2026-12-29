//! A Mac's memory before a start. The card has none of its own there: what other programs hold is missing in the picture, and the
//! game keeps fewer textures for it. So those that hold much of it are named when it is short, and are asked to quit if the player
//! picks them: the way their own menu does it, so that one with unsaved work asks about that. None is ended by force.

use std::collections::HashMap;

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hungry {
    /// Bytes nobody has now, and those the game would take.
    free: u64,
    wants: u64,
    /// Those that hold the most first.
    apps: Vec<App>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pid: u32,
    name: String,
    /// With all it started.
    bytes: u64,
}

/// Less than this is not worth a word, and so many are named at the most.
const LITTLE: u64 = 400 << 20;
/// Of a small Mac so large a part is.
const MUCH: u64 = 64;
const MOST: usize = 8;

/// A process as `ps` and `top` have it.
#[derive(Debug, PartialEq)]
struct Process {
    pid: u32,
    parent: u32,
    program: String,
    bytes: u64,
}

/// What the game takes of a Mac with `all` of its memory, the card's textures and its own together: 21 GiB of 36 on an M4 Max, Series X. A
/// smaller one gives it less, for the engine leaves others an eighth and more.
fn wants(all: u64) -> u64 {
    (21 << 30).min(all / 4 * 3)
}

/// What an app of a Mac with `all` of its memory has to hold to be named.
fn little(all: u64) -> u64 {
    LITTLE.min(all / MUCH)
}

/// `top`'s sizes: `6753M`, `1.5G`, with `+` or `-` behind them where they changed.
fn bytes_of(word: &str) -> Option<u64> {
    let word = word.trim_end_matches(['+', '-']);
    let (number, unit) = word.split_at_checked(word.len().checked_sub(1)?)?;
    let shift = match unit {
        "B" => 0,
        "K" => 10,
        "M" => 20,
        "G" => 30,
        _ => return None,
    };
    let number: f64 = number.parse().ok()?;
    Some((number * f64::from(1u32 << shift)) as u64)
}

/// What is free of `vm_stat`'s, as the engine counts it (`render/limit.rs`): what nobody has, and what macOS gives away first.
fn free_of(vm_stat: &str) -> Option<u64> {
    let page: u64 = vm_stat.split_once("page size of ")?.1.split_whitespace().next()?.parse().ok()?;
    let pages = |name: &str| -> Option<u64> { vm_stat.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?.trim().trim_end_matches('.').parse().ok() };
    Some((pages("Pages free")? + pages("Pages inactive")? + pages("Pages speculative")?) * page)
}

/// Of `ps -axo pid=,ppid=,comm=` and `top -l 1 -stats pid,mem`: the first knows the programs, the second what they hold, packed away or not.
fn processes_of(ps: &str, top: &str) -> Vec<Process> {
    let holds: HashMap<u32, u64> = top
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.parse().ok()?, bytes_of(words.next()?)?))
        })
        .collect();
    let process = |line: &str| {
        let (pid, rest) = line.trim_start().split_once(' ')?;
        let (parent, program) = rest.trim_start().split_once(' ')?;
        let pid = pid.parse().ok()?;
        Some(Process { pid, parent: parent.parse().ok()?, program: program.trim().to_owned(), bytes: holds.get(&pid).copied().unwrap_or(0) })
    };
    ps.lines().filter_map(process).collect()
}

/// What each of `apps`, by its process and folder, holds of the memory: whatever runs out of its folder, else what the nearest of those that
/// started it is part of.
fn held(apps: &[(u32, String)], all: &[Process]) -> HashMap<u32, u64> {
    /// No program is started through so many others.
    const DEEP: usize = 32;
    let by_pid: HashMap<u32, &Process> = all.iter().map(|process| (process.pid, process)).collect();
    let part_of = |process: &Process| apps.iter().find(|(pid, folder)| *pid == process.pid || process.program.strip_prefix(folder.as_str()).is_some_and(|rest| rest.starts_with('/'))).map(|app| app.0);
    let mut held = HashMap::new();
    for process in all {
        let mut line = std::iter::successors(Some(process), |process| by_pid.get(&process.parent).copied()).take(DEEP);
        if let Some(app) = line.find_map(part_of) {
            *held.entry(app).or_default() += process.bytes;
        }
    }
    held
}

fn named(free: u64, wants: u64, little: u64, mut apps: Vec<App>) -> Option<Hungry> {
    apps.retain(|app| app.bytes >= little);
    apps.sort_by_key(|app| std::cmp::Reverse(app.bytes));
    apps.truncate(MOST);
    (free < wants && !apps.is_empty()).then_some(Hungry { free, wants, apps })
}

/// The programs with a window of their own, without the Finder and Mandy.
#[cfg(target_os = "macos")]
fn running() -> Vec<(objc2::rc::Retained<objc2_app_kit::NSRunningApplication>, App, String)> {
    use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
    let us = NSRunningApplication::currentApplication();
    let of = |app: objc2::rc::Retained<NSRunningApplication>| {
        let finder = app.bundleIdentifier().is_some_and(|id| id.to_string() == "com.apple.finder");
        if app == us || finder || app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            return None;
        }
        let (name, folder) = (app.localizedName()?.to_string(), app.bundleURL()?.path()?.to_string());
        let pid = u32::try_from(app.processIdentifier()).ok()?;
        Some((app, App { pid, name, bytes: 0 }, folder))
    };
    NSWorkspace::sharedWorkspace().runningApplications().to_vec().into_iter().filter_map(of).collect()
}

/// Who holds much of the memory, if the game would be short of it; none where the system does not say.
#[cfg(target_os = "macos")]
pub fn look() -> Option<Hungry> {
    use crate::mac::asked;
    let free = free_of(&asked("/usr/bin/vm_stat", &[])?)?;
    let wants = wants(crate::mac::this_mac().1);
    if free >= wants { None } else { who(free, wants) }
}

#[cfg(target_os = "macos")]
fn who(free: u64, wants: u64) -> Option<Hungry> {
    use crate::mac::asked;
    let all = processes_of(&asked("/bin/ps", &["-axwwo", "pid=,ppid=,comm="])?, &asked("/usr/bin/top", &["-l", "1", "-stats", "pid,mem"])?);
    let running: Vec<(App, String)> = running().into_iter().map(|(_, app, folder)| (app, folder)).collect();
    let folders: Vec<(u32, String)> = running.iter().map(|(app, folder)| (app.pid, folder.clone())).collect();
    let held = held(&folders, &all);
    named(free, wants, little(crate::mac::this_mac().1), running.into_iter().map(|(app, _)| App { bytes: held.get(&app.pid).copied().unwrap_or(0), ..app }).collect())
}

/// Asks those of `pids` to quit, and waits a while: the names of those that are still there. (One with unsaved work asks the player about it.)
#[cfg(target_os = "macos")]
pub fn quit(pids: &[u32]) -> Vec<String> {
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);
    let asked: Vec<_> = running().into_iter().filter(|(_, app, _)| pids.contains(&app.pid)).collect();
    for (app, ..) in &asked {
        app.terminate();
    }
    let began = std::time::Instant::now();
    loop {
        let left: Vec<String> = asked.iter().filter(|(app, ..)| !app.isTerminated()).map(|(_, app, _)| app.name.clone()).collect();
        if left.is_empty() || began.elapsed() >= PATIENCE {
            return left;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[cfg(not(target_os = "macos"))]
pub fn look() -> Option<Hungry> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn quit(_pids: &[u32]) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;

    #[test]
    fn the_game_takes_what_it_was_seen_to_and_less_of_a_small_mac() {
        assert_eq!([36, 128, 24, 16].map(|all| wants(all * GIB) / GIB), [21, 21, 18, 12]);
        // (A browser with a few pages open held less than 400 MiB on a Mac with 16 GB, and was not named.)
        assert_eq!([36, 128, 24, 16].map(|all| little(all * GIB) / MIB), [400, 400, 384, 256]);
    }

    #[test]
    fn what_the_system_says_is_read() {
        assert_eq!(["6753M", "1018M+", "12G", "548K-", "1.5G", "0B"].map(bytes_of), [Some(6753 * MIB), Some(1018 * MIB), Some(12 * GIB), Some(548 << 10), Some(3 * GIB / 2), Some(0)]);
        assert_eq!(["", "M", "N/A"].map(bytes_of), [None; 3]);
        let said = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                                  1240721.\nPages active:                                 312725.\n\
                    Pages inactive:                               236527.\nPages speculative:                             76292.\nPages wired down:                             193620.\n";
        assert_eq!(free_of(said), Some((1_240_721 + 236_527 + 76_292) * 16384));
        assert_eq!(free_of("nothing of the kind"), None);
        let ps = "  501     1 /Applications/Some Browser.app/Contents/MacOS/Some Browser\n  502   501 /Applications/Some Browser.app/Contents/Frameworks/Helper.app/Contents/MacOS/Helper\n    7     1 /usr/libexec/one\n";
        let top = "Processes: 3 total\nPhysMem: 20G used\n\nPID    MEM\n502    2048M\n501    300M+\n";
        let all = processes_of(ps, top);
        assert_eq!(all.len(), 3);
        assert_eq!(all[1], Process { pid: 502, parent: 501, program: "/Applications/Some Browser.app/Contents/Frameworks/Helper.app/Contents/MacOS/Helper".into(), bytes: 2 * GIB });
        assert_eq!(all[2].bytes, 0, "one that top did not see");
    }

    /// A browser is a dozen processes, and what runs in a terminal is the terminal's: they go with it.
    #[test]
    fn an_app_holds_what_it_started_and_what_lies_in_it() {
        let of = |pid, parent, program: &str, bytes| Process { pid, parent, program: program.into(), bytes };
        let all = [
            of(1, 0, "/sbin/launchd", 1000),
            of(10, 1, "/Applications/A.app/Contents/MacOS/A", 1),
            // (Started by the system for it.)
            of(11, 1, "/Applications/A.app/Contents/XPCServices/B.xpc/Contents/MacOS/B", 2),
            of(12, 10, "/bin/zsh", 4),
            of(13, 12, "/usr/local/bin/tool", 8),
            of(20, 1, "/Applications/A.app 2.app/Contents/MacOS/C", 16),
            of(21, 10, "/Applications/A.app 2.app/Contents/MacOS/C", 32),
            of(30, 1, "/usr/libexec/other", 64),
            // (Two that say they started each other: ps looked in between.)
            of(40, 41, "/x", 128),
            of(41, 40, "/y", 256),
        ];
        let apps = [(10, "/Applications/A.app".to_owned()), (20, "/Applications/A.app 2.app".to_owned())];
        let held = held(&apps, &all);
        assert_eq!((held[&10], held[&20], held.len()), (1 + 2 + 4 + 8, 16 + 32, 2));
    }

    /// What it finds on this Mac, for the eye: `cargo test hungry -- --ignored --nocapture`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "looks at the Mac it runs on"]
    fn who_holds_the_memory_here() {
        let began = std::time::Instant::now();
        let said = who(0, u64::MAX).expect("somebody");
        println!("{:?}: {:.1} GiB free", began.elapsed(), free_of(&crate::mac::asked("/usr/bin/vm_stat", &[]).unwrap()).unwrap() as f64 / GIB as f64);
        said.apps.iter().for_each(|app| println!("{:>7.1} GiB {} ({})", app.bytes as f64 / GIB as f64, app.name, app.pid));
    }

    #[test]
    fn they_are_named_only_when_memory_is_short_and_one_holds_much() {
        let app = |pid: u32, bytes| App { pid, name: format!("app {pid}"), bytes };
        let some = || vec![app(1, 500 * MIB), app(2, 100 * MIB), app(3, 3 * GIB)];
        assert_eq!(named(22 * GIB, 21 * GIB, LITTLE, some()), None);
        let said = named(12 * GIB, 21 * GIB, LITTLE, some()).expect("it is short");
        assert_eq!((said.free, said.wants, said.apps), (12 * GIB, 21 * GIB, vec![app(3, 3 * GIB), app(1, 500 * MIB)]));
        assert_eq!(named(12 * GIB, 21 * GIB, LITTLE, vec![app(2, 100 * MIB)]), None, "nothing to be had");
        assert_eq!(named(GIB, 21 * GIB, LITTLE, (0..20).map(|n| app(n, GIB)).collect()).expect("many").apps.len(), MOST);
    }
}
