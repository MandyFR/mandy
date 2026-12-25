//! The copies of the title's saves made before each session: `<online>\saves-<date>`.
//!
//! What a session does to a save stays in it, so a player must find the one of before. What the title itself writes and reads
//! is left alone here: its saves are only read, with none being written meanwhile (`xgamesave::copy_saves`), and what takes
//! time, the disk or another program, comes after that.
//!
//! An antivirus, or a program that copies files elsewhere, looks at new files right as they are written. Windows then renames
//! no folder they are in, and one of them may be gone after the look. So a copy is made under another name; it has its own
//! once nobody holds it, is counted again then, and only after that does an older one go.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The newest copies kept, whatever their day; and of how many days the first one of each and the last. The first is from
/// before all that was played with others that day, however often the player left and joined again. The last is that for the
/// next day too, as long as nothing was saved in between: no other copy is made then. A day is one on which a copy was made,
/// so that who does not play for a week finds theirs. Eighteen are kept at the most, the newest being the last of its day,
/// each as large as the saves: about 0.6 MB for one autosave (with the one before it), 256 MB if the title used all it may.
const NEWEST: usize = 5;
const DAYS: usize = 7;

/// How long another program may hold a save, and then its new copy: each is waited for on a thread of ours, before the
/// session, which does not start without.
const PATIENCE: Duration = Duration::from_secs(8);

/// After the name of a copy that is being made, or taken away: what is left of one at the game's end is no copy.
const UNDER_WAY: &str = ".new";

/// Copies the title's saves before a session changes anything, and gives how many files: 0, no save was found.
pub(super) fn keep_saves(online: &Path) -> std::io::Result<usize> {
    keep_copy(online, &now_text(), PATIENCE, crate::modules::xgamesave::copy_saves)
}

/// [`keep_saves`] with what copies, and gives how many files. None is made that is like the newest one there is.
fn keep_copy(
    online: &Path,
    now: &str,
    patience: Duration,
    mut copy: impl FnMut(&Path) -> std::io::Result<usize>,
) -> std::io::Result<usize> {
    let name = format!("saves-{now}");
    let (made, to) = (online.join(format!("{name}{UNDER_WAY}")), online.join(&name));
    for left in names_in(online).iter().filter(|n| n.strip_suffix(UNDER_WAY).is_some_and(is_a_copy)) {
        let _ = std::fs::remove_dir_all(online.join(left));
    }
    let clear = || drop(std::fs::remove_dir_all(&made));
    let copied = once_free(patience, || {
        clear();
        copy(&made)
    });
    let kept = copied.and_then(|files| if files == 0 { Ok(None) } else { named(online, &made, &to, files, patience).map(Some) });
    clear();
    let Some((files, like)) = kept? else { return Ok(0) };
    if let Some(like) = like {
        tracing::info!("online: the saves are as in the copy {like}: no other is made");
        return Ok(files);
    }
    let gone: Vec<String> = to_drop(copies(online, &name), &name).into_iter().filter(|old| let_go(online, old, Duration::ZERO)).collect();
    tracing::info!(
        "online: {files} files of the saves copied to {}; copies kept: {}; let go of: {}",
        to.display(),
        copies(online, &name).join(", "),
        if gone.is_empty() { "none".to_owned() } else { gone.join(", ") }
    );
    Ok(files)
}

/// Gives the copy `made`, of `files` files, its name `to` once it is whole and on the disk: how many files, and the copy that
/// it is like, if there is one; it has no name then.
fn named(online: &Path, made: &Path, to: &Path, files: usize, patience: Duration) -> std::io::Result<(usize, Option<String>)> {
    let lost = || std::io::Error::other("a file of the copy was gone as soon as it was made");
    let whole = files_in(made)?;
    if whole.len() != files {
        return Err(lost());
    }
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let last = copies(online, &name).pop();
    if let Some(last) = last.filter(|last| same_files(made, &online.join(last)).unwrap_or(false)) {
        return Ok((files, Some(last)));
    }
    for (file, _) in &whole {
        // (One that is read only cannot be opened to be flushed.)
        if let Ok(file) = std::fs::File::options().write(true).open(made.join(file)) {
            file.sync_all()?;
        }
    }
    once_free(patience, || std::fs::rename(made, to))?;
    // Whoever held it may have taken a file out of it.
    if files_in(to).ok().as_ref() != Some(&whole) {
        let_go(online, &name, patience);
        return Err(lost());
    }
    Ok((files, None))
}

/// Does `what`, and again for as long as `patience` while another program holds a file it goes by. How long `what` itself
/// takes the first time, on a slow disk, does not count.
fn once_free<T>(patience: Duration, mut what: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    // Access denied, a sharing violation, a lock violation.
    let is_held = |e: &std::io::Error| matches!(e.raw_os_error(), Some(5 | 32 | 33));
    let mut pause = Duration::from_millis(10);
    let mut held_since: Option<Instant> = None;
    loop {
        match what() {
            Err(e) if is_held(&e) && held_since.get_or_insert_with(Instant::now).elapsed() < patience => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(200));
            }
            done => {
                if let Some(since) = held_since.filter(|_| !patience.is_zero()) {
                    let (ms, end) = (since.elapsed().as_millis(), if done.is_ok() { "it is free now" } else { "given up" });
                    tracing::info!("online: another program held the saves or their copy for {ms} ms; {end}");
                }
                return done;
            }
        }
    }
}

/// Takes a copy away, its name first: whatever stops this halfway, what is left does not pass for a copy. One that another
/// program holds for longer than `patience` stays as it is, until the next time.
fn let_go(online: &Path, name: &str, patience: Duration) -> bool {
    let going = online.join(format!("{name}{UNDER_WAY}"));
    let is_going = once_free(patience, || std::fs::rename(online.join(name), &going)).is_ok();
    if is_going {
        let _ = std::fs::remove_dir_all(going);
    }
    is_going
}

fn names_in(online: &Path) -> Vec<String> {
    let all = std::fs::read_dir(online).into_iter().flatten().flatten();
    let mut names: Vec<String> = all.filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort_unstable();
    names
}

/// Whether a folder has a name [`keep_saves`] gives: `saves-` then a date, whose order is that of the text.
fn is_a_copy(name: &str) -> bool {
    let is_date = |d: &str| d.len() == 17 && d.bytes().all(|b| b.is_ascii_digit() || b == b'-' || b == b'_');
    name.strip_prefix("saves-").is_some_and(is_date)
}

/// The copies there are, the oldest first. One dated after `new`, the one being made, is from a time when the PC's clock was
/// wrong, and counts as older than all others.
fn copies(online: &Path, new: &str) -> Vec<String> {
    let mut all = names_in(online);
    all.retain(|name| is_a_copy(name));
    all.sort_by_key(|name| name.as_str() <= new);
    all
}

/// Of the `copies`, the oldest first, those that go ([`NEWEST`], [`DAYS`]); `new` is none of them.
fn to_drop(copies: Vec<String>, new: &str) -> Vec<String> {
    let day = |name: &String| name[..16].to_owned();
    let mut days: Vec<String> = Vec::new();
    for name in copies.iter().rev() {
        if !days.contains(&day(name)) && days.len() < DAYS {
            days.push(day(name));
        }
    }
    let newest = copies.len().saturating_sub(NEWEST);
    let is_the_first_or_last_of_a_day = |i: usize| {
        let of = day(&copies[i]);
        let another_in = |others: &[String]| others.iter().any(|other| day(other) == of);
        days.contains(&of) && !(another_in(&copies[..i]) && another_in(&copies[i + 1..]))
    };
    (0..newest).filter(|i| !is_the_first_or_last_of_a_day(*i) && copies[*i] != new).map(|i| copies[i].clone()).collect()
}

/// Whether two folders hold the same files, byte for byte; their dates do not count.
fn same_files(one: &Path, other: &Path) -> std::io::Result<bool> {
    let files = files_in(one)?;
    if files != files_in(other)? {
        return Ok(false);
    }
    for (file, _) in files {
        if std::fs::read(one.join(&file))? != std::fs::read(other.join(&file))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Every file under `dir`, by its path from there, with its size.
fn files_in(dir: &Path) -> std::io::Result<Vec<(PathBuf, u64)>> {
    let (mut found, mut left) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(at) = left.pop() {
        for entry in std::fs::read_dir(dir.join(&at))? {
            let entry = entry?;
            let path = at.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                left.push(path);
            } else {
                found.push((path, std::fs::metadata(entry.path())?.len()));
            }
        }
    }
    found.sort_unstable();
    Ok(found)
}

/// The PC's date and time as `2026-12-21_213005`.
fn now_text() -> String {
    // SAFETY: SYSTEMTIME is plain data the call fills.
    let mut now: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now) };
    format!(
        "{:04}-{:02}-{:02}_{:02}{:02}{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt as _;

    use super::*;

    /// A folder for one test's copies.
    fn folder(of: &str) -> PathBuf {
        let online = std::env::temp_dir().join(format!("leonida-copies-{of}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&online);
        online
    }

    /// Copies a save of two files, as `save` has them.
    fn saves(save: &str) -> impl Fn(&Path) -> std::io::Result<usize> {
        let save = save.to_owned();
        move |to| {
            std::fs::create_dir_all(to.join("slot").join("v1"))?;
            std::fs::write(to.join("slot").join("v1").join("0"), &save)?;
            std::fs::write(to.join("slot").join("v1").join("manifest"), "slot")?;
            Ok(2)
        }
    }

    fn keep(online: &Path, now: &str, copy: impl FnMut(&Path) -> std::io::Result<usize>) -> std::io::Result<usize> {
        keep_copy(online, now, Duration::from_secs(20), copy)
    }

    /// A file of a copy that another program has open, sharing it with everybody.
    fn opened(copy: &Path) -> std::fs::File {
        std::fs::File::options().read(true).share_mode(7).open(copy.join("slot").join("v1").join("0")).unwrap()
    }

    /// One that failed on its way or of nothing takes no good one's place, and nothing is left of it, nor of one that the
    /// game's end cut short.
    #[test]
    fn a_copy_that_failed_or_of_nothing_is_not_one_of_those_kept() {
        let online = folder("failed");
        let at = |hour: usize| format!("2026-12-20_{hour:02}0000");
        for hour in 1..=NEWEST {
            assert_eq!(keep(&online, &at(hour), saves(&format!("save {hour}"))).unwrap(), 2);
        }
        let good = names_in(&online);
        assert_eq!(good.len(), NEWEST);
        // The disk is full after the first files; then no save at all, its folder made or not.
        let full = |to: &Path| saves("cut")(to).and(Err(std::io::Error::other("the disk is full")));
        assert!(keep(&online, &at(20), full).is_err());
        assert_eq!(keep(&online, &at(21), |to| std::fs::create_dir_all(to).map(|()| 0)).unwrap(), 0);
        assert_eq!(keep(&online, &at(21), |_| Ok(0)).unwrap(), 0);
        assert_eq!(names_in(&online), good);
        // The game ended in the middle of one; and while the next is made none of the others has gone yet.
        saves("cut")(&online.join(format!("saves-{}{UNDER_WAY}", at(22)))).unwrap();
        let copy = |to: &Path| {
            assert_eq!(names_in(&online), good, "the older ones are there until this one is whole");
            saves("save 23")(to)
        };
        assert_eq!(keep(&online, &at(23), copy).unwrap(), 2);
        // The day's first one stays beside the five newest; the one after it made room for the next.
        let six = names_in(&online);
        assert_eq!((six.len(), &six[..NEWEST]), (NEWEST + 1, &good[..]));
        keep(&online, "2026-12-20_233000", saves("save 24")).unwrap();
        let now = names_in(&online);
        assert_eq!((now.len(), &now[0], &now[1..NEWEST]), (NEWEST + 1, &good[0], &six[2..]));
        std::fs::remove_dir_all(&online).unwrap();
    }

    /// The first evening of all with others: the player leaves and joins again and again, the game saving between, and the
    /// save from before all that is there still. So is the first one of the day before.
    #[test]
    fn the_copy_from_before_the_evening_outlives_it() {
        let online = folder("evening");
        let read = |name: &str| std::fs::read_to_string(online.join(name).join("slot").join("v1").join("0")).unwrap();
        for minute in 0..8 {
            keep(&online, &format!("2026-12-24_21{minute:02}00"), saves(&format!("after {minute} sessions"))).unwrap();
        }
        let evening = names_in(&online);
        assert_eq!((evening.len(), read(&evening[0]).as_str()), (NEWEST + 1, "after 0 sessions"));
        for minute in 0..8 {
            keep(&online, &format!("2026-12-25_21{minute:02}00"), saves(&format!("the next day, after {minute}"))).unwrap();
        }
        let next = names_in(&online);
        assert_eq!((next.len(), read(&next[0]).as_str()), (NEWEST + 3, "after 0 sessions"));
        assert_eq!([read(&next[1]), read(&next[2])], ["after 7 sessions", "the next day, after 0"]);
        std::fs::remove_dir_all(&online).unwrap();
    }

    /// An evening of two sessions, and nothing saved after the second one's copy: the next evening's first session makes none,
    /// for that copy is the save from before it. It is neither its own day's first one nor, five sessions later, a new one.
    #[test]
    fn a_copy_of_the_day_before_that_stands_for_today_outlives_the_evening() {
        let online = folder("stands");
        for (now, state) in [("23_210000", 0), ("23_220000", 1)] {
            keep(&online, &format!("2026-12-{now}"), saves(&format!("state {state}"))).unwrap();
        }
        for state in 1..=9 {
            keep(&online, &format!("2026-12-24_20{state:02}00"), saves(&format!("state {state}"))).unwrap();
            let before = online.join("saves-2026-12-23_220000").join("slot").join("v1").join("0");
            assert_eq!(std::fs::read(before).ok().as_deref(), Some(&b"state 1"[..]), "after state {state}");
        }
        std::fs::remove_dir_all(&online).unwrap();
    }

    /// As long as nothing was saved no other copy is made, on whatever day: the files are read, their dates are not.
    #[test]
    fn saves_that_did_not_change_are_not_copied_again() {
        let online = folder("unchanged");
        let there = |now: &str, save: &str| {
            assert_eq!(keep(&online, now, saves(save)).unwrap(), 2, "the session goes on with the copy there is");
            names_in(&online)
        };
        for now in ["2026-12-20_210000", "2026-12-20_210100", "2026-12-21_080000"] {
            assert_eq!(there(now, "one"), ["saves-2026-12-20_210000"]);
        }
        // As long as the one before, and another; then the first again, which is not the newest one's.
        assert_eq!(there("2026-12-21_090000", "two").len(), 2);
        assert_eq!(there("2026-12-21_100000", "one").len(), 3);
        // A copy that lost a file since does not pass for whole.
        std::fs::remove_file(online.join("saves-2026-12-21_100000").join("slot").join("v1").join("0")).unwrap();
        assert_eq!(there("2026-12-21_110000", "one").len(), 4);
        std::fs::remove_dir_all(&online).unwrap();
    }

    #[test]
    fn five_copies_and_the_first_and_last_of_seven_days_are_kept() {
        // Three a day for ten days, with a week off in between; then five more on the last day.
        let days = ["12-01", "12-02", "12-03", "12-04", "12-12", "12-13", "12-14", "12-15", "12-16", "12-17"];
        let at = |hours: &[&str], days: &[&str]| -> Vec<String> {
            days.iter().flat_map(|day| hours.iter().map(move |hour| format!("saves-2026-{day}_{hour}"))).collect()
        };
        let mut all = at(&["080000", "140000", "200000"], &days);
        let newest: Vec<String> = (21..26).map(|m| format!("saves-2026-12-17_2100{m}")).collect();
        all.extend(newest.clone());
        let new = all.last().unwrap().clone();
        let gone = to_drop(all.clone(), &new);
        all.retain(|name| !gone.contains(name));
        assert_eq!(all, [at(&["080000", "200000"], &days[3..9]), at(&["080000"], &days[9..]), newest].concat());
        assert_eq!(all.len(), NEWEST + 2 * DAYS - 1, "never more: the newest is the last of its day");
        assert!(to_drop(all.clone(), &new).is_empty());
        // Nothing else in the folder is a copy.
        assert!(["saves-mine", "logs", "saves-2026-12-21_213005.new"].iter().all(|n| !is_a_copy(n)));
        assert_eq!(now_text().len(), 17);
    }

    /// The PC's clock was years ahead for a while: the copies of that time do not push out those made since.
    #[test]
    fn a_copy_dated_after_today_is_the_first_to_go() {
        let online = folder("clock");
        for day in 1..=9 {
            keep(&online, &format!("2031-01-{day:02}_000000"), saves(&format!("ahead {day}"))).unwrap();
        }
        for minute in 0..7 {
            keep(&online, &format!("2026-12-24_10{minute:02}00"), saves(&format!("save {minute}"))).unwrap();
        }
        let of_today: Vec<String> = names_in(&online).into_iter().filter(|n| n.contains("2026")).collect();
        let kept: Vec<String> = [0, 2, 3, 4, 5, 6].map(|m| format!("saves-2026-12-24_10{m:02}00")).into();
        assert_eq!(of_today, kept);
        std::fs::remove_dir_all(&online).unwrap();
    }

    /// An antivirus looks at the new copy for two seconds: the player plays with others all the same. One that never lets go
    /// of it stops the session, and leaves the copies there are as they are.
    #[test]
    fn a_copy_another_program_holds_is_waited_for() {
        let online = folder("held");
        let held_for = |ms: u64| {
            move |to: &Path| {
                let files = saves(&format!("held for {ms}"))(to)?;
                let file = opened(to);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(ms));
                    drop(file);
                });
                Ok(files)
            }
        };
        let began = Instant::now();
        assert_eq!(keep_copy(&online, "2026-12-24_210000", PATIENCE, held_for(2_000)).unwrap(), 2);
        assert!(began.elapsed() >= Duration::from_millis(1_900));
        assert_eq!(names_in(&online), ["saves-2026-12-24_210000"]);
        let refused = keep_copy(&online, "2026-12-24_220000", Duration::from_millis(300), held_for(1_500)).unwrap_err();
        assert_eq!(refused.raw_os_error(), Some(5));
        // What is left of that one is gone once the next is made.
        std::thread::sleep(Duration::from_millis(1_500));
        keep(&online, "2026-12-24_230000", saves("the next")).unwrap();
        assert_eq!(names_in(&online), ["saves-2026-12-24_210000", "saves-2026-12-24_230000"]);
        // The copying took longer than that by itself, on a slow disk: the new copy has as long again to be let go of.
        let slow = |to: &Path| {
            std::thread::sleep(Duration::from_millis(1_200));
            held_for(300)(to)
        };
        assert_eq!(keep_copy(&online, "2026-12-24_231500", Duration::from_millis(1_000), slow).unwrap(), 2);
        // A save itself is held for a moment, as one just written is: it is copied then, and whole.
        let mut tries = 0;
        let held_twice = |to: &Path| {
            tries += 1;
            let files = saves("held twice")(to)?;
            if tries < 3 { Err(std::io::Error::from_raw_os_error(32)) } else { Ok(files) }
        };
        assert_eq!(keep(&online, "2026-12-24_233000", held_twice).unwrap(), 2);
        assert_eq!((tries, names_in(&online).len()), (3, 4));
        assert!((5..=10).contains(&PATIENCE.as_secs()));
        std::fs::remove_dir_all(&online).unwrap();
    }

    /// An antivirus takes a file out of the new copy, before it has its name or as that is waited for: it is no copy, and
    /// pushes no whole one out.
    #[test]
    fn a_copy_that_loses_a_file_is_none() {
        let online = folder("amputated");
        for minute in 0..=NEWEST {
            keep(&online, &format!("2026-12-24_10{minute:02}00"), saves(&format!("save {minute}"))).unwrap();
        }
        let whole = names_in(&online);
        let file = |to: &Path| to.join("slot").join("v1").join("0");
        let at_once = |to: &Path| {
            let files = saves("taken at once")(to)?;
            std::fs::remove_file(file(to))?;
            Ok(files)
        };
        assert!(keep(&online, "2026-12-24_110000", at_once).is_err());
        assert_eq!(names_in(&online), whole);
        // (Looked at first, and taken away 300 ms later.)
        let after_a_look = |to: &Path| {
            let files = saves("taken after a look")(to)?;
            let (held, gone) = (opened(to), file(to));
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                std::fs::remove_file(gone).unwrap();
                drop(held);
            });
            Ok(files)
        };
        assert!(keep(&online, "2026-12-24_120000", after_a_look).is_err());
        assert_eq!(names_in(&online), whole);
        std::fs::remove_dir_all(&online).unwrap();
    }

    /// An old copy that cannot go whole does not stay as half a copy under a good one's name.
    #[test]
    fn a_copy_goes_whole_or_not_at_all() {
        let online = folder("goes");
        for minute in 0..=NEWEST {
            keep(&online, &format!("2026-12-24_10{minute:02}00"), saves(&format!("save {minute}"))).unwrap();
        }
        // The one that goes next has a file open, which its program does not share.
        let next = online.join("saves-2026-12-24_100100");
        let file = next.join("slot").join("v1").join("manifest");
        let held = std::fs::File::options().read(true).share_mode(1).open(file).unwrap();
        keep(&online, "2026-12-24_110000", saves("save 6")).unwrap();
        assert_eq!(files_in(&next).unwrap().len(), 2, "all of it is there");
        drop(held);
        keep(&online, "2026-12-24_120000", saves("save 7")).unwrap();
        assert!(!next.exists() && names_in(&online).len() == NEWEST + 1);
        std::fs::remove_dir_all(&online).unwrap();
    }
}
