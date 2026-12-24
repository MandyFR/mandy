//! What the caches could not keep, for want of room on the disk or because their folder cannot be written.
//!
//! The game goes on without: a translation is used from memory, a compiled pipeline is made again at the next start.
//! That costs stutters at every start, and nothing said why. Said here once, in the log, and on the screen where the
//! disk is full, with what to do ([`second`]). The preparation before the game asks here whether all it made was kept
//! ([`refused`]). A folder found at the start to take no file, the saves' before all, is said the same way
//! ([`unwritable`]).

use std::io;
use std::path::{Component, Path};
use std::sync::Mutex;

use leonida_core::i18n::{format, text};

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

/// What the caches leave of a drive: Windows and the game's saves need some too.
const FLOOR: u64 = 256 << 20;

/// The bytes free on the drive of `dir`, which need not exist yet; `None` where it does not say.
pub fn free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let there = dir.ancestors().find(|at| at.is_dir())?;
    let wide: Vec<u16> = there.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, none) = (0, std::ptr::null_mut());
    // SAFETY: a path with its end, and a valid output.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, none, none)
    };
    (ok != 0).then_some(free)
}

/// Whether the drive of `dir` has so little left that the caches write no more there.
pub fn gone(dir: &Path) -> bool {
    under_floor(free(dir))
}

fn under_floor(free: Option<u64>) -> bool {
    // (A drive that does not say is not taken for a full one.)
    free.is_some_and(|free| free < FLOOR)
}

/// The error of a full disk, where the drive of `dir` is [`gone`].
pub(crate) fn room(dir: &Path) -> io::Result<()> {
    if gone(dir) { Err(io::ErrorKind::StorageFull.into()) } else { Ok(()) }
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

/// Why the shaders were not made before the game, for its process to tell the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unprepared {
    /// Its drive lacks that many gigabytes.
    NoRoom { drive: String, gigabytes: String },
    /// Two tries failed.
    GaveUp,
}

static UNPREPARED: Mutex<Option<Unprepared>> = Mutex::new(None);

/// The game runs without its shaders made, because of `why`.
pub fn unprepared(why: Unprepared) {
    *UNPREPARED.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
}

/// What a folder keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keeps {
    Saves,
    Shaders,
}

/// The lines for the first folder of each that takes no file.
static UNWRITABLE: [Mutex<Option<Vec<String>>>; 2] = [const { Mutex::new(None) }; 2];

/// `dir`, which keeps `what`, takes no file: said in the log, and on the screen once a run.
pub fn unwritable(what: Keeps, dir: &Path, error: &io::Error) {
    let mut lines = UNWRITABLE[what as usize].lock().unwrap_or_else(|e| e.into_inner());
    if lines.is_none() {
        *lines = Some(unwritable_lines(what, dir, error));
        drop(lines);
        let lost = match what {
            Keeps::Saves => "what is played now is lost",
            Keeps::Shaders => "the shaders are made again at every start",
        };
        tracing::error!(folder = %dir.display(), "no file can be written there ({error}): {lost}");
    }
}

/// Something is to be said of a save (`key`), and where it is; on the screen once a run, the first of all that is said of the
/// saves. The log has more.
pub fn of_a_save(key: &'static str, dir: &Path) {
    let mut lines = UNWRITABLE[Keeps::Saves as usize].lock().unwrap_or_else(|e| e.into_inner());
    lines.get_or_insert_with(|| vec![text(key).to_owned(), short(&dir.display().to_string())]);
}

fn unwritable_lines(what: Keeps, dir: &Path, error: &io::Error) -> Vec<String> {
    let what = match what {
        Keeps::Saves => "notice.folder.saves",
        Keeps::Shaders => "notice.folder.shaders",
    };
    let to_do = match error.kind() {
        _ if is_full(error) => Some("notice.folder.free"),
        // (The folder takes files: what is wrong is in it, and no antivirus is to blame.)
        io::ErrorKind::InvalidData | io::ErrorKind::AlreadyExists | io::ErrorKind::Other => None,
        _ => Some("notice.folder.allow"),
    };
    let lines = [text(what).to_owned(), short(&dir.display().to_string())];
    lines.into_iter().chain(to_do.map(|to_do| text(to_do).to_owned())).collect()
}

/// `path`, its middle left out where it is wider than the notices.
fn short(path: &str) -> String {
    const WIDEST: usize = 80;
    let letters: Vec<char> = path.chars().collect();
    if letters.len() <= WIDEST {
        return path.to_owned();
    }
    let (head, tail) = (&letters[..20], &letters[letters.len() - (WIDEST - 23)..]);
    format!("{}...{}", head.iter().collect::<String>(), tail.iter().collect::<String>())
}

/// What the player is told on the screen: of the shaders not made before the game, else of a disk that is full.
fn lines(unprepared: Option<Unprepared>, refused: Option<Refused>) -> Option<Vec<String>> {
    let (what, to_do, args) = match (unprepared, refused) {
        (Some(Unprepared::NoRoom { drive, gigabytes }), _) => {
            ("notice.disk.lacks", "notice.disk.free_some", [drive, gigabytes])
        }
        (_, Some(Refused { full: true, drive, .. })) => {
            ("notice.disk.full", "notice.disk.free_some", [drive, String::new()])
        }
        (Some(Unprepared::GaveUp), _) => ("notice.prepare.gave_up", "notice.prepare.try_again", Default::default()),
        _ => return None,
    };
    Some([what, to_do].map(|key| format(key, &[&args[0], &args[1]])).to_vec())
}

/// Once a second, by the notices' turn (`crate::fg_notice::second`), `taken` when another has the place: said once a
/// run, in the world. Whether it is on the screen.
pub(crate) fn second(taken: bool) -> bool {
    // (A turn of their own for the saves: another word said before is not theirs.)
    static WATCHES: [Mutex<Watch>; 2] = [const { Mutex::new(Watch::new()) }; 2];
    let [saves, shaders] = UNWRITABLE.each_ref().map(|lines| lines.lock().unwrap_or_else(|e| e.into_inner()).clone());
    let shown = rt_notice::turn(&WATCHES[0], saves, taken, |lines| lines);
    let unprepared = UNPREPARED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let other = lines(unprepared, refused()).or(shaders);
    shown | rt_notice::turn(&WATCHES[1], other, taken || shown, |lines| lines)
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
        assert_eq!(lines(None, of.lock().unwrap().clone()), None, "nothing on the screen for it");
        assert!(note(&of, &at(r"\\?\D:\cache\aa\3"), &full), "said again: it can be mended");
        assert!(!note(&of, &at(r"C:\cache\aa\4"), &full));
        let refused = of.lock().unwrap().clone().unwrap();
        assert_eq!((refused.files, refused.full, refused.drive.as_str()), (4, true, "D:"));
        let said = lines(None, Some(refused.clone())).unwrap();
        assert!(said.len() == 2 && said.iter().all(|line| line.contains("D:")), "{said:?}");
        // The preparation says how much, and goes first; one given up has the disk's word before it.
        let lacks = Unprepared::NoRoom { drive: "E:".into(), gigabytes: "4.2".into() };
        let known = lines(Some(lacks), Some(refused.clone())).unwrap();
        assert!(known[0].contains("E:") && known[0].contains("4.2") && known[1].contains("E:"), "{known:?}");
        assert_eq!(lines(Some(Unprepared::GaveUp), Some(refused)), Some(said));
        let gave_up = lines(Some(Unprepared::GaveUp), None).unwrap();
        assert!(gave_up.len() == 2 && gave_up.iter().all(|line| !line.contains('{') && !line.starts_with("notice.")), "{gave_up:?}");
        assert_eq!(drive_of(Path::new("cache/aa")), "cache/aa");
        // The last of a drive is left to the saves; one that does not say has room, as the test's own.
        assert!(under_floor(Some(FLOOR - 1)) && !under_floor(Some(FLOOR)) && !under_floor(None));
        assert!(free(&std::env::temp_dir().join("not there")).is_some_and(|free| free > 0));
    }

    #[test]
    fn every_line_is_there_in_every_language_and_fits() {
        let disk = ["notice.disk.full", "notice.disk.lacks", "notice.disk.free_some"];
        rt_notice::tests::fit(&[&disk[..], &["notice.prepare.gave_up", "notice.prepare.try_again"]].concat());
    }

    #[test]
    fn a_folder_that_takes_no_file_is_named_with_what_is_lost_and_what_to_do() {
        rt_notice::tests::fit(&["notice.folder.saves", "notice.folder.shaders", "notice.folder.allow", "notice.folder.free"]);
        rt_notice::tests::fit(&["notice.save.aside", "notice.save.unread"]);
        let (denied, full) = (io::Error::from_raw_os_error(5), io::Error::from_raw_os_error(112));
        let dir = Path::new(r"C:\Users\someone\Documents\game\data\7952987A");
        let saves = unwritable_lines(Keeps::Saves, dir, &denied);
        assert_eq!(saves[1], dir.display().to_string());
        assert_eq!([&*saves[0], &*saves[2]], [text("notice.folder.saves"), text("notice.folder.allow")]);
        let shaders = unwritable_lines(Keeps::Shaders, dir, &full);
        assert_eq!([&*shaders[0], &*shaders[2]], [text("notice.folder.shaders"), text("notice.folder.free")]);
        // What the host did not refuse is not an antivirus' doing, and is not said to be.
        let wrong = unwritable_lines(Keeps::Saves, dir, &io::ErrorKind::Other.into());
        assert_eq!(wrong, saves[..2]);
        let long = format!(r"C:\{}\saves", "a folder\\".repeat(20));
        let kept = short(&long);
        assert!(kept.chars().count() == 80 && kept.starts_with(r"C:\a folder") && kept.ends_with(r"\saves"), "{kept}");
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
