//! Which pipelines are finished for this program (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! What [`super::compiled`] keeps is the first half of the compiler's work. The other half, the code the card runs, the driver gives to Windows, which keeps
//! it in a folder that belongs to the path of the program ([`Place`]) and says nowhere what it has. So the names of those that are finished are written
//! down here, one file for each such folder. It begins with the card, its driver and the time Windows' file was made: if somebody empties the folder,
//! as Windows offers when it tidies up, there is another file afterwards, and everything is finished once more.
//!
//! That file can also stay and lose some of what it had. Then the names promise what is not there, and each such pipeline costs the driver 50 ms and more
//! when a draw first wants it. The next step before play goes through all of them once more if the file is too short for its names, or if the game has met
//! some ([`Watch`]): what is there loads in a millisecond or two, what is not is made from its first half. That is done once for each file ([`Mark`]).
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use super::compiled::{HEAD, Name, card_alone};
use super::driver::Place;
use super::driver_profile::NVIDIA;

const TAG: &[u8; 8] = b"HPCDONE2";
/// Before, names were also written down where Windows had been told to keep nothing ([`super::driver::with_its_own`]).
const BEFORE: &[u8; 8] = b"HPCDONE1";
/// So those only count if Windows' file has at least so many bytes for each. (111,000 took 12,800 each.)
const LEAST: u64 = 4096;
const EACH: usize = size_of::<Name>();

/// See the module.
pub(super) struct Finished {
    /// The file, written at its end only, and what stands in it.
    known: Mutex<(File, HashSet<Name>)>,
}

impl Finished {
    /// `folder`: where the first halves are kept, `head`: what theirs begin with ([`super::compiled::card`]).
    pub(super) fn open(folder: &Path, head: &[u8; HEAD], place: &Place) -> std::io::Result<Finished> {
        let [begins, before] = [TAG, BEFORE].map(|tag| [&tag[..], head, &place.made.to_le_bytes()].concat());
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(folder.join(format!("finished-{}.bin", place.name)))?;
        let (mut have, mut known) = (Vec::new(), HashSet::new());
        if place.can_resume(folder) {
            file.read_to_end(&mut have)?;
        }
        if let Some(names) = have.strip_prefix(&before[..]) {
            let n = (names.len() / EACH) as u64;
            if place.bytes >= n * LEAST {
                file.seek(SeekFrom::Start(0))?;
                file.write_all(TAG)?;
                have[..TAG.len()].copy_from_slice(TAG);
            } else {
                tracing::info!("PC renderer: Windows has {} KiB for {n} pipelines that were to be finished: they are finished once more", place.bytes >> 10);
            }
        }
        if let Some(names) = have.strip_prefix(&begins[..]) {
            known.extend(names.as_chunks::<EACH>().0.iter().map(|name| Name::from_le_bytes(*name)));
            // (The last one may have been cut short.)
            let whole = (begins.len() + names.len() / EACH * EACH) as u64;
            file.set_len(whole)?;
            file.seek(SeekFrom::Start(whole))?;
        } else {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&begins)?;
        }
        place.remember_sizes(folder)?;
        Ok(Finished { known: Mutex::new((file, known)) })
    }

    pub(super) fn has(&self, name: Name) -> bool {
        self.known.lock().unwrap_or_else(PoisonError::into_inner).1.contains(&name)
    }

    /// The driver has finished it. (If that cannot be written down, it is done once more at another start.)
    pub(super) fn add(&self, name: Name) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if known.1.insert(name) {
            let _ = known.0.write_all(&name.to_le_bytes());
        }
    }
}

/// `0`: the names are believed, whatever became of the file.
const REPAIRS: &str = "LEONIDA_NATIVE_RENDER_REPAIR";
/// So long the driver works on a pipeline from disk whose other half is gone. (Waiting for the lock of Windows' file is no work.)
const SLOW: Duration = Duration::from_millis(50);
/// With so many of them in one run it is no accident. (Players' logs had none to two, or eleven and more.)
const MANY: u32 = 6;
/// Of fewer names the length of the file says nothing yet: the last of it may still be in Windows' journal.
const TELLING: u64 = 10_000;

/// Whether what was lost is looked for.
pub(super) fn repairs() -> bool {
    super::stays_on(REPAIRS)
}

/// What is known of a file besides its names: that it lost some, and that all were gone through again for that.
pub(super) struct Mark {
    finished: PathBuf,
    stale: PathBuf,
    repaired: PathBuf,
    /// The card, its driver and the file it is about.
    says: Vec<u8>,
    nvidias: bool,
}

impl Mark {
    /// `head`: names the card ([`super::compiled::card`], [`super::card::amd_comes_first`]). None if nobody knows where the finished half is.
    pub(super) fn of(folder: &Path, head: &[u8], place: &Place) -> Option<Mark> {
        let file = |what: &str| folder.join(format!("{what}-{}.bin", place.name));
        let card = card_alone(head);
        // (Making them anew may give AMD's driver one more archive, and all of them another name. That is no reason to do it again.)
        let made = if place.is_amd() { 0 } else { place.made };
        (!place.name.is_empty()).then(|| Mark {
            finished: file("finished"),
            stale: file("stale"),
            repaired: file("repaired"),
            says: [&b"HPCSTAL1"[..], card, &made.to_le_bytes()].concat(),
            nvidias: card.starts_with(&NVIDIA.to_le_bytes()),
        })
    }

    fn stands(&self, file: &Path) -> bool {
        std::fs::read(file).is_ok_and(|have| have == self.says)
    }

    /// Whether the names are not to be believed: the game said so, or Windows' file says it. `was`: as it was when nothing was missing.
    pub(super) fn is_stale(&self, was: &Place) -> bool {
        self.stands(&self.stale) || !self.stands(&self.repaired) && was.today().is_some_and(|now| self.lacks(was, &now))
    }

    /// Whether the same file is shorter than it was, or too short for its names. (How much other makers' drivers put there nobody has measured.)
    fn lacks(&self, was: &Place, now: &Place) -> bool {
        let short = || {
            let names = std::fs::metadata(&self.finished).map_or(0, |file| file.len() / EACH as u64);
            names >= TELLING && now.bytes < names * LEAST
        };
        now.made == was.made && (now.bytes < was.bytes || self.nvidias && short())
    }

    /// Takes the names back, before the process that compiles opens them. Whether that went well.
    pub(super) fn settle(&self) -> bool {
        // (First that it is done: whatever fails behind this, no start does it again and again.)
        let done = std::fs::write(&self.repaired, &self.says).and_then(|()| {
            [&self.stale, &self.finished].into_iter().try_for_each(|file| match std::fs::remove_file(file) {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(why),
                _ => Ok(()),
            })
        });
        done.inspect_err(|why| tracing::warn!(%why, "PC renderer: the names of finished pipelines cannot be taken back")).is_ok()
    }
}

/// Counts, while the game runs, what was to be finished and was not.
struct Watch {
    mark: Mark,
    slow: AtomicU32,
}

impl Watch {
    fn new(mark: Mark) -> Watch {
        Watch { mark, slow: AtomicU32::new(0) }
    }

    /// A draw waited for a pipeline from disk, and its thread was at work for so long.
    fn loaded(&self, work: Duration) {
        if work < SLOW || self.slow.fetch_add(1, Relaxed) + 1 != MANY {
            return;
        }
        let what = format!("{MANY} pipelines that were finished took the driver {} ms and more: their finished half is gone", SLOW.as_millis());
        if self.mark.stands(&self.mark.repaired) {
            tracing::warn!("PC renderer: {what}, though all were gone through again before; that is not done twice");
        } else if let Err(why) = std::fs::write(&self.mark.stale, &self.mark.says) {
            tracing::warn!(%why, "PC renderer: {what}, and the next start cannot be told");
        } else {
            tracing::warn!("PC renderer: {what}; the next start goes through all of them and makes what is missing ({REPAIRS}=0: it does not)");
        }
    }
}

static WATCH: OnceLock<Watch> = OnceLock::new();

/// Nothing is missing, by what is written down: what is slow from now on was lost.
pub(super) fn watch(mark: Option<Mark>) {
    if let Some(mark) = mark.filter(|_| repairs()) {
        let _ = WATCH.set(Watch::new(mark));
    }
}

/// See [`Watch::loaded`].
pub(super) fn loaded(work: Duration) {
    if let Some(watch) = WATCH.get() {
        watch.loaded(work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::compiled::tests::folder;

    #[test]
    fn names_from_before_count_only_if_windows_has_something_of_them() {
        let at = folder("finished-before");
        std::fs::create_dir_all(&at).unwrap();
        let file = at.join("finished-5b2c.bin");
        let open = |bytes| Finished::open(&at, &[1; HEAD], &Place { name: "5b2c".into(), made: 100, bytes, ..Default::default() }).unwrap();
        let before = || {
            let names: Vec<u8> = [7 as Name, 8].iter().flat_map(|name| name.to_le_bytes()).collect();
            std::fs::write(&file, [&BEFORE[..], &[1; HEAD], &100u64.to_le_bytes(), &names].concat()).unwrap();
        };
        before();
        assert!(open(2 * LEAST).has(7));
        // (Asked once: from now on they count, however long the file is.)
        let again = open(0);
        assert!(again.has(7) && again.has(8));
        again.add(9);
        drop(again);
        assert!(open(0).has(9));
        before();
        assert!(!open(2 * LEAST - 1).has(7));
        open(0).add(8);
        assert!(open(0).has(8) && !open(0).has(7));
        let _ = std::fs::remove_dir_all(&at);
    }

    /// A card's head as [`super::super::compiled::card`] makes it, of this maker and driver.
    fn head(maker: u32, driver: u8) -> Vec<u8> {
        [&b"HPCPIPE1"[..], &maker.to_le_bytes(), &[0; 12], &[driver; 8], &[9; HEAD - 32]].concat()
    }

    fn emptied(name: &str) -> PathBuf {
        let at = folder(name);
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        at
    }

    /// (`today` finds no such file of Windows' here: only the marks speak.)
    fn windows(made: u64, bytes: u64) -> Place {
        Place { name: "5b2c".into(), made, bytes, ..Default::default() }
    }

    fn drive(mark: Mark, draws: u32, work: Duration) {
        let watch = Watch::new(mark);
        (0..draws).for_each(|_| watch.loaded(work));
    }

    #[test]
    fn a_healthy_run_leaves_no_mark() {
        let at = emptied("finished-healthy");
        let (head, place) = (head(NVIDIA, 1), windows(5, 0));
        let mark = || Mark::of(&at, &head, &place).unwrap();
        drive(mark(), 100_000, Duration::from_millis(2));
        drive(mark(), 1000, SLOW - Duration::from_micros(1));
        drive(mark(), MANY - 1, Duration::from_millis(900));
        assert!(!mark().is_stale(&place));
        assert_eq!(std::fs::read_dir(&at).unwrap().count(), 0);
        assert!(Mark::of(&at, &head, &Place::default()).is_none(), "nobody knows where the finished half is");
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn what_was_lost_is_looked_for_once_for_each_file_and_driver() {
        let at = emptied("finished-stale");
        let place = windows(5, 0);
        let mark = |driver, place: &Place| Mark::of(&at, &head(NVIDIA, driver), place).unwrap();
        let open = || Finished::open(&at, &[1; HEAD], &place).unwrap();
        open().add(7);
        drive(mark(1, &place), 40, Duration::from_millis(100));
        assert!(mark(1, &place).is_stale(&place) && open().has(7), "the game itself takes nothing back");
        assert!(!mark(2, &place).is_stale(&place) && !mark(1, &windows(6, 0)).is_stale(&place), "another driver or file is not meant");
        assert!(mark(1, &place).settle());
        assert!(!mark(1, &place).is_stale(&place) && !open().has(7));
        // It did not help: that is said, and not done at every start.
        drive(mark(1, &place), 40, Duration::from_millis(100));
        assert!(!mark(1, &place).is_stale(&place));
        // Another file, or another driver, may be gone through once, too.
        for (driver, place) in [(1, windows(6, 0)), (2, windows(6, 0))] {
            drive(mark(driver, &place), 40, Duration::from_millis(100));
            assert!(mark(driver, &place).is_stale(&place) && mark(driver, &place).settle());
        }
        std::fs::remove_dir_all(at).unwrap();
    }

    /// Whoever comes before the device knows less of the card, and AMD's archives get another name when there is one more.
    #[test]
    fn amds_mark_is_the_same_before_the_device_and_with_one_more_archive() {
        let at = emptied("finished-stale-amd");
        let (head, place) = (head(0x1002, 1), |made| Place { name: "amd-abba".into(), made, ..Default::default() });
        drive(Mark::of(&at, &head, &place(7)).unwrap(), MANY, SLOW);
        let before = Mark::of(&at, &head[8..32], &place(7)).unwrap();
        assert!(before.is_stale(&place(7)) && before.settle());
        drive(Mark::of(&at, &head, &place(8)).unwrap(), MANY, SLOW);
        assert!(!Mark::of(&at, &head, &place(8)).unwrap().is_stale(&place(8)));
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn a_file_too_short_for_its_names_lacks_some() {
        let at = emptied("finished-short");
        let mark = |maker| Mark::of(&at, &head(maker, 1), &windows(5, 0)).unwrap();
        let names = |n: u64| std::fs::write(at.join("finished-5b2c.bin"), vec![0; n as usize * EACH]).unwrap();
        let least = TELLING * LEAST;
        names(TELLING);
        let nvidias = mark(NVIDIA);
        assert!(!nvidias.lacks(&windows(5, least), &windows(5, least)) && !nvidias.lacks(&windows(5, least), &windows(5, 2 * least)));
        assert!(nvidias.lacks(&windows(5, least), &windows(5, least - 1)), "it had more");
        assert!(nvidias.lacks(&windows(5, 0), &windows(5, least - 1)), "it never had enough");
        assert!(!nvidias.lacks(&windows(5, least), &windows(6, 0)), "another file has names of its own");
        assert!(!mark(0x8086).lacks(&windows(5, 0), &windows(5, least - 1)));
        assert!(mark(0x8086).lacks(&windows(5, 2), &windows(5, 1)));
        names(TELLING - 1);
        assert!(!nvidias.lacks(&windows(5, 0), &windows(5, 0)));
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn amd_completion_index_checks_each_archive_without_a_ready_marker() {
        let at = folder("finished-amd");
        std::fs::create_dir_all(&at).unwrap();
        let open = |a, b| {
            let place = Place { name: "amd-abba".into(), made: 7, bytes: a + b, sizes: vec![a, b] };
            Finished::open(&at, &[3; HEAD], &place).unwrap()
        };
        open(1000, 200).add(41);
        assert!(open(1000, 250).has(41));
        assert!(!open(100, 1200).has(41));
        open(100, 1200).add(42);
        assert!(open(100, 1200).has(42));
        std::fs::write(at.join("amd-abba.sizes"), [3; 11]).unwrap();
        assert!(!open(100, 1200).has(42));
        open(100, 1200).add(43);
        std::fs::remove_file(at.join("amd-abba.sizes")).unwrap();
        assert!(!open(100, 1200).has(43));
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn what_is_finished_is_known_the_next_time_for_the_same_driver_and_place() {
        let at = folder("finished");
        std::fs::create_dir_all(&at).unwrap();
        let place = |name: &str, made| Place { name: name.into(), made, bytes: 0, ..Default::default() };
        let open = |head: u8, place: &Place| Finished::open(&at, &[head; HEAD], place).unwrap();
        let here = place("5b2c", 100);
        let first = open(1, &here);
        assert!(!first.has(7));
        [7, 8, 7, u128::MAX].into_iter().for_each(|name| first.add(name));
        assert!(first.has(7) && first.has(u128::MAX) && !first.has(9));
        drop(first);
        let file = at.join("finished-5b2c.bin");
        let len = || std::fs::metadata(&file).unwrap().len();
        assert_eq!(len() as usize, 8 + HEAD + 8 + 3 * EACH, "each once");
        // Another program's are its own.
        assert!(!open(1, &place("77", 100)).has(7));
        // Killed while it wrote the last one.
        OpenOptions::new().write(true).open(&file).unwrap().set_len(len() - 1).unwrap();
        let again = open(1, &here);
        assert!(again.has(7) && again.has(8) && !again.has(u128::MAX));
        again.add(9);
        drop(again);
        let again = open(1, &here);
        assert!(again.has(8) && again.has(9));
        drop(again);
        // Another driver, or the folder was emptied: nothing is.
        assert!(!open(2, &here).has(7));
        open(2, &here).add(7);
        assert!(open(2, &here).has(7) && !open(2, &place("5b2c", 101)).has(7));
        let _ = std::fs::remove_dir_all(&at);
    }
}
