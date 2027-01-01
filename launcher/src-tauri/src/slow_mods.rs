//! What the mods' own logs say of slowness, for a bug report (`report.rs`): VISE's names the plugin a long frame went to, and ViceHook's
//! one that takes too much of every frame. The game's log cannot. Those lines and nothing else of the two files, for the rest may have
//! things of the player's, or of others, that `scrub.rs` knows nothing of; these go through it as the whole report does.
//!
//! That there is none does not say that no mod was slow. ViceHook names a plugin once, when it takes more than 5 ms on the average of some
//! thirty frames: one that holds up a single frame now and then, by less than some 150 ms, is not in its log.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, SystemTime},
};

use regex::Regex;

use crate::{diagnostics, message};

/// The most lines, of all logs together.
const LINES: usize = 20;
/// What is read of the end of a log.
const READ: u64 = 4 << 20;

/// A line on slowness, from its first character to its last, in one of the forms the two programs write. A report is shown to others, and
/// scripts, other mods and what players say may be in these logs with the same words: what fits no form stays out, for a line too few costs
/// less than somebody's words in a report. Nothing in a form is free but numbers and a name, and a name has no bracket, colon, comma,
/// slash or `@` in it and 63 characters at the most, as VISE's have.
///
/// - `perf hitch`, with up to three plugins or none: read in VISE 1.2.2. Nobody here has seen a real one.
/// - `plugin`: seen in a real log of ViceHook 0.31.0.
/// - `Lua mod` and `events` (ViceHook's own work, which comes again and again): read in ViceHook 0.31.0, not seen in a log.
///
/// The lines of VISE 1.2.5 and ViceHook 0.39.0 begin as these do; none on slowness was seen of them.
static SLOW: LazyLock<Regex> = LazyLock::new(|| {
    // (The last ones show nothing, or turn what follows round. Said one by one, and no `\d`: with all of Unicode's the pattern is too large.)
    const NAME: &str = r#"[^\x00-\x1f\x7f-\x9f\[\](){}<>,:;/\\@"\x{ad}\x{200b}-\x{200f}\x{2028}-\x{202e}\x{2060}-\x{206f}\x{feff}]{1,63}"#;
    const TAKES: &str = r"takes [0-9]{1,6}[.,][0-9] ms a frame \(over [0-9]{1,4} ms\): the game may stutter";
    let vise = format!(r"perf hitch: severe [0-9]{{1,12}}us(?: top {NAME} [0-9]{{1,12}}us(?:, {NAME} [0-9]{{1,12}}us){{0,2}})?");
    let hook = [
        format!(r"plugin {NAME}\.(?:asi|ASI) {TAKES} \(console: perf\)"),
        format!("ViceMenu: Lua mod {NAME} {TAKES}"),
        r"events: the mission check took [0-9]{1,6} ms \(it searches the script heaps\): one every [0-9]{1,4}[.,][0-9] s from now".to_owned(),
    ]
    .join("|");
    let time = "[0-9]{2}:[0-9]{2}:[0-9]{2}[.][0-9]{3}";
    Regex::new(&format!(r"^(?:\[(?:INFO|WARN)\] ({vise})|\[({time})\] ({hook}))$")).expect("a pattern of this file")
});

/// The last such lines of the game that `leonida_exe` began at `began` (as a log writes a time), each behind its log's name.
/// Nothing of a log that is not there, that another program keeps to itself, or that was last written before that game.
pub fn lines(leonida_exe: &Path, began: &str) -> Vec<String> {
    of(leonida_exe, env::var_os("LOCALAPPDATA").map(PathBuf::from).as_deref(), began)
}

fn of(leonida_exe: &Path, local: Option<&Path>, began: &str) -> Vec<String> {
    let (Some(program), Some(began)) = (leonida_exe.parent(), moment(began)) else { return Vec::new() };
    let mut said: Vec<Vec<String>> = logs(program, local).iter().map(|log| slow(log, began)).collect();
    // (The fullest log gives way: one that says little keeps all of it.)
    while said.iter().map(Vec::len).sum::<usize>() > LINES
        && let Some(fullest) = said.iter_mut().max_by_key(|lines| lines.len())
    {
        fullest.remove(0);
    }
    said.concat()
}

/// Where the two are, each file once. ViceHook's is beside its library: in a folder with mods (`apps/leonida/src/mod_files.rs`, `dirs`), in
/// VISE's folder there, or beside `leonida.exe`. VISE's is in its own folder, beside `leonida.exe` if it lies there, or in the player's
/// where it may not write to either.
fn logs(program: &Path, local: Option<&Path>) -> Vec<PathBuf> {
    let above = program.parent().map(|dir| dir.join("mods"));
    let mods: Vec<PathBuf> = above.into_iter().chain([program.join("mods")]).chain(local.map(|dir| dir.join("leonida").join("mods"))).collect();
    let vise = mods.iter().map(|dir| dir.join("vise")).chain([program.to_owned()]);
    let hook = mods.iter().cloned().chain(vise.clone()).map(|dir| dir.join("ViceHook.log"));
    let core = vise.clone().chain(local.map(|dir| dir.join("VISE"))).map(|dir| dir.join("vise.log"));
    let mut known = HashSet::new();
    hook.chain(core).filter(|log| fs::canonicalize(log).is_ok_and(|file| known.insert(file))).collect()
}

/// The last lines of `log` on slowness. (Both programs empty their log as they begin: one that was written to since `began` is of that game, or
/// of one that was begun later without the launcher.)
fn slow(log: &Path, began: SystemTime) -> Vec<String> {
    if !fs::metadata(log).and_then(|log| log.modified()).is_ok_and(|written| written >= began) {
        return Vec::new();
    }
    let (Some(text), Some(name)) = (diagnostics::read_tail(log, READ), log.file_name()) else { return Vec::new() };
    let name = name.to_string_lossy();
    // (No bracket first: to `report_log.rs` such lines are all alike. ViceHook's time is the PC's own, all others in a report are UTC.)
    let line = |line: &str| {
        let said = SLOW.captures(line)?;
        Some(match (said.get(1), said.get(2), said.get(3)) {
            (None, Some(time), Some(said)) => format!("{name} {} (local time): {}", time.as_str(), said.as_str()),
            (said, ..) => format!("{name}: {}", said?.as_str()),
        })
    };
    let mut lines: Vec<String> = text.lines().filter_map(line).collect();
    lines.split_off(lines.len().saturating_sub(LINES))
}

/// `2026-12-28T17:35:47.850154Z`, in whole seconds.
fn moment(time: &str) -> Option<SystemTime> {
    let (date, clock) = time.strip_suffix('Z')?.split_once('T')?;
    let (year, month, day) = message::parse_day(date)?;
    let mut parts = clock.split('.').next()?.split(':').map(|part| part.parse::<u64>().ok());
    let (hours, minutes, seconds) = (parts.next()??, parts.next()??, parts.next()??);
    let days = u64::try_from(message::days(year, month, day)).ok()?;
    // (Any word of a log's line may look like a time.)
    (hours < 24 && minutes < 60 && seconds < 61).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(days * 86_400 + hours * 3600 + minutes * 60 + seconds))
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        time::{Duration, SystemTime},
    };

    use super::*;

    /// The game of these tests began an hour ago, so a file written now is of it.
    fn began() -> String {
        let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() - 3600;
        written(secs)
    }

    /// `2027-01-01T03:04:05.000000Z` of so many seconds since 1970.
    fn written(secs: u64) -> String {
        let (mut day, clock) = (secs / 86_400, secs % 86_400);
        let leap = |year: u64| year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let mut year = 1970;
        while day >= 365 + u64::from(leap(year)) {
            day -= 365 + u64::from(leap(year));
            year += 1;
        }
        let mut month = 0;
        let days = [31, 28 + u64::from(leap(year)), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        while day >= days[month] {
            day -= days[month];
            month += 1;
        }
        format!("{year}-{:02}-{:02}T{:02}:{:02}:{:02}.000000Z", month + 1, day + 1, clock / 3600, clock / 60 % 60, clock % 60)
    }

    /// Mandy's folder with these files: where its `leonida.exe` is.
    fn mandy(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let exe = dir.path().join("bin").join("leonida.exe");
        (dir, exe)
    }

    const VISE: &str = "mods/vise/vise.log";
    const HOOK: &str = "mods/ViceHook.log";
    const HITCH: &str = "[WARN] perf hitch: severe 20000us top a 20000us\n";

    /// ViceHook's line on a plugin, and as it is taken.
    fn hook(plugin: &str) -> (String, String) {
        let said = format!("plugin {plugin} takes 6.0 ms a frame (over 5 ms): the game may stutter (console: perf)");
        (format!("[16:57:06.755] {said}\r\n"), format!("ViceHook.log 16:57:06.755 (local time): {said}"))
    }

    /// As VISE 1.2.2 and ViceHook 0.31.0 write them.
    #[test]
    fn only_what_they_say_of_slowness_is_taken() {
        let vise = "[INFO] matched target image: build='1.0.2.1'\n[WARN] perf hitch: severe 92123us top vise-luau 90000us, VImenu 2100us, My Cars 20us\n\
                    [INFO] perf hitch: severe 17000us\n[ERROR] last words\n";
        let hook = "[16:56:11.258] ViceHook 0.31.0 (release d6e64257) in C:\\Users\\Jane\\mods\r\n\
                    [16:57:06.755] plugin VImenu.asi takes 5.2 ms a frame (over 5 ms): the game may stutter (console: perf)\r\n\
                    [16:57:07.001] ViceMenu: Lua mod My Cars takes 12.0 ms a frame (over 8 ms): the game may stutter\r\n\
                    [16:57:08.000] events: the mission check took 92 ms (it searches the script heaps): one every 2.0 s from now\r\n[16:57:09.000] it takes 3 ms\r\n";
        let (_dir, exe) = mandy(&[(VISE, vise), (HOOK, hook)]);
        assert_eq!(
            of(&exe, None, &began()),
            [
                "ViceHook.log 16:57:06.755 (local time): plugin VImenu.asi takes 5.2 ms a frame (over 5 ms): the game may stutter (console: perf)",
                "ViceHook.log 16:57:07.001 (local time): ViceMenu: Lua mod My Cars takes 12.0 ms a frame (over 8 ms): the game may stutter",
                "ViceHook.log 16:57:08.000 (local time): events: the mission check took 92 ms (it searches the script heaps): one every 2.0 s from now",
                "vise.log: perf hitch: severe 92123us top vise-luau 90000us, VImenu 2100us, My Cars 20us",
                "vise.log: perf hitch: severe 17000us",
            ]
        );
    }

    /// What a script, a plugin or a player says in the same log is theirs, whatever its words: a report is shown to others, and `scrub.rs` knows
    /// nobody but this player.
    #[test]
    fn the_words_of_others_stay_where_they_are() {
        const SLOW: &str = "takes 20.0 ms a frame (over 5 ms): the game may stutter";
        let long = "x".repeat(65);
        let others = [
            "[INFO] chat Jane: my PC takes 20 ms a frame, call me on 06 12 34 56 78".to_owned(),
            format!("[INFO] chat Jane: my PC {SLOW}"),
            format!("[INFO] [boats] Jane's boat {SLOW}"),
            format!("[16:57:06.755] [Chat.asi] Jane: my plugin {SLOW}"),
            format!("[16:57:06.755] ViceMenu: Jane {SLOW}"),
            "[INFO] perf hitch: Jane says so".to_owned(),
            "[INFO] Jane says perf hitch: severe 20000us top a 20000us".to_owned(),
            // Behind the form, in front of it, and inside.
            "Jane: [WARN] perf hitch: severe 20000us top a 20000us".to_owned(),
            format!("Jane: [16:57:06.755] plugin a.asi {SLOW} (console: perf)"),
            "[16:57:06.755] events: the mission check took 92 ms (Jane says so): one every 2.0 s from now".to_owned(),
            "[WARN] perf hitch: severe 20000us top a 20000us, says Jane".to_owned(),
            "[WARN] perf hitch: severe 20000us, says Jane".to_owned(),
            "[WARN] perf hitch: severe 20000us top a 20000us, b 1us, c 1us, d 1us".to_owned(),
            format!("[16:57:06.755] plugin a.asi {SLOW} (console: perf), says Jane"),
            format!("[16:57:06.755] plugin a.asi {SLOW} says Jane"),
            format!("[16:57:06.755] Jane: plugin a.asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] ViceMenu: Lua mod a {SLOW}, says Jane"),
            "[16:57:06.755] events: the mission check took 92 ms (Jane)".to_owned(),
            "[16:57:06.755] events: the mission check took 92 ms (it searches the script heaps): one every 2.0 s from now, says Jane".to_owned(),
            "[Jane] perf hitch: severe 20000us top a 20000us".to_owned(),
            "[WARN] perf hitch: Jane 20000us top a 20000us".to_owned(),
            // Where a number stands there is a number.
            "[16:57:06.755] plugin a.asi takes 20.0 ms a frame (over what Jane allows, 5 ms): the game may stutter (console: perf)".to_owned(),
            "[16:57:06.755] plugin a.asi takes, says Jane, 20.0 ms a frame (over 5 ms): the game may stutter (console: perf)".to_owned(),
            format!("[Jane] plugin a.asi {SLOW} (console: perf)"),
            "[16:57:06.755] events: the mission check took, says Jane, 92 ms (it searches the script heaps): one every 2.0 s from now".to_owned(),
            "[16:57:06.755] events: the mission check took 92 ms (it searches the script heaps): one every, says Jane, 2.0 s from now".to_owned(),
            // Where a name stands there is a name, and no sentence, place or address.
            format!("[16:57:06.755] plugin of Jane and Bob {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin Jane Doe\\a.asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin Jane Doe/a.asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin jane@example.com.asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin a (call Jane).asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin Jane: a.asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin C:\\Users\\Jane\\a.asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin jane@example.com {SLOW} (console: perf)"),
            format!("[16:57:06.755] plugin {long}.asi {SLOW} (console: perf)"),
            format!("[16:57:06.755] ViceMenu: Lua mod {long} {SLOW}"),
            format!("[16:57:06.755] ViceMenu: Lua mod [a] {SLOW}"),
            format!("[16:57:06.755] ViceMenu: Lua mod a\u{202e}b {SLOW}"),
            format!("[WARN] perf hitch: severe 20000us top {long} 20000us"),
            "[WARN] perf hitch: severe 20000us top [a] 20000us".to_owned(),
        ];
        for line in &others {
            for log in [VISE, HOOK] {
                let (_dir, exe) = mandy(&[(log, &format!("{line}\r\n{line}\n"))]);
                assert_eq!(of(&exe, None, &began()), [""; 0], "{line}");
            }
        }
    }

    /// A name as long as VISE's may be is taken, in each form that has one, and none that is longer or has a sign in it that no name needs.
    #[test]
    fn a_name_is_short_and_plain() {
        let taken = |name: &str| {
            let vise = format!("[WARN] perf hitch: severe 9us top {name} 9us\n[WARN] perf hitch: severe 9us top a 8us, {name} 1us\n");
            let lua = format!("[16:57:06.755] ViceMenu: Lua mod {name} takes 12.0 ms a frame (over 8 ms): the game may stutter\n");
            let (_dir, exe) = mandy(&[(VISE, &vise), (HOOK, &format!("{}{lua}", hook(&format!("{name}.asi")).0))]);
            of(&exe, None, &began()).len()
        };
        for name in ["a", "My Cars 1.2", "J\u{f6}rg's", "\u{65e5}\u{672c}", "x+y_z-1 & co", &"x".repeat(63)] {
            assert_eq!(taken(name), 4, "{name}");
        }
        assert_eq!((taken(""), taken(&"x".repeat(64))), (0, 0));
        for sign in "@\"/\\;:,><}{)(][\t\u{1}\u{7f}\u{85}\u{ad}\u{200b}\u{200f}\u{2028}\u{202e}\u{2060}\u{2066}\u{feff}".chars() {
            assert_eq!(taken(&format!("a{sign}b")), 0, "{sign:?}");
        }
    }

    #[test]
    fn each_place_they_write_to_is_looked_at() {
        let (line, said) = hook("a.asi");
        let hitch = "vise.log: perf hitch: severe 20000us top a 20000us";
        for (place, text, said) in [
            ("bin/vise.log", HITCH, hitch),
            ("bin/mods/vise/vise.log", HITCH, hitch),
            (VISE, HITCH, hitch),
            ("bin/ViceHook.log", &line, &said),
            (HOOK, &line, &said),
            ("bin/mods/ViceHook.log", &line, &said),
            ("mods/vise/ViceHook.log", &line, &said),
            ("bin/mods/vise/ViceHook.log", &line, &said),
        ] {
            let (_dir, exe) = mandy(&[(place, text)]);
            assert_eq!(of(&exe, None, &began()), [said], "{place}");
        }
        // In the player's own folder: the third one with mods, and where VISE writes when it may not beside itself.
        for place in ["local/leonida/mods/vise/vise.log", "local/VISE/vise.log"] {
            let (dir, exe) = mandy(&[(place, HITCH)]);
            assert!(of(&exe, None, &began()).is_empty());
            assert_eq!(of(&exe, Some(&dir.path().join("local")), &began()).len(), 1, "{place}");
        }
    }

    /// Mandy may lie in the player's own folder: then the mods above `leonida.exe` are the third ones, too.
    #[test]
    fn a_log_that_is_reached_by_two_ways_is_read_once() {
        let (dir, _) = mandy(&[("local/leonida/mods/vise/vise.log", HITCH), ("local/leonida/mods/ViceHook.log", &hook("a.asi").0)]);
        let local = dir.path().join("local");
        let exe = local.join("leonida").join("bin").join("leonida.exe");
        assert_eq!(of(&exe, Some(&local), &began()).len(), 2);
    }

    #[test]
    fn without_mods_and_without_such_lines_there_is_nothing() {
        for files in [&[][..], &[("mods/other.dll", "")], &[(VISE, ""), (HOOK, "")], &[(VISE, "[INFO] all is well\n")], &[("mods/vise/vise.log/a", HITCH)]] {
            let (_dir, exe) = mandy(files);
            assert!(of(&exe, None, &began()).is_empty(), "{files:?}");
        }
        assert!(of(Path::new(""), None, &began()).is_empty(), "no leonida.exe chosen");
    }

    /// Both programs empty their log as they begin: one that was last written before this game is of an older one.
    #[test]
    fn a_log_of_an_older_game_says_nothing_of_this_one() {
        let (dir, exe) = mandy(&[(VISE, HITCH), (HOOK, &hook("a.asi").0)]);
        let began = began();
        assert_eq!(of(&exe, None, &began).len(), 2);
        let log = fs::File::options().write(true).open(dir.path().join(VISE)).unwrap();
        log.set_modified(SystemTime::now() - Duration::from_secs(3700)).unwrap();
        assert_eq!(of(&exe, None, &began), [hook("a.asi").1]);
        log.set_modified(SystemTime::now() - Duration::from_secs(3500)).unwrap();
        assert_eq!(of(&exe, None, &began).len(), 2);
        assert_eq!(moment("2026-12-28T17:35:47.850154Z"), Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_479_347)));
        for unknown in ["", "yesterday", "2027-01-01", "2027-01-01T03:04Z", "2027-13-01T03:04:05Z", "2027-01-01T03:04:05"] {
            assert!(of(&exe, None, unknown).is_empty(), "{unknown}");
        }
        for never in ["24:04:05", "18446744073709551615:04:05", "03:60:05", "03:04:61"] {
            assert_eq!(moment(&format!("2027-01-01T{never}Z")), None, "{never}");
        }
    }

    /// Of a long file the last twenty are taken. What stands before its last megabytes is not read.
    #[test]
    fn of_a_long_log_the_last_ones_are_taken() {
        let hitch = |n: usize| format!("[WARN] perf hitch: severe {n}us top a {n}us\n");
        let many: String = (0..30).map(hitch).collect();
        let other = "[INFO] a line that says nothing of it\n";
        let long = format!("{}{many}{}", other.repeat((5 << 20) / other.len()), other.repeat(1000));
        let (dir, exe) = mandy(&[(VISE, &long)]);
        let (began, said) = (began(), |n: usize| format!("vise.log: perf hitch: severe {n}us top a {n}us"));
        assert_eq!(of(&exe, None, &began), (10..30).map(said).collect::<Vec<_>>());
        fs::write(dir.path().join(VISE), format!("{}{}", hitch(1), other.repeat((5 << 20) / other.len()))).unwrap();
        assert!(of(&exe, None, &began).is_empty(), "before the last megabytes");
        // Wherever it is cut, in the middle of a letter as well.
        for more in ["", "x"] {
            fs::write(dir.path().join(VISE), format!("{}{more}\n{many}", "\u{e9}".repeat(3 << 20))).unwrap();
            assert_eq!(of(&exe, None, &began).len(), 20);
        }
    }

    /// Twenty together: one log that says little leaves its room to the other.
    #[test]
    fn two_logs_share_the_twenty() {
        let vise = |lines: usize| (0..lines).map(|n| format!("[WARN] perf hitch: severe {n}us top a {n}us\n")).collect::<String>();
        let slow = |lines: usize| (0..lines).map(|n| hook(&format!("{n}.asi")).0).collect::<String>();
        for (of_hook, of_vise, first, second) in [(1, 30, 1, 19), (30, 1, 19, 1), (30, 30, 10, 10), (7, 8, 7, 8), (0, 30, 0, 20), (12, 9, 11, 9)] {
            let (_dir, exe) = mandy(&[(HOOK, &slow(of_hook)), (VISE, &vise(of_vise))]);
            let said = of(&exe, None, &began());
            let of_log = |name: &str| said.iter().filter(|line| line.starts_with(name)).count();
            assert_eq!((of_log("ViceHook.log "), of_log("vise.log: ")), (first, second), "{of_hook} and {of_vise}");
            // The last ones of each.
            assert!(first == 0 || said[first - 1] == hook(&format!("{}.asi", of_hook - 1)).1);
            assert!(said.last().unwrap().ends_with(&format!(" {}us", of_vise - 1)));
        }
    }

    /// The mod has its log open for as long as the game runs; a program that lets nobody else read keeps it to itself.
    #[cfg(windows)]
    #[test]
    fn a_log_in_use_is_read_or_left_out() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, exe) = mandy(&[(VISE, HITCH)]);
        let (log, began) = (dir.path().join(VISE), began());
        let writes = fs::OpenOptions::new().append(true).share_mode(3).open(&log).unwrap();
        assert_eq!(of(&exe, None, &began).len(), 1);
        drop(writes);
        let alone = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&log).unwrap();
        assert!(of(&exe, None, &began).is_empty());
        drop(alone);
        assert_eq!(of(&exe, None, &began).len(), 1);
    }
}
