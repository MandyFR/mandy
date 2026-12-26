//! The player's saves as they were before this engine had them: `<data>\saves-before-native\saves-<date>`. The usual engine reads and writes the same
//! folders, and nobody has played long enough with the two in turn to say that nothing is ever lost.
//!
//! A copy is made before a start whose saves are not those of the newest copy. The very first one is never taken away, and beside it the newest
//! [`NEWEST`] stay. Without a copy the game does not start with this engine.
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FOLDER: &str = "saves-before-native";
const NEWEST: usize = 5;
/// How long another program (an antivirus, one that copies files elsewhere) may hold a save or its new copy.
const PATIENCE: Duration = Duration::from_secs(8);
/// After the name of a copy that is being made or taken away: what is left of one is no copy.
const UNDER_WAY: &str = ".new";

/// Copies the saves in `data` if they are others than those of the newest copy: the folder of the copy they are in now. `None`: there are no saves.
pub fn keep(data: &Path) -> Result<Option<PathBuf>> {
    keep_at(data, &now())
}

fn keep_at(data: &Path, now: &str) -> Result<Option<PathBuf>> {
    let (from, all) = (data.join("saves"), data.join(FOLDER));
    if !from.is_dir() || files_in(&from)?.is_empty() {
        return Ok(None);
    }
    for left in names_in(&all).iter().filter(|name| name.strip_suffix(UNDER_WAY).is_some_and(is_a_copy)) {
        let _ = std::fs::remove_dir_all(all.join(left));
    }
    let copies = copies(&all);
    if let Some(last) = copies.last().map(|last| all.join(last)).filter(|last| same(&from, last).unwrap_or(false)) {
        return Ok(Some(last));
    }
    let name = format!("saves-{now}");
    let (made, to) = (all.join(format!("{name}{UNDER_WAY}")), all.join(&name));
    let whole = once_free(|| {
        let _ = std::fs::remove_dir_all(&made);
        copy(&from, &made)
    })
    .and_then(|()| if same(&from, &made)? { Ok(()) } else { Err(Error::other("the copy is not like the saves")) })
    .and_then(|()| once_free(|| std::fs::rename(&made, &to)));
    if let Err(why) = whole {
        let _ = std::fs::remove_dir_all(&made);
        return Err(why);
    }
    // The very first one, and the newest: only now that there is another.
    for old in copies.iter().skip(1).take(copies.len().saturating_sub(NEWEST)) {
        let going = all.join(format!("{old}{UNDER_WAY}"));
        // (One that somebody holds stays whole until the next time.)
        if std::fs::rename(all.join(old), &going).is_ok() {
            let _ = std::fs::remove_dir_all(going);
        }
    }
    Ok(Some(to))
}

/// Does `what` again for as long as [`PATIENCE`] while another program holds a file it goes by.
fn once_free<T>(mut what: impl FnMut() -> Result<T>) -> Result<T> {
    let began = Instant::now();
    loop {
        match what() {
            // Access denied, a sharing violation, a lock violation.
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) && began.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(50)),
            done => return done,
        }
    }
}

/// Whole and on the disk.
fn copy(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
            // (One that is read only cannot be opened to be flushed.)
            if let Ok(file) = std::fs::File::options().write(true).open(&to) {
                file.sync_all()?;
            }
        }
    }
    Ok(())
}

/// Whether two folders hold the same files, byte for byte.
fn same(one: &Path, other: &Path) -> Result<bool> {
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

/// Every file under `dir` by its path from there, with its size.
fn files_in(dir: &Path) -> Result<Vec<(PathBuf, u64)>> {
    let (mut found, mut left) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(at) = left.pop() {
        for entry in std::fs::read_dir(dir.join(&at))? {
            let entry = entry?;
            let path = at.join(entry.file_name());
            if entry.file_type()?.is_dir() { left.push(path) } else { found.push((path, entry.metadata()?.len())) }
        }
    }
    found.sort_unstable();
    Ok(found)
}

fn names_in(all: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(all).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort_unstable();
    names
}

/// `saves-2026-12-26_101500`: the order of the text is that of the dates.
fn is_a_copy(name: &str) -> bool {
    name.strip_prefix("saves-").is_some_and(|date| date.len() == 17 && date.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'_')))
}

fn copies(all: &Path) -> Vec<String> {
    names_in(all).into_iter().filter(|name| is_a_copy(name)).collect()
}

/// The PC's date and time as `2026-12-21_213005`.
fn now() -> String {
    // SAFETY: plain data the call fills.
    let mut now: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now) };
    format!("{:04}-{:02}-{:02}_{:02}{:02}{:02}", now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Player(PathBuf);
    impl Player {
        fn new(name: &str) -> Player {
            let at = std::env::temp_dir().join(format!("leonida-native-kept-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            std::fs::create_dir_all(&at).unwrap();
            Player(at)
        }
        fn saves(&self, text: &str) {
            let slot = self.0.join("saves/user/config/one~1/v1");
            std::fs::create_dir_all(&slot).unwrap();
            std::fs::write(slot.join("0"), text).unwrap();
            std::fs::write(slot.join("manifest"), "slot").unwrap();
        }
        /// The starts of these hours, each with other saves: what each copy that is there then holds.
        fn plays(&self, hours: std::ops::Range<u32>) -> Vec<String> {
            for hour in hours {
                self.saves(&format!("at {hour}"));
                keep_at(&self.0, &format!("2026-12-26_{hour:02}0000")).unwrap().unwrap();
            }
            self.kept()
        }
        fn kept(&self) -> Vec<String> {
            let all = self.0.join(FOLDER);
            copies(&all).iter().map(|name| std::fs::read_to_string(all.join(name).join("user/config/one~1/v1/0")).unwrap()).collect()
        }
    }
    impl Drop for Player {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_first_copy_and_the_newest_five_stay() {
        let player = Player::new("five");
        assert_eq!(keep_at(&player.0, "2026-12-26_000000").unwrap(), None, "nobody has saved yet");
        assert!(!player.0.join(FOLDER).exists());
        assert_eq!(player.plays(1..7), ["at 1", "at 2", "at 3", "at 4", "at 5", "at 6"]);
        assert_eq!(player.plays(7..12), ["at 1", "at 7", "at 8", "at 9", "at 10", "at 11"]);
        assert_eq!(std::fs::read_to_string(player.0.join("saves/user/config/one~1/v1/0")).unwrap(), "at 11", "the saves are only read");
        // What a start that was ended in the middle of it left is gone, and nothing else that lies there.
        let all = player.0.join(FOLDER);
        std::fs::create_dir_all(all.join("saves-2026-12-26_115900.new/half")).unwrap();
        std::fs::create_dir_all(all.join("the player's own")).unwrap();
        player.plays(12..13);
        assert!(!all.join("saves-2026-12-26_115900.new").exists() && all.join("the player's own").is_dir());
        assert_eq!(now().len(), 17);
    }

    #[test]
    fn saves_that_are_as_before_are_not_copied_again() {
        let player = Player::new("same");
        player.plays(1..3);
        let last = player.0.join(FOLDER).join("saves-2026-12-26_020000");
        assert_eq!(keep_at(&player.0, "2026-12-27_080000").unwrap(), Some(last.clone()));
        assert_eq!(player.kept().len(), 2);
        // A copy that lost a file is none to go by.
        std::fs::remove_file(last.join("user/config/one~1/v1/manifest")).unwrap();
        keep_at(&player.0, "2026-12-27_090000").unwrap();
        assert_eq!(player.kept().len(), 3);
    }

    #[test]
    fn a_copy_that_cannot_be_made_is_an_error_and_takes_none_away() {
        let player = Player::new("fails");
        let before = player.plays(1..8);
        player.saves("another");
        // Its place is taken by a file.
        let all = player.0.join(FOLDER);
        std::fs::write(all.join("saves-2026-12-26_100000.new"), b"").unwrap();
        assert!(keep_at(&player.0, "2026-12-26_100000").is_err());
        assert_eq!(player.kept(), before);
        let nowhere = Player::new("nowhere");
        nowhere.saves("one");
        std::fs::write(nowhere.0.join(FOLDER), b"a file in the folder's place").unwrap();
        assert!(keep_at(&nowhere.0, "2026-12-26_100000").is_err());
    }
}
