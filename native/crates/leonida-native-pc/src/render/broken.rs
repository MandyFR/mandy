//! Pipelines the driver's compiler crashes on (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! Such a crash ends the process that compiles, not one pipeline. So that process says in the memory it shares with whoever started it what each of its
//! threads has in hand ([`InHand`]): that memory is still there when the process is not, and costs no write to a disk. Started again, it first makes what
//! was in hand then, one at a time. What it crashes on alone, too, goes on a list on disk ([`Broken`]) and is not compiled any more.
//!
//! A card that is lost ends that process as well, and there another program may be the cause. So such a pipeline is made alone once more, and is listed only
//! when the card was lost over it then, too, and is there again behind that: it makes one again that was made before, or another one, or refuses all that are
//! left. Until then it stays in the shared memory.
//!
//! The names on the list are those of [`super::compiled`]: another description or another code of a program is another pipeline. And the list is for one
//! card, driver and build of Direct3D, as what is kept is; with another one it begins anew.
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::compiled::{HEAD, Name};

/// The list, in the folder of what is kept.
pub(super) const FILE: &str = "broken-2.txt";
const TITLE: &str = "pipelines this driver's compiler does not get through with, for ";
/// Beside it, those the driver was at for so long before play that the player may not have waited ([`Broken::slow`]).
pub(super) const SLOW: &str = "slow.txt";
/// Behind the programs of one the driver was at for too long at a second start as well.
const TWICE_SLOW: &str = " (twice)";
/// The list up to 2.2.5, and its first line. One loss of the card, or a PC without memory, was enough for that one, and nobody can tell which of its lines are
/// such. So the step before play does not read it: what crashes the driver is found again, by two crashes. But that step may be cut short, or not be wanted,
/// and in play such a crash ends the game. So the game believes the old list until the step has gone through everything; then it is deleted.
pub(super) const BEFORE: &str = "broken.txt";
const TITLE_BEFORE: &str = "pipelines this driver's compiler crashes on, for ";
const SLOW_TITLE: &str = "pipelines this driver took too long over before play, so that the game makes them, for ";
/// So many of the list the log names one by one.
const TOLD: usize = 40;

// ---- The list ----------------------------------------------------------------------------------------------------------------------------

/// See the module.
pub(crate) struct Broken {
    path: PathBuf,
    /// The first line: for which card and driver the list is.
    title: String,
    /// By name, with the programs, for people.
    all: Mutex<HashMap<Name, String>>,
    /// Those of the list before ([`BEFORE`]), for the game alone.
    before: HashSet<Name>,
    /// Those the PC had no memory for ([`Self::stands_back`]). Not on the disk.
    for_now: Mutex<HashSet<Name>>,
    /// What the driver compiles now, the one it began with first in front.
    now: Mutex<Vec<(Name, String, Instant)>>,
}

/// The driver compiles a pipeline for as long as this is there.
pub(super) struct Compiling<'a>(&'a Broken, Name);

impl Drop for Compiling<'_> {
    fn drop(&mut self) {
        let mut now = self.0.now();
        if let Some(at) = now.iter().position(|one| one.0 == self.1) {
            now.remove(at);
        }
    }
}

impl Broken {
    /// The list of a folder, for the card and driver `head` names ([`super::compiled::card`]). One that is for another is deleted.
    pub(super) fn open(folder: &Path, head: &[u8; HEAD]) -> Broken {
        Broken::named(folder, FILE, TITLE, head)
    }

    /// The same of what is not made before play, for the driver took too long over it. The game may make it: it is on this list only.
    pub(super) fn slow(folder: &Path, head: &[u8]) -> Broken {
        Broken::named(folder, SLOW, SLOW_TITLE, head)
    }

    /// The list as the game believes it: with those of the one before ([`BEFORE`]), as long as that is there.
    pub(super) fn for_the_game(folder: &Path, head: &[u8; HEAD]) -> Broken {
        let text = std::fs::read_to_string(folder.join(BEFORE)).unwrap_or_default();
        let before = read(&text, &first_line(TITLE_BEFORE, head)).unwrap_or_default().into_keys().collect();
        Broken { before, ..Broken::open(folder, head) }
    }

    /// The step before play went through everything: the list up to 2.2.5 says nothing any more.
    pub(super) fn gone_over(folder: &Path) {
        if std::fs::remove_file(folder.join(BEFORE)).is_ok() {
            tracing::info!("PC renderer: the list up to 2.2.5 of what this driver's compiler crashes on is gone: all of it was tried once more");
        }
    }

    /// Of a list as [`Self::slow`]: those it has once, which are made once more behind all others, and those it has twice, which are the game's.
    pub(super) fn notes(&self) -> [Vec<Name>; 2] {
        let all = self.all();
        [false, true].map(|twice| all.iter().filter(|(_, of)| of.ends_with(TWICE_SLOW) == twice).map(|(name, _)| *name).collect())
    }

    /// The driver was at this one for too long; `twice`: at a start before, too, or it had all the time there is.
    pub(super) fn takes_long(&self, name: Name, of: &str, twice: bool) {
        self.add(name, &format!("{of}{}", if twice { TWICE_SLOW } else { "" }));
    }

    /// All were made that could be, but for those left to the game: only their notes say anything still. (One may have been noted for the second time while it
    /// was made, and is there now.)
    pub(super) fn all_made(&self, but: &[Name]) {
        let mut all = self.all();
        let noted = all.len();
        all.retain(|name, _| but.contains(name));
        if all.len() < noted {
            self.write(&all);
        }
    }

    fn named(folder: &Path, file: &str, title: &str, head: &[u8]) -> Broken {
        let title = first_line(title, head);
        let path = folder.join(file);
        let all = read(&std::fs::read_to_string(&path).unwrap_or_default(), &title).unwrap_or_else(|| {
            let _ = std::fs::remove_file(&path);
            HashMap::new()
        });
        Broken { path, title, all: Mutex::new(all), before: HashSet::new(), for_now: Mutex::default(), now: Mutex::default() }
    }

    fn all(&self) -> MutexGuard<'_, HashMap<Name, String>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> MutexGuard<'_, Vec<(Name, String, Instant)>> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn compiling(&self, name: Name, of: &dyn Display) -> Compiling<'_> {
        self.now().push((name, of.to_string(), Instant::now()));
        Compiling(self, name)
    }

    /// What the driver has been at for the longest time, and how long.
    pub(super) fn longest(&self) -> Option<(Name, String, Duration)> {
        self.now().first().map(|(name, of, since)| (*name, of.clone(), since.elapsed()))
    }

    pub(super) fn has(&self, name: Name) -> bool {
        self.before.contains(&name) || self.all().contains_key(&name) || self.for_now.lock().unwrap_or_else(PoisonError::into_inner).contains(&name)
    }

    /// The PC had no memory for this one, which has another form. It counts as on the list as long as this process lives, and the next start tries it again.
    pub(super) fn stands_back(&self, name: Name) {
        self.for_now.lock().unwrap_or_else(PoisonError::into_inner).insert(name);
    }

    /// Whether any did.
    pub(super) fn has_stood_back(&self) -> bool {
        !self.for_now.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }

    /// The programs of its compute pipelines, by what its lines say. (Of the list before, [`BEFORE`], nobody here knows more than the names.)
    pub(super) fn computes(&self) -> Vec<u64> {
        let hash = |of: &String| u64::from_str_radix(of.strip_prefix("compute ")?, 16).ok();
        let mut all: Vec<u64> = self.all().values().filter_map(hash).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    pub(super) fn names(&self) -> Vec<Name> {
        self.all().keys().copied().collect()
    }

    /// The pipeline is on the list from now on. (Written whole, beside the old one: there are few.) Whether the next start knows that, too.
    pub(super) fn add(&self, name: Name, of: &str) -> bool {
        let mut all = self.all();
        all.insert(name, of.to_owned());
        self.write(&all)
    }

    fn write(&self, all: &HashMap<Name, String>) -> bool {
        let text = sorted(all).into_iter().fold(format!("{}\n", self.title), |text, line| text + &line + "\n");
        let beside = self.path.with_extension("new");
        let written = std::fs::write(&beside, text).and_then(|()| std::fs::rename(&beside, &self.path));
        if let Err(why) = &written {
            tracing::warn!("PC renderer: {}: {why}; the next start tries that pipeline again", self.path.display());
        }
        written.is_ok()
    }

    /// Names them in the log, if there are any.
    pub(super) fn say(&self) {
        if !self.before.is_empty() {
            tracing::warn!("PC renderer: {} pipelines are left out by the list up to 2.2.5, until the step before play has tried them once more", self.before.len());
        }
        let lines = sorted(&self.all());
        if lines.is_empty() {
            return;
        }
        tracing::warn!("PC renderer: {} pipelines this driver's compiler does not get through with are not compiled ({}); where the program has another form, that runs, and the others are left out:", lines.len(), self.path.display());
        lines.iter().take(TOLD).for_each(|line| tracing::warn!("PC renderer: not compiled: {line}"));
    }
}

/// The first line of a list: for which card and driver it is.
fn first_line(title: &str, head: &[u8]) -> String {
    format!("{title}{}", head.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
}

/// What a list has, if it begins with this line.
fn read(text: &str, title: &str) -> Option<HashMap<Name, String>> {
    let mut lines = text.lines();
    let line = |line: &str| line.split_once(' ').and_then(|(name, of)| Some((Name::from_str_radix(name, 16).ok()?, of.to_owned())));
    (lines.next() == Some(title)).then(|| lines.filter_map(line).collect())
}

fn sorted(all: &HashMap<Name, String>) -> Vec<String> {
    let mut lines: Vec<String> = all.iter().map(|(name, of)| format!("{name:032x} {of}")).collect();
    lines.sort_unstable();
    lines
}

// ---- What is in hand ---------------------------------------------------------------------------------------------------------------------

const SLOTS: usize = 128;
const NOTHING: u32 = 0;
/// A thread compiles it, beside others.
const AMONG: u32 = 1;
/// It was in hand when the process crashed: it has to be made alone.
const SUSPECT: u32 = 2;
/// It is made now, and nothing else.
const ALONE: u32 = 3;
/// The card was lost when it was made alone; it is made so again now; and it was lost then, too.
const ONCE: u32 = 4;
const AGAIN: u32 = 5;
const TWICE: u32 = 6;
/// There was no memory for it, though nothing else was made. No other process tries it at this start.
const SHORT: u32 = 7;

#[repr(C)]
struct Slot {
    state: AtomicU32,
    len: AtomicU32,
    name: [AtomicU64; 2],
    text: [AtomicU8; 96],
}

impl Slot {
    fn name(&self) -> Name {
        let [low, high] = [0, 1].map(|i| Name::from(self.name[i].load(Relaxed)));
        high << 64 | low
    }

    fn text(&self) -> String {
        let bytes: Vec<u8> = self.text.iter().take(self.len.load(Relaxed) as usize).map(|b| b.load(Relaxed)).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// The pipelines in hand, in shared memory. (Noughts at first: none.)
#[repr(C)]
pub(super) struct InHand([Slot; SLOTS]);

impl InHand {
    /// A thread begins with a pipeline, called `of`. Its place, for [`Self::ends`]; none is left where more threads are at it than there are places.
    pub(super) fn begins(&self, name: Name, of: &dyn Display) -> Option<usize> {
        // (Whoever crashes while it is only half written has not begun with it.)
        const WRITTEN: u32 = u32::MAX;
        let at = self.0.iter().position(|slot| slot.state.compare_exchange(NOTHING, WRITTEN, Acquire, Relaxed).is_ok())?;
        let slot = &self.0[at];
        [name as u64, (name >> 64) as u64].into_iter().zip(&slot.name).for_each(|(half, to)| to.store(half, Relaxed));
        let text = of.to_string();
        let len = text.bytes().zip(&slot.text).map(|(byte, to)| to.store(byte, Relaxed)).count();
        slot.len.store(len as u32, Relaxed);
        slot.state.store(AMONG, Release);
        Some(at)
    }

    /// A suspect is made now, alone.
    pub(super) fn alone(&self, at: usize) {
        let state = &self.0[at].state;
        state.store(if state.load(Acquire) == ONCE { AGAIN } else { ALONE }, Release);
    }

    pub(super) fn ends(&self, at: usize) {
        self.0[at].state.store(NOTHING, Release);
    }

    /// There was no memory for it, though it was made alone.
    pub(super) fn has_no_memory(&self, at: usize) {
        self.0[at].state.store(SHORT, Release);
    }

    /// Those, for whoever started the process; they are forgotten here.
    pub(super) fn without_memory(&self) -> Vec<Name> {
        let short = |slot: &&Slot| slot.state.compare_exchange(SHORT, NOTHING, Acquire, Relaxed).is_ok();
        self.0.iter().filter(short).map(Slot::name).collect()
    }

    /// For a process that begins: what the one before it had in hand when it crashed. First what it crashed on alone (`found` gets that before it is
    /// forgotten here), then the suspects, with their places. ([`Self::twice`] has the others.)
    pub(super) fn left(&self, found: &mut dyn FnMut(Name, &str)) -> HashMap<Name, usize> {
        let mut suspects = HashMap::new();
        for (at, slot) in self.0.iter().enumerate() {
            match slot.state.load(Acquire) {
                NOTHING | TWICE | SHORT => {}
                ALONE | AGAIN => {
                    found(slot.name(), &slot.text());
                    self.ends(at);
                }
                state @ (AMONG | SUSPECT | ONCE) => {
                    slot.state.store(state.max(SUSPECT), Release);
                    if let Some(twice) = suspects.insert(slot.name(), at) {
                        self.ends(twice);
                    }
                }
                _ => self.ends(at),
            }
        }
        suspects
    }

    /// What was in hand when the process ended, which is forgotten here.
    pub(super) fn give_up(&self) -> Vec<Name> {
        let held = |slot: &&Slot| [AMONG, ALONE, AGAIN].into_iter().any(|state| slot.state.compare_exchange(state, NOTHING, Acquire, Relaxed).is_ok());
        self.0.iter().filter(held).map(Slot::name).collect()
    }

    /// For whoever started the process that crashed: what it had in hand, and whether each was made alone then. (Nothing changes by it.)
    pub(super) fn held(&self) -> Vec<(bool, String)> {
        let held = |slot: &Slot| match slot.state.load(Acquire) {
            state @ (AMONG | ALONE | AGAIN) => Some((state != AMONG, format!("{:032x} {}", slot.name(), slot.text()))),
            _ => None,
        };
        self.0.iter().filter_map(held).collect()
    }

    /// What is being made now. (Nothing changes by it.)
    pub(super) fn now(&self) -> Vec<(Name, String)> {
        let made = |slot: &&Slot| [AMONG, ALONE, AGAIN].contains(&slot.state.load(Acquire));
        self.0.iter().filter(made).map(|slot| (slot.name(), slot.text())).collect()
    }

    pub(super) fn called(&self, at: usize) -> String {
        self.0[at].text()
    }

    /// For whoever started the process: it lost the card. That says less of what was made alone than a crash does.
    pub(super) fn lost(&self) {
        for slot in &self.0 {
            for (made, then) in [(ALONE, ONCE), (AGAIN, TWICE)] {
                let _ = slot.state.compare_exchange(made, then, Acquire, Relaxed);
            }
        }
    }

    /// Those the card was lost over twice when nothing else was made, with their places. They stay until [`Self::ends`].
    pub(super) fn twice(&self) -> Vec<(Name, String, usize)> {
        let of = |(at, slot): (usize, &Slot)| (slot.state.load(Acquire) == TWICE).then(|| (slot.name(), slot.text(), at));
        self.0.iter().enumerate().filter_map(of).collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use windows::Win32::Graphics::Direct3D12::ID3D12Device2;

    use super::*;
    use crate::render::compiled::tests::folder;

    /// Programs' hashes with a comma between them: a process with this crashes when it makes a pipeline of one. Behind one with `?` it does so only as
    /// long as the file [`ONCE`] names is not there, which it makes. Of one with `!` it takes memory instead, until somebody ends it.
    pub(in crate::render) const CRASHES: &str = "LEONIDA_NATIVE_TEST_CRASHES";
    pub(in crate::render) const ONCE: &str = "LEONIDA_NATIVE_TEST_CRASHED";
    /// So many bytes it takes at a time, ten times a second for four seconds.
    pub(in crate::render) const TAKEN: usize = 256 << 20;

    /// Does as a driver whose compiler crashes on a pipeline called `of`.
    pub(in crate::render) fn crash_on_purpose(of: &dyn Display) {
        use windows::Win32::System::Diagnostics::Debug::{SEM_NOGPFAULTERRORBOX, SetErrorMode};
        let Ok(all) = std::env::var(CRASHES) else { return };
        let of = of.to_string();
        if all.split(',').any(|hash| hash.strip_suffix('!').is_some_and(|hash| of.contains(hash))) {
            // (Asked for and not touched.)
            let mut taken = Vec::new();
            for _ in 0..40 {
                taken.push(std::hint::black_box(Vec::<u8>::with_capacity(TAKEN)));
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            return;
        }
        let first = || std::fs::File::create_new(std::env::var(ONCE).expect("a file")).is_ok();
        let crashes = all.split(',').any(|hash| of.contains(hash.trim_end_matches('?')) && (!hash.ends_with('?') || first()));
        if crashes {
            // (So that the others have begun with something, too.)
            std::thread::sleep(std::time::Duration::from_millis(100));
            // SAFETY: none: this is to crash as a driver does. (Without Windows' own report of it.)
            unsafe {
                SetErrorMode(SEM_NOGPFAULTERRORBOX);
                std::ptr::without_provenance_mut::<u32>(8).write_volatile(1);
            }
        }
    }

    /// The same of a process that loses its card when it makes one of these (`?`: only as long as the file [`LOST`] names is not there, which it makes).
    pub(in crate::render) const LOSES: &str = "LEONIDA_NATIVE_TEST_LOSES";
    pub(in crate::render) const LOST: &str = "LEONIDA_NATIVE_TEST_LOST";

    /// And of a process whose driver says that it has no memory for one of these, whatever the PC has.
    pub(in crate::render) const REFUSES: &str = "LEONIDA_NATIVE_TEST_REFUSES";

    pub(in crate::render) fn refuse_on_purpose(of: &dyn Display) -> Result<(), String> {
        let (all, of) = (std::env::var(REFUSES).unwrap_or_default(), of.to_string());
        let refused = all.split(',').any(|hash| !hash.is_empty() && of.contains(hash));
        // (Long enough for whoever looks at the memory meanwhile.)
        std::thread::sleep(std::time::Duration::from_millis(if refused { 300 } else { 0 }));
        if refused { Err(format!("the card refuses it: {}", windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY))) } else { Ok(()) }
    }

    /// And of a process whose driver waits for good over one of these; or works at it for so many milliseconds (`<hash>:<ms>`), 0 for ever.
    pub(in crate::render) const STAYS: &str = "LEONIDA_NATIVE_TEST_STAYS";
    pub(in crate::render) const SPINS: &str = "LEONIDA_NATIVE_TEST_SPINS";
    /// Meanwhile that process has the lowest rank, and into this file goes how many milliseconds of the processor it had.
    pub(in crate::render) const LAST: &str = "LEONIDA_NATIVE_TEST_LAST";

    /// Does as a driver whose compiler does not come back from a pipeline called `of`, or not for long.
    pub(in crate::render) fn stay_on_purpose(of: &dyn Display) {
        let (stays, spins, of) = (std::env::var(STAYS).unwrap_or_default(), std::env::var(SPINS).unwrap_or_default(), of.to_string());
        while stays.split(',').any(|hash| !hash.is_empty() && of.contains(hash)) {
            std::thread::park();
        }
        let ms = spins.split(',').filter_map(|one| one.split_once(':')).find(|(hash, _)| of.contains(hash)).map(|(_, ms)| ms.parse::<u128>().expect("a number"));
        let last = std::env::var_os(LAST).filter(|_| ms.is_some());
        if last.is_some() {
            use windows::Win32::System::Threading::{GetCurrentProcess, IDLE_PRIORITY_CLASS, SetPriorityClass};
            // SAFETY: this process's own rank.
            unsafe { SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS) }.expect("the lowest rank");
        }
        let (began, had) = (Instant::now(), crate::render::stuck::processor());
        while ms.is_some_and(|ms| ms == 0 || began.elapsed().as_millis() < ms) {
            std::hint::spin_loop();
        }
        if let Some(file) = last {
            std::fs::write(file, (crate::render::stuck::processor() - had).as_millis().to_string()).expect("what it had");
        }
    }

    /// Loses the card, for this process alone, when a pipeline called `of` is made. (With `<hash>=<n>`: so many times.)
    pub(in crate::render) fn lose_the_card_on_purpose(device: &ID3D12Device2, of: &dyn Display) {
        let all = std::env::var(LOSES).unwrap_or_default();
        let of = of.to_string();
        let first = |time: &str| match std::fs::File::create_new(std::env::var(LOST).expect("a file") + time) {
            Err(why) if why.kind() != std::io::ErrorKind::AlreadyExists => panic!("nobody can tell whether this is the first time: {why}"),
            made => made.is_ok(),
        };
        let loses = |hash: &str| match hash.split_once('=') {
            Some((hash, times)) => of.contains(hash) && (0..times.parse::<u32>().expect("a number")).any(|time| first(&time.to_string())),
            None => !hash.is_empty() && of.contains(hash.trim_end_matches('?')) && (!hash.ends_with('?') || first("")),
        };
        if all.split(',').any(loses) {
            // (So that the others have begun with something, too.)
            std::thread::sleep(std::time::Duration::from_millis(100));
            crate::render::testgpu::take_away(device);
        }
    }

    #[test]
    fn what_the_driver_is_at_for_longest_is_known() {
        let at = folder("compiling");
        let list = Broken::open(&at, &[1; HEAD]);
        assert!(list.longest().is_none());
        let first = list.compiling(5, &"compute 5");
        std::thread::sleep(Duration::from_millis(20));
        let second = list.compiling(6, &"compute 6");
        let (name, of, since) = list.longest().unwrap();
        assert!((name, &*of) == (5, "compute 5") && since >= Duration::from_millis(20));
        drop(first);
        assert!(list.longest().is_some_and(|(name, _, since)| name == 6 && since < Duration::from_secs(5)));
        drop(second);
        assert!(list.longest().is_none());
        // Where nothing can be written, the next start would not know.
        assert!(!list.add(5, "compute 5"));
        let _ = std::fs::remove_dir_all(&at);
    }

    #[test]
    fn the_list_is_for_one_card_and_driver() {
        let at = folder("broken");
        std::fs::create_dir_all(&at).unwrap();
        let open = |driver| Broken::open(&at, &[driver; HEAD]);
        let list = open(1);
        assert!(!list.has(5) && !at.join(FILE).exists());
        list.add(5, "compute 0000000000000007");
        list.add(Name::MAX, "mesh 0000000000000001 with pixel 0000000000000002");
        assert!(list.has(5) && list.has(Name::MAX) && !list.has(6));
        let list = open(1);
        assert_eq!(sorted(&list.all()), [
            "00000000000000000000000000000005 compute 0000000000000007",
            "ffffffffffffffffffffffffffffffff mesh 0000000000000001 with pixel 0000000000000002",
        ]);
        // What the driver only takes too long over is on a list of its own, for one driver as well.
        let slow = |driver| Broken::slow(&at, &[driver; 7]);
        slow(1).add(9, "compute 0000000000000009");
        assert_eq!((slow(1).names(), open(1).has(9), list.names().len()), (vec![9], false, 2));
        // The first time it is only noted, the second time it is the game's.
        slow(1).add(8, &format!("compute 0000000000000008{TWICE_SLOW}"));
        assert_eq!(slow(1).notes(), [vec![9], vec![8]]);
        // When all are made but what is left to the game, no other note stays, however often it was noted.
        slow(1).takes_long(10, "compute 000000000000000a", true);
        slow(1).all_made(&[8]);
        assert_eq!(slow(1).notes(), [vec![], vec![8]]);
        assert!(slow(2).names().is_empty() && slow(1).names().is_empty() && open(1).has(5));
        // Another driver: everything is tried again, and the old list does not come back.
        assert!(!open(2).has(5) && !open(1).has(5));
        // Up to 2.2.5 one loss of the card was enough for the list, whoever had brought it down, and so was a PC without memory. The step before play does not
        // believe it. But the game does, until that step has gone through everything: it may be cut short, and one that does crash the driver ends the game.
        let before = |driver: &str| format!("pipelines this driver's compiler crashes on, for {}\n0000000000000000000000000000000b compute 000000000000000b\n", driver.repeat(HEAD));
        let game = |driver| Broken::for_the_game(&at, &[driver; HEAD]);
        std::fs::write(at.join(BEFORE), before("01")).unwrap();
        for _ in 0..2 {
            assert_eq!((open(1).has(11), game(1).has(11), at.join(BEFORE).exists()), (false, true, true));
        }
        // What the step finds meanwhile the game knows as well, and nothing of the old list gets into the new one.
        open(1).add(5, "compute 0000000000000007");
        let both = game(1);
        both.add(6, "compute 0000000000000006");
        assert_eq!([5, 6, 11, 12].map(|name| both.has(name)), [true, true, true, false]);
        assert_eq!([5, 6, 11].map(|name| open(1).has(name)), [true, true, false]);
        // (Of another card or driver it says nothing here.)
        assert!(!Broken::for_the_game(&at, &[3; HEAD]).has(11) && at.join(BEFORE).exists());
        Broken::gone_over(&at);
        assert!(!at.join(BEFORE).exists() && !game(1).has(11));
        std::fs::write(at.join(FILE), "something else\n00000000000000000000000000000005 x\n").unwrap();
        assert!(!open(1).has(5));
        let _ = std::fs::remove_dir_all(&at);
    }

    /// What there was no memory for alone is no suspect of the next process: whoever started them all takes it, once, and hands it on as one to pass over.
    #[test]
    fn what_there_was_no_memory_for_is_handed_on() {
        // SAFETY: noughts are what it begins with.
        let hand: Box<InHand> = unsafe { Box::new(std::mem::zeroed()) };
        let [five, six] = [5, 6].map(|name| hand.begins(name, &"a pipeline").unwrap());
        assert_eq!(hand.left(&mut |_, _| panic!("nobody crashed alone")).len(), 2);
        hand.alone(five);
        hand.has_no_memory(five);
        assert!(hand.held().is_empty() && hand.now().is_empty());
        assert_eq!((hand.without_memory(), hand.without_memory()), (vec![5], vec![]));
        assert_eq!(hand.left(&mut |_, _| panic!("nobody crashed alone")), HashMap::from([(6, six)]));
    }

    #[test]
    fn what_was_in_hand_is_made_alone_and_what_crashes_then_is_found() {
        // SAFETY: atomics, for which noughts will do.
        let hand: Box<InHand> = unsafe { Box::new(std::mem::zeroed()) };
        let left = |found: &mut Vec<(Name, String)>| hand.left(&mut |name, of| found.push((name, of.to_owned())));
        let mut found = Vec::new();
        assert!(left(&mut found).is_empty());
        let big = Name::MAX - 5;
        let places = [(1, "one"), (big, "two"), (3, "three")].map(|(name, of)| hand.begins(name, &of).unwrap());
        hand.ends(places[0]);
        // It crashed with two in hand.
        assert_eq!(hand.held(), [(false, format!("{big:032x} two")), (false, format!("{:032x} three", 3))]);
        let suspects = left(&mut found);
        assert_eq!((suspects.len(), suspects[&big], suspects[&3], hand.called(places[1])), (2, places[1], places[2], "two".into()));
        // The first goes well, the other crashes again.
        hand.alone(places[1]);
        hand.ends(places[1]);
        hand.alone(places[2]);
        assert_eq!(hand.held(), [(true, format!("{:032x} three", 3))]);
        assert!(found.is_empty() && left(&mut found).is_empty());
        assert_eq!(found, [(3, "three".to_owned())]);
        assert!(left(&mut found).is_empty() && found.len() == 1);
        // What the driver was at for too long is given up, alone or not: the next process does not find it here.
        hand.begins(big, &"slow").unwrap();
        hand.alone(hand.begins(4, &"slow, too").unwrap());
        assert_eq!((hand.give_up(), hand.held().len(), hand.give_up().len()), (vec![big, 4], 0, 0));
        assert!(left(&mut found).is_empty() && found.len() == 1);
        // It crashes before it comes to a suspect: that stays one.
        hand.begins(9, &"x".repeat(200)).unwrap();
        assert_eq!((left(&mut found).len(), left(&mut found).len(), hand.called(0)), (1, 1, "x".repeat(96)));
        // The card was lost while one was made alone: anybody may have done that. It is made alone once more, and only then it is one of those the card is
        // lost over, which stay here until somebody has listed them.
        let hand: Box<InHand> = unsafe { Box::new(std::mem::zeroed()) };
        let left = |found: &mut Vec<(Name, String)>| hand.left(&mut |name, of| found.push((name, of.to_owned())));
        let mut found = Vec::new();
        let at = hand.begins(7, &"seven").unwrap();
        hand.lost();
        for time in 1..=2 {
            assert_eq!((left(&mut found), hand.twice().len()), (HashMap::from([(7, at)]), 0), "{time}");
            hand.alone(at);
            assert_eq!(hand.held(), [(true, format!("{:032x} seven", 7))]);
            hand.lost();
        }
        for _ in 0..2 {
            assert_eq!((left(&mut found).len(), found.len(), hand.twice()), (0, 0, vec![(7, "seven".to_owned(), at)]));
        }
        hand.ends(at);
        assert!(hand.twice().is_empty());
        // One the driver crashes on alone is found at once, also when the card was lost over it before.
        hand.begins(8, &"eight").unwrap();
        for crashes in [false, true] {
            left(&mut found);
            hand.alone(at);
            if !crashes {
                hand.lost();
            }
        }
        assert_eq!((left(&mut found).len(), found.len(), hand.twice().len()), (0, 1, 0));
        // More threads than places.
        (0..SLOTS).for_each(|n| assert!(hand.begins(n as Name, &"").is_some()));
        assert!(hand.begins(500, &"").is_none());
    }
}
