//! Generations of a cache folder: one folder per generation of what the
//! entries depend on (for the shader cache, the translator and its settings),
//! so that the entries of a generation no build reads any more can be removed
//! as a whole, without reading their keys.
//!
//! - Each generation's folder is `<prefix><id>` under the root, with a mark
//!   ([`MARK`]) that says when the source of the program that uses it was made
//!   ([`Mark::made_at`], seconds since 1970) and when a process last started on
//!   it ([`Mark::used`]). [`enter`] makes the folder and writes the mark.
//! - [`sweep`] removes the folders of other generations that are older (made
//!   from an older source than the caller's) and not used for [`Policy::grace`]
//!   seconds, and the entries of the layout before generations (folders of two
//!   hex digits right under the root, all of one older build) under the same
//!   wait. A generation of the same source or of a newer one is never removed:
//!   an older program sharing the folder does not remove a newer one's
//!   entries, and the same program with another translator setting keeps both.
//! - A process that uses the root holds [`LOCK`] shared for its whole life
//!   ([`hold`]); [`sweep`] removes nothing unless it gets the lock alone.
//! - A folder is first renamed into a `.trash-*` folder, then deleted: on
//!   Windows a folder with a file open in it cannot be renamed, so a folder
//!   another process still reads (a program from before the lock) is left as it
//!   is, and nothing of it is deleted. Of the layout before generations, every
//!   folder is moved or none (the moved ones are put back). A `.trash-*` folder
//!   left by a sweep that was cut short is removed by the next one.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// The lock file at the root: held shared by every process that uses the root,
/// alone by a sweep.
pub const LOCK: &str = "in-use.lock";
/// The mark in a generation's folder.
pub const MARK: &str = "generation.txt";
/// The start of a folder a sweep is deleting.
const TRASH: &str = ".trash-";

/// What a generation's [`MARK`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    /// When the source of the program that made the generation was made
    /// (seconds since 1970; 0: not known, older than any other).
    pub made_at: u64,
    /// When a process last started on the generation (seconds since 1970).
    pub used: u64,
}

impl Mark {
    fn text(&self) -> String {
        format!("made_at {}\nused {}\n", self.made_at, self.used)
    }

    fn parse(text: &str) -> Option<Mark> {
        let mut made_at = None;
        let mut used = None;
        for line in text.lines() {
            match line.split_once(' ') {
                Some(("made_at", v)) => made_at = v.trim().parse().ok(),
                Some(("used", v)) => used = v.trim().parse().ok(),
                _ => {}
            }
        }
        Some(Mark {
            made_at: made_at?,
            used: used?,
        })
    }
}

/// Makes the folder of generation `name` under `root` and writes its mark
/// (`made_at`, used `now`): the folder's path. The mark is written to a
/// temporary file and renamed into place; a mark that cannot be written is
/// not an error (the folder is then taken as used when it was last changed).
pub fn enter(root: &Path, name: &str, made_at: u64, now: u64) -> io::Result<PathBuf> {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{MARK}.tmp-{}", std::process::id()));
    let written = std::fs::write(&tmp, Mark { made_at, used: now }.text())
        .and_then(|()| std::fs::rename(&tmp, dir.join(MARK)));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(dir)
}

/// The mark of the generation folder `dir`; without a readable one, made at 0
/// (older than any other) and used when the folder was last changed.
pub fn mark_of(dir: &Path) -> Mark {
    std::fs::read_to_string(dir.join(MARK))
        .ok()
        .and_then(|t| Mark::parse(&t))
        .unwrap_or_else(|| Mark {
            made_at: 0,
            used: modified(dir),
        })
}

/// The root's lock held shared: while it lives, no other process sweeps the
/// root.
#[derive(Debug)]
pub struct Holder(#[allow(dead_code)] File);

/// Holds the root's [`LOCK`] shared, waiting while another process sweeps.
pub fn hold(root: &Path) -> io::Result<Holder> {
    let file = lock_file(root)?;
    file.lock_shared()?;
    Ok(Holder(file))
}

fn lock_file(root: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(LOCK))
}

/// What a sweep removes.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// The start of a generation's folder name.
    pub prefix: &'static str,
    /// When the caller's source was made ([`Mark::made_at`]).
    pub made_at: u64,
    /// Now, seconds since 1970.
    pub now: u64,
    /// How long a generation goes unused before it may be removed, in seconds.
    pub grace: u64,
}

/// What a sweep did.
#[derive(Debug, Default)]
pub struct Swept {
    /// Another process holds the root's lock: nothing was removed.
    pub busy: bool,
    /// The folders removed (the layout before generations counting as one).
    pub removed: Vec<String>,
    /// The bytes they held.
    pub freed: u64,
    /// Older folders kept: still used, or of the same or a newer source.
    pub kept: usize,
    /// The folders that could not be removed (a file open in them), and why.
    pub refused: Vec<(String, io::Error)>,
}

/// Removes under `root` the generations older than the caller's (`current` is
/// its folder's name) and unused for the policy's grace, the layout before
/// generations under the same wait, and the `.trash-*` folders an earlier
/// sweep left; nothing if another process holds the root's lock ([`hold`]).
/// The lock is held alone while it runs and let go at its end.
pub fn sweep(root: &Path, current: &str, policy: &Policy) -> io::Result<Swept> {
    let lock = lock_file(root)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Ok(Swept {
                busy: true,
                ..Swept::default()
            });
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    let mut swept = Swept::default();
    let mut legacy = Vec::new();
    let mut trash = Vec::new();
    for entry in std::fs::read_dir(root)?.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name == current {
            continue;
        }
        if name.starts_with(TRASH) {
            trash.push(entry.path());
        } else if is_fan(name) {
            legacy.push(entry.path());
        } else if name
            .strip_prefix(policy.prefix)
            .is_some_and(|id| !id.is_empty())
        {
            let mark = mark_of(&entry.path());
            if mark.made_at < policy.made_at && unused(mark.used, policy) {
                remove(root, name, &[entry.path()], &mut swept);
            } else {
                swept.kept += 1;
            }
        }
    }
    if !legacy.is_empty() {
        legacy.sort();
        let used = legacy.iter().map(|d| modified(d)).max().unwrap_or(0);
        if unused(used, policy) {
            remove(root, "layout before generations", &legacy, &mut swept);
        } else {
            swept.kept += 1;
        }
    }
    for dir in trash {
        let bytes = folder_bytes(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        swept.freed += bytes.saturating_sub(folder_bytes(&dir));
    }
    drop(lock);
    Ok(swept)
}

/// Whether a generation last used at `used` has gone unused for the grace.
fn unused(used: u64, policy: &Policy) -> bool {
    policy.now.saturating_sub(used) >= policy.grace
}

/// A folder name of two lowercase hex digits: where the content-addressed
/// cache files its entries (`Cache::path_for`).
fn is_fan(name: &str) -> bool {
    name.len() == 2 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Moves `dirs` into a new `.trash-*` folder under `root`, then deletes it.
/// If one cannot be moved, those moved are put back and nothing is deleted.
fn remove(root: &Path, what: &str, dirs: &[PathBuf], swept: &mut Swept) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let bin = root.join(format!("{TRASH}{}-{n}", std::process::id()));
    if let Err(e) = std::fs::create_dir(&bin) {
        swept.refused.push((what.to_owned(), e));
        return;
    }
    let mut moved: Vec<(&PathBuf, PathBuf)> = Vec::new();
    for dir in dirs {
        let to = bin.join(dir.file_name().unwrap_or_default());
        match std::fs::rename(dir, &to) {
            Ok(()) => moved.push((dir, to)),
            // Another sweep removed it first.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                for (back, from) in moved {
                    let _ = std::fs::rename(from, back);
                }
                let _ = std::fs::remove_dir(&bin);
                swept.refused.push((what.to_owned(), e));
                return;
            }
        }
    }
    let bytes = folder_bytes(&bin);
    let _ = std::fs::remove_dir_all(&bin);
    // (what a file the system would not delete keeps is not counted; the next sweep tries it again)
    swept.freed += bytes.saturating_sub(folder_bytes(&bin));
    swept.removed.push(what.to_owned());
}

/// When `path` was last changed, in seconds since 1970 (0 if not known).
fn modified(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// The bytes of the files under `dir`.
pub fn folder_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| match e.file_type() {
                    Ok(t) if t.is_dir() => folder_bytes(&e.path()),
                    Ok(_) => e.metadata().map_or(0, |m| m.len()),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_800_000_000;

    struct Root(PathBuf);

    impl Root {
        fn new(what: &str) -> Root {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "leonida-generations-{what}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&root).unwrap();
            Root(root)
        }

        /// A generation `name` made at `made_at`, used at `used`, with `files` entries of 100 bytes.
        fn generation(&self, name: &str, made_at: u64, used: u64, files: usize) -> PathBuf {
            let dir = enter(&self.0, name, made_at, used).unwrap();
            for i in 0..files {
                let fan = dir.join(format!("{:02x}", i));
                std::fs::create_dir_all(&fan).unwrap();
                std::fs::write(fan.join(format!("entry{i}")), [7u8; 100]).unwrap();
            }
            dir
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn policy(made_at: u64) -> Policy {
        Policy {
            prefix: "translator-",
            made_at,
            now: NOW,
            grace: 3 * DAY,
        }
    }

    #[test]
    fn a_mark_reads_back() {
        let mark = Mark {
            made_at: 12,
            used: 34,
        };
        assert_eq!(Mark::parse(&mark.text()), Some(mark));
        assert_eq!(Mark::parse("made_at 1\n"), None);
    }

    /// Two translators' entries: the older one's, unused for longer than the wait, is removed with
    /// the bytes it held counted; the current one's entries are left as they were.
    #[test]
    fn an_older_generation_is_removed_and_the_current_one_kept() {
        let root = Root::new("older");
        let old = root.generation("translator-aaaa", NOW - 30 * DAY, NOW - 10 * DAY, 3);
        let current = root.generation("translator-bbbb", NOW - DAY, NOW, 2);
        let swept = sweep(&root.0, "translator-bbbb", &policy(NOW - DAY)).unwrap();
        assert!(!swept.busy);
        assert!(!old.exists(), "the older generation is still there");
        assert_eq!(swept.removed, ["translator-aaaa"]);
        assert!(swept.freed >= 300, "freed {}", swept.freed);
        assert!(swept.refused.is_empty());
        for i in 0..2 {
            assert_eq!(
                std::fs::read(current.join(format!("{i:02x}")).join(format!("entry{i}"))).unwrap(),
                [7u8; 100]
            );
        }
        assert_eq!(
            mark_of(&current),
            Mark {
                made_at: NOW - DAY,
                used: NOW
            }
        );
        // Nothing left in the bin.
        let names: Vec<_> = std::fs::read_dir(&root.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(
            names
                .iter()
                .all(|n| !n.to_string_lossy().starts_with(TRASH)),
            "{names:?}"
        );
    }

    /// An older program sharing the folder removes nothing of a newer one's, nor of a generation of
    /// its own source (the same program with another translator setting); an older generation used
    /// within the wait is kept too.
    #[test]
    fn newer_same_and_recent_generations_are_kept() {
        let root = Root::new("kept");
        let newer = root.generation("translator-0001", NOW - DAY, NOW - 10 * DAY, 1);
        let same = root.generation("translator-0002", NOW - 5 * DAY, NOW - 10 * DAY, 1);
        let recent = root.generation("translator-0003", NOW - 30 * DAY, NOW - DAY, 1);
        root.generation("translator-0004", NOW - 5 * DAY, NOW, 1);
        let swept = sweep(&root.0, "translator-0004", &policy(NOW - 5 * DAY)).unwrap();
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.kept, 3);
        assert!(newer.exists() && same.exists() && recent.exists());
    }

    /// The entries of the layout before generations (two hex digit folders under the root) are
    /// removed together; other files and folders there are left.
    #[test]
    fn the_layout_before_generations_is_removed() {
        let root = Root::new("legacy");
        for fan in ["00", "7f", "ff"] {
            std::fs::create_dir_all(root.0.join(fan)).unwrap();
            std::fs::write(root.0.join(fan).join("x"), [1u8; 10]).unwrap();
        }
        std::fs::create_dir_all(root.0.join("notes")).unwrap();
        std::fs::write(root.0.join("readme.txt"), b"mine").unwrap();
        root.generation("translator-cccc", NOW, NOW, 1);
        // (the folders were just changed: a wait of 0)
        let swept = sweep(
            &root.0,
            "translator-cccc",
            &Policy {
                grace: 0,
                ..policy(NOW)
            },
        )
        .unwrap();
        assert_eq!(swept.removed, ["layout before generations"]);
        assert_eq!(swept.freed, 30);
        for fan in ["00", "7f", "ff"] {
            assert!(!root.0.join(fan).exists(), "{fan}");
        }
        assert!(root.0.join("notes").is_dir() && root.0.join("readme.txt").is_file());
        assert!(
            root.0
                .join("translator-cccc")
                .join("00")
                .join("entry0")
                .is_file()
        );
        // Just changed, with the usual wait: kept.
        std::fs::create_dir_all(root.0.join("ab")).unwrap();
        let swept = sweep(
            &root.0,
            "translator-cccc",
            &Policy {
                now: modified(&root.0.join("ab")),
                ..policy(NOW)
            },
        )
        .unwrap();
        assert!(swept.removed.is_empty() && root.0.join("ab").exists());
    }

    /// With another process on the root (its lock held shared), a sweep removes nothing.
    #[test]
    fn nothing_is_removed_while_another_process_holds_the_root() {
        let root = Root::new("busy");
        let old = root.generation("translator-aaaa", 1, 1, 1);
        root.generation("translator-bbbb", NOW, NOW, 1);
        let other = hold(&root.0).unwrap();
        let swept = sweep(&root.0, "translator-bbbb", &policy(NOW)).unwrap();
        assert!(swept.busy && swept.removed.is_empty());
        assert!(old.join("00").join("entry0").is_file());
        drop(other);
        let swept = sweep(&root.0, "translator-bbbb", &policy(NOW)).unwrap();
        assert_eq!(swept.removed, ["translator-aaaa"]);
        // A sweep lets the lock go: a process can hold the root after it.
        drop(hold(&root.0).unwrap());
    }

    /// A file open in an older generation (a program from before the lock still reading it): the
    /// folder is not renamed, so nothing of it is deleted, and the refusal is told. Of the layout
    /// before generations, a file open in one folder keeps every folder.
    #[cfg(windows)]
    #[test]
    fn a_locked_file_keeps_its_folder_whole() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = Root::new("locked");
        let old = root.generation("translator-aaaa", 1, 1, 3);
        for fan in ["00", "01"] {
            std::fs::create_dir_all(root.0.join(fan)).unwrap();
            std::fs::write(root.0.join(fan).join("x"), [1u8; 10]).unwrap();
        }
        root.generation("translator-bbbb", NOW, NOW, 1);
        let open_in_old = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(old.join("01").join("entry1"))
            .unwrap();
        // (a reader as `std` opens files: shared for reading, writing and deleting)
        let open_in_legacy = std::fs::File::open(root.0.join("01").join("x")).unwrap();
        let swept = sweep(
            &root.0,
            "translator-bbbb",
            &Policy {
                grace: 0,
                ..policy(NOW)
            },
        )
        .unwrap();
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.refused.len(), 2, "{:?}", swept.refused);
        assert_eq!(swept.freed, 0);
        for i in 0..3 {
            assert!(
                old.join(format!("{i:02x}"))
                    .join(format!("entry{i}"))
                    .is_file(),
                "entry {i}"
            );
        }
        assert!(root.0.join("00").join("x").is_file() && root.0.join("01").join("x").is_file());
        drop((open_in_old, open_in_legacy));
        let swept = sweep(
            &root.0,
            "translator-bbbb",
            &Policy {
                grace: 0,
                ..policy(NOW)
            },
        )
        .unwrap();
        assert_eq!(swept.removed.len(), 2, "{:?}", swept.refused);
        assert!(!old.exists() && !root.0.join("00").exists());
    }

    /// A bin a sweep cut short left is removed by the next one, its bytes counted.
    #[test]
    fn a_bin_left_behind_is_emptied() {
        let root = Root::new("bin");
        let bin = root.0.join(".trash-1-0").join("translator-dead").join("00");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("x"), [0u8; 42]).unwrap();
        root.generation("translator-bbbb", NOW, NOW, 0);
        let swept = sweep(&root.0, "translator-bbbb", &policy(NOW)).unwrap();
        assert_eq!(swept.freed, 42);
        assert!(!root.0.join(".trash-1-0").exists());
    }
}
