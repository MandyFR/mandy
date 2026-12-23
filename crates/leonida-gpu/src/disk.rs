//! What the caches could not keep, for want of room on the disk or because their folder cannot be written.
//!
//! The game goes on without: a translation is used from memory, a compiled pipeline is made again at the next start.
//! That costs stutters at every start, and nothing said why. Said here once, in the log, and on the screen where the
//! disk is full, with what to do ([`second`]). The preparation before the game asks here whether all it made was kept
//! ([`refused`]).

use std::io;
use std::path::{Component, Path};
use std::sync::Mutex;

use leonida_core::i18n::format;

use crate::rt_notice::{self, Watch};

/// What was not written in this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub files: u64,
    /// The disk had no room for one of them.
    pub full: bool,
    /// The drive of the first one (`C:`), and what the system said.
    pub drive: String,
    pub why: String,
}

impl Refused {
    /// As one error, a full disk's kind kept.
    pub fn error(&self) -> io::Error {
        let kind = if self.full { io::ErrorKind::StorageFull } else { io::ErrorKind::Other };
        io::Error::new(kind, format!("{} files could not be written on drive {}: {}", self.files, self.drive, self.why))
    }
}

static REFUSED: Mutex<Option<Refused>> = Mutex::new(None);

/// Whether `error` says that the disk (or the account's share of it) is full.
pub fn is_full(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)
}

/// The drive of `path` (`C:`); the path itself where it names none (a network folder).
pub fn drive_of(path: &Path) -> String {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_owned(),
        _ => path.display().to_string(),
    }
}

/// `path` was not written, by a cache that goes on without it.
pub(crate) fn not_kept(path: &Path, error: &io::Error) {
    let first = note(&REFUSED, path, error);
    if first {
        tracing::warn!(
            file = %path.display(),
            "a shader made for the game could not be kept on drive {} ({error}): the game goes on with it in memory, \
             and makes it again at the next start. {}",
            drive_of(path),
            if is_full(error) { "Free some room there, then restart the game." } else { "Is its folder read-only, or held by an antivirus?" }
        );
    }
}

/// Counts it in `of`: whether it is the first, or the first for want of room.
fn note(of: &Mutex<Option<Refused>>, path: &Path, error: &io::Error) -> bool {
    let mut of = of.lock().unwrap_or_else(|e| e.into_inner());
    let full = is_full(error);
    match of.as_mut() {
        Some(refused) => {
            refused.files += 1;
            let news = full && !refused.full;
            if news {
                (refused.full, refused.drive, refused.why) = (true, drive_of(path), error.to_string());
            }
            news
        }
        None => {
            *of = Some(Refused { files: 1, full, drive: drive_of(path), why: error.to_string() });
            true
        }
    }
}

/// What this process could not keep so far; none where all was.
pub fn refused() -> Option<Refused> {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What the player is told on the screen, where the disk was full.
fn lines(refused: Refused) -> Option<Vec<String>> {
    refused.full.then(|| ["notice.disk.full", "notice.disk.free_some"].map(|key| format(key, &[&refused.drive])).to_vec())
}

/// Once a second, by the notices' turn (`crate::fg_notice::second`), `taken` when another has the place: said once a
/// run, in the world. Whether it is on the screen.
pub(crate) fn second(taken: bool) -> bool {
    static WATCH: Mutex<Watch> = Mutex::new(Watch::new());
    rt_notice::turn(&WATCH, refused().and_then(lines), taken, |lines| lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_cache::{cached, stub_translation};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_full_disk_is_told_from_a_folder_that_cannot_be_written() {
        let of = Mutex::new(None);
        let (denied, full) = (io::Error::from_raw_os_error(5), io::Error::from_raw_os_error(112));
        assert!(!is_full(&denied) && is_full(&full) && is_full(&io::Error::from_raw_os_error(39)));
        let at = |name: &str| std::path::PathBuf::from(name);
        assert!(note(&of, &at(r"C:\cache\aa\1"), &denied), "said");
        assert!(!note(&of, &at(r"C:\cache\aa\2"), &denied), "once");
        assert_eq!(of.lock().unwrap().clone().and_then(lines), None, "nothing on the screen for it");
        assert!(note(&of, &at(r"\\?\D:\cache\aa\3"), &full), "said again: it can be mended");
        assert!(!note(&of, &at(r"C:\cache\aa\4"), &full));
        let refused = of.lock().unwrap().clone().unwrap();
        assert_eq!((refused.files, refused.full, refused.drive.as_str()), (4, true, "D:"));
        let said = lines(refused).unwrap();
        assert!(said.len() == 2 && said.iter().all(|line| line.contains("D:")), "{said:?}");
        assert_eq!(drive_of(Path::new("cache/aa")), "cache/aa");
    }

    #[test]
    fn every_line_is_there_in_every_language_and_fits() {
        rt_notice::tests::fit(&["notice.disk.full", "notice.disk.free_some"]);
    }

    /// The fault of a full disk during the preparation: the translation was made, could not be written, and was an
    /// error, so the draws of the shader were missing in the game.
    #[test]
    fn a_translation_that_cannot_be_kept_is_used_all_the_same() {
        let dir = std::env::temp_dir().join(format!("leonida-not-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = leonida_pipeline::Cache::open(&dir).unwrap();
        // A file in the place of each folder the entries go to: none can be written.
        for n in 0..=255u8 {
            std::fs::write(dir.join(format!("{n:02x}")), b"in the way").unwrap();
        }
        let made = AtomicUsize::new(0);
        let ask = |container: &[u8]| {
            cached(&cache, "shader.dxil", &[7; 32], true, false, &[0; 32], container, |_| {
                made.fetch_add(1, Ordering::Relaxed);
                Ok(stub_translation(9))
            })
        };
        let before = refused().map_or(0, |r| r.files);
        let shader = ask(b"a container").expect("made: used from memory");
        assert_eq!(shader.dxil, stub_translation(9).dxil);
        assert_eq!(made.load(Ordering::Relaxed), 1, "translated once");
        assert!(refused().is_some_and(|r| r.files > before), "and the preparation is told");
        // A program that does not translate is still an error, and none of the disk's.
        let refusals = refused().map(|r| r.files);
        let failed = cached(&cache, "shader.dxil", &[7; 32], true, false, &[0; 32], b"another", |_| Err("no rule".into()));
        assert!(failed.is_err_and(|why| why.contains("no rule")));
        assert_eq!(refused().map(|r| r.files), refusals);
        // Room again: the next one is kept, and served from the disk.
        for n in 0..=255u8 {
            std::fs::remove_file(dir.join(format!("{n:02x}"))).unwrap();
        }
        ask(b"a container").unwrap();
        ask(b"a container").unwrap();
        assert_eq!(made.load(Ordering::Relaxed), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
