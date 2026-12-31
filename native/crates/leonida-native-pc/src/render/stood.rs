//! In which of our lists the card stood when it was lost, and at which program: known at the first loss, on every card.
//!
//! What the runtime can keep of that ([`super::crash`]) has the card take about a fifth longer for a frame, so it is on in the start after a loss alone.
//! A card that is lost once in two hours is never lost in that one: of 27 reports of lost cards none from an NVIDIA or an AMD card named a program.
//!
//! So the card itself writes a number as it begins a list, another once all of the list is done, and one as each program (or piece of work of ours) is
//! begun. The memory is this process's, lent to the device, and is still there when the device is not.
//!
//! The last of them is written by the card's front end, which stops at the first wait for what is before it. So it stands behind the barriers of
//! its piece ([`is_next`]): in front of them it would be written while the card still stands at the work before, and the report would name a program that
//! never ran. (Until 12-30 it stood there.) A piece whose barrier waits for everything is begun once all before it is done. Those without such a wait run
//! beside each other, and any of them may be the one the card stands at: the report says how many they are. It says "most likely", for
//! Direct3D promises of such a number only that it is written "after all preceding commands in the command stream have started" (Microsoft's page on
//! `D3D12_WRITEBUFFERIMMEDIATE_MODE`, `MARKER_IN`); that the front end stops at a wait is how cards are built. (The card could say itself what is done, by one
//! more number a piece. Measured on an RTX 3090 that second number costs it 0.2 to 0.3 us each, behind a wait.) Which of a list's programs were in use for the first time is told as
//! well: the one that all losses of a kind have in common was, each time.
//!
//! **What is done.** One list has more than three hundred pieces that wait for nothing, and cards are lost there: the last that was begun says nothing of which one stands. So
//! in front of every [`EVERY`]th piece since the last wait the card writes that all before it is done, once it is (`MARKER_OUT`: "after all preceding commands have completed").
//! No piece waits for that. If a later one was begun and that number is not there, one of those in between is not done, and the report names them first.
//! `LEONIDA_NATIVE_CARD_MARKS_DONE=<n>`: every nth piece, 1 each, 0 none. In the start after a loss it is each.
//!
//! (`LEONIDA_NATIVE_CARD_MARKS=0`: nothing is written. As the usual engine's marks are, `leonida-gpu` `standing.rs`.)
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt::Write;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
use windows::core::Interface;

use super::recorder::Open;
use super::steps::{self, Does, Step, Steps};

/// Lists that have marks, by their number.
const LISTS: usize = 2048;
/// Places for lists that no recorder has: some hundred are used again and again.
const ASIDE: usize = 256;
/// Numbers of a list: written as it begins, once it is done, and as it goes on with a piece of its work (which one, from 1 on), or on Intel's cards with a step
/// of its work on structures for rays ([`super::steps`]); and how many pieces of its work are done for sure.
const WORDS: usize = 5;
const BEGUN: usize = 0;
const ENDED: usize = 1;
const PROGRAM: usize = 2;
const STEP: usize = 3;
const DONE: usize = 4;
/// Beside the number of a piece: it waited until all before it was done.
const WAITED: u32 = 1 << 31;
/// The same: it waited for nothing, and in front of it the card writes that all before it is done, once it is.
const NOTED: u32 = 1 << 30;
/// The number itself.
const NUMBER: u32 = NOTED - 1;
/// So many pieces that wait for nothing are begun between two such notes.
const EVERY: u32 = 32;
/// Programs have numbers from here on; below are the kinds of our own work ([`super::clock`]), and three that it does not count.
const FIRST: u32 = 16;
/// The title asks for the card's time.
pub(super) const TITLES_CLOCK: u32 = 8;
/// We do, once all of a list is recorded.
pub(super) const MEASURED: u32 = 9;
/// What the title asked of its draws goes where it reads it.
pub(super) const ANSWERS: u32 = 10;
const OURS: [&str; 11] = [
    "",
    "the way back to the layouts between lists",
    "copies",
    "clears",
    "lists of our own",
    "structures for rays",
    "rows for the title's processor",
    "dots taken out of traced fog",
    "the title's own clock",
    "our measurement of the list",
    "answers to the title's queries",
];
/// So many lists the card stood in are told of, and so many programs of each, the last begun first.
const TOLD: usize = 6;
const NAMES: usize = 40;

/// Lists that no recorder has: what they are of. They have no programs of the game's, so their marks say when they begin and when they are done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Aside {
    /// What the window shows, with the menus over it.
    Window,
    /// Pictures between two of the game's.
    Generated,
    /// Textures of files, on a queue of their own.
    Textures,
    /// What the processor wrote for the card, where it cannot write there itself; on a queue of its own.
    Written,
}

impl Aside {
    const ALL: [Aside; 4] = [Aside::Window, Aside::Generated, Aside::Textures, Aside::Written];

    fn name(self) -> &'static str {
        match self {
            Aside::Window => "the window's picture",
            Aside::Generated => "generated pictures",
            Aside::Textures => "copies of textures",
            Aside::Written => "copies of what the processor wrote",
        }
    }
}

/// One of them: its place behind those of the recorders' lists, its number this time, and what it is of once a queue was given it.
struct Beside {
    place: usize,
    number: u32,
    given: Option<Aside>,
}

/// What a list has of this while it is recorded.
#[derive(Default)]
pub(crate) struct Stood {
    /// Where the card writes for it; 0: it has no marks.
    at: u64,
    number: u32,
    /// What it goes on with, in order (and [`WAITED`]).
    programs: Vec<u32>,
    /// The last of them is not noted yet: its barriers come first.
    waits: bool,
    /// So many were begun since the card was last told to say, or to wait until, all before is done.
    apart: u32,
    /// Its steps with structures for rays, where the card notes them.
    steps: Option<Steps>,
}

/// A list as it went to the card.
struct Sent {
    number: u32,
    queue: D3D12_COMMAND_LIST_TYPE,
    programs: Vec<u32>,
    steps: Vec<Step>,
}

/// A program that some list was set to.
struct Known {
    name: String,
    /// The number of the first list that was.
    first: u32,
}

struct Marks {
    words: *const AtomicU32,
    /// Where the card sees them.
    card: u64,
    _held: (ID3D12Heap, ID3D12Resource),
    /// The kinds of lists the device takes such writes in, a bit each.
    kinds: i32,
    /// By the lists' numbers.
    sent: Mutex<Vec<Option<Sent>>>,
    next: AtomicU32,
    /// Lists the driver takes no such writes in, or for which there was no place.
    unmarked: AtomicU32,
    /// Lists no recorder has, by the object; how many were given to a queue, by what they are of, and how many of those have no marks.
    aside: Mutex<HashMap<usize, Beside>>,
    given: [AtomicU32; 4],
    bare: [AtomicU32; 4],
}
// SAFETY: the words are atomics in memory that stays as long as the process; D3D12's objects are free-threaded.
unsafe impl Send for Marks {}
// SAFETY: as above.
unsafe impl Sync for Marks {}

static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Memory of this process's, all noughts, that the card can write into and that is still there when the device is not: where it is, and what holds it. (It is
/// never given back.)
pub(super) fn memory(device: &ID3D12Device, bytes: usize) -> windows::core::Result<(usize, ID3D12Heap, ID3D12Resource)> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        // (What such a heap asks of a buffer in it.)
        Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
        ..Default::default()
    };
    // SAFETY: fresh memory; a heap over all of it and a buffer from its beginning; out pointers of ours.
    unsafe {
        // (A heap takes whole pieces of 64 KiB.)
        let whole = bytes.next_multiple_of(1 << 16);
        let memory = VirtualAlloc(None, whole, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if memory.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        let heap: ID3D12Heap = device.cast::<ID3D12Device3>()?.OpenExistingHeapFromAddress(memory)?;
        super::ours::counted(super::ours::Kind::ReadBack, &heap, whole as u64);
        let mut buffer: Option<ID3D12Resource> = None;
        device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)?;
        let buffer = buffer.ok_or_else(windows::core::Error::empty)?;
        super::ours::lies(super::ours::Kind::ReadBack, &buffer, whole as u64);
        Ok((memory as usize, heap, buffer))
    }
}

/// The same where nobody waits for long: a thread that is at work gives it back in a moment, and one that stands keeps it.
pub(super) fn soon<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    for _ in 0..50 {
        match m.try_lock() {
            Ok(it) => return Some(it),
            Err(TryLockError::Poisoned(it)) => return Some(it.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    None
}

impl Marks {
    /// `list` begins, if the device takes marks in one of its kind and there is a place for it. (By the object: whoever has it keeps it for the next time.)
    fn aside_begins(&self, list: &ID3D12GraphicsCommandList7) {
        if !self.takes(list) {
            return;
        }
        // (The notes are let go before the driver is called: the report on a card that stands wants them.)
        let (place, number) = {
            let mut aside = held(&self.aside);
            let next = aside.len();
            let l = match aside.entry(list.as_raw() as usize) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) if next < ASIDE => e.insert(Beside { place: LISTS + next, number: 0, given: None }),
                Entry::Vacant(_) => return,
            };
            (l.number, l.given) = (self.next.fetch_add(1, Relaxed).wrapping_add(1).max(1), None);
            (l.place, l.number)
        };
        write(list, self.at(place, BEGUN), number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
    }

    /// Whether the device takes marks in lists of its kind. (Asked each time: at the address of one that is gone there may be one of another kind now.)
    fn takes(&self, list: &ID3D12GraphicsCommandList7) -> bool {
        // SAFETY: a plain question.
        let kind = unsafe { list.GetType() }.0;
        (0..31).contains(&kind) && self.kinds & (1 << kind) != 0
    }

    /// It is closed next: the last of it is written once all of it is done.
    fn aside_ends(&self, list: &ID3D12GraphicsCommandList7) {
        let l = held(&self.aside).get(&(list.as_raw() as usize)).map(|l| (l.place, l.number));
        if let Some((place, number)) = l.filter(|_| self.takes(list)) {
            write(list, self.at(place, ENDED), number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
        }
    }

    /// A queue is given it next.
    fn aside_given(&self, list: &ID3D12GraphicsCommandList7, of: Aside) {
        self.given[of as usize].fetch_add(1, Relaxed);
        match held(&self.aside).get_mut(&(list.as_raw() as usize)) {
            Some(l) if self.takes(list) => l.given = Some(of),
            _ => _ = self.bare[of as usize].fetch_add(1, Relaxed),
        }
    }

    /// How the card stood to those, by what they are of. (All that is not said to be begun or to wait is finished: a list is used again when it is.)
    /// And whether it is through with all of them, as far as is known.
    fn says_aside(&self, aside: &HashMap<usize, Beside>) -> (String, bool) {
        let (mut text, mut through) = (String::new(), true);
        for of in Aside::ALL {
            let [given, bare] = [&self.given, &self.bare].map(|n| n[of as usize].load(Relaxed));
            if given == 0 {
                continue;
            }
            let _ = write!(text, "{} {}: {given} given", if text.is_empty() { "; lists without programs of the game's:" } else { ";" }, of.name());
            let (mut begun, mut waits) = (0, 0);
            for l in aside.values().filter(|l| l.given == Some(of)) {
                match (self.word(l.place, BEGUN) == l.number, self.word(l.place, ENDED) == l.number) {
                    (_, true) => {}
                    (true, false) => begun += 1,
                    (false, false) => waits += 1,
                }
            }
            for (n, what) in [(begun, "BEGUN AND NOT FINISHED"), (waits, "not begun")] {
                if n != 0 {
                    let _ = write!(text, ", {n} {what}");
                }
            }
            through &= (bare, begun + waits) == (0, 0);
            text += match (bare, begun + waits) {
                (0, 0) => ", all finished",
                (0, _) => "",
                (n, _) if n == given && aside.len() < ASIDE => ", the driver takes no marks in them",
                _ => ", some of them without marks",
            };
        }
        (text, through)
    }

    /// Where the card writes the number `which` of the list at `place`.
    fn at(&self, place: usize, which: usize) -> u64 {
        self.card + ((WORDS * place + which) * size_of::<u32>()) as u64
    }

    fn new(device: &ID3D12Device) -> windows::core::Result<Marks> {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
        // SAFETY: an out pointer of ours.
        unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS3, (&raw mut options).cast(), size_of_val(&options) as u32)? };
        let (words, heap, buffer) = memory(device, (LISTS + ASIDE) * WORDS * size_of::<u32>())?;
        Ok(Marks {
            words: words as *const AtomicU32,
            // SAFETY: a plain question.
            card: unsafe { buffer.GetGPUVirtualAddress() },
            _held: (heap, buffer),
            kinds: options.WriteBufferImmediateSupportFlags.0,
            sent: Mutex::default(),
            next: AtomicU32::new(0),
            unmarked: AtomicU32::new(0),
            aside: Mutex::default(),
            given: Default::default(),
            bare: Default::default(),
        })
    }

    fn word(&self, list: usize, which: usize) -> u32 {
        // SAFETY: inside the memory: `list` is below `LISTS` wherever it comes from, or the place of one aside.
        unsafe { &*self.words.add(WORDS * list + which) }.load(Relaxed)
    }

    fn begins(&self, open: &mut Open) {
        open.stood.at = 0;
        open.stood.programs.clear();
        open.stood.waits = false;
        open.stood.apart = 0;
        open.stood.steps = None;
        // SAFETY: a plain question.
        let kind = unsafe { open.list.GetType() }.0;
        if open.number >= LISTS || !(0..31).contains(&kind) || self.kinds & (1 << kind) == 0 {
            return;
        }
        // (0 is what a word holds before the card ever wrote it.)
        let number = self.next.fetch_add(1, Relaxed).wrapping_add(1).max(1);
        let at = self.card + (WORDS * open.number * size_of::<u32>()) as u64;
        (open.stood.at, open.stood.number) = (at, number);
        // Both once what is before them in the queue has begun: no program of this time yet, then the list.
        writes(open, PROGRAM, 0, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
        writes(open, DONE, 0, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
        if steps::noted() {
            writes(open, STEP, 0, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
            open.stood.steps = Some(Steps::default());
        }
        writes(open, BEGUN, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
    }

    fn sent(&self, open: &mut Open) {
        if open.stood.at == 0 {
            self.unmarked.fetch_add(1, Relaxed);
            return;
        }
        // SAFETY: a plain question.
        let queue = unsafe { open.list.GetType() };
        let mut sent = held(&self.sent);
        if sent.len() <= open.number {
            sent.resize_with(open.number + 1, || None);
        }
        // (The one it had goes back: a list of thousands of draws need not find room each time.)
        let programs = std::mem::take(&mut open.stood.programs);
        let steps = open.stood.steps.take().map(|s| s.all).unwrap_or_default();
        let before = sent[open.number].replace(Sent { number: open.stood.number, queue, programs, steps });
        open.stood.programs = before.map(|s| s.programs).unwrap_or_default();
    }

    /// How the card stood to all of them, for the report on a lost one and on a game that stands still: a thread that stands may have a lock of ours in its hands.
    fn told(&self) -> String {
        let (aside, through) = match soon(&self.aside) {
            Some(aside) => self.says_aside(&aside),
            None => ("; of the lists without programs of the game's nothing is said: another thread has our notes of them".into(), false),
        };
        match (soon(&self.sent), soon(&KNOWN)) {
            (Some(sent), Some(known)) => self.says(&sent, &known, through) + &aside,
            _ => "; in which of its lists the card stands is not said: another thread has our notes of them".to_owned() + &aside,
        }
    }

    /// See [`begun`].
    fn begun(&self) -> Option<usize> {
        let (sent, aside) = (soon(&self.sent)?, soon(&self.aside)?);
        let any = self.unmarked.load(Relaxed) == 0 && sent.iter().any(Option::is_some);
        let is_begun = |place, number| self.word(place, BEGUN) == number && self.word(place, ENDED) != number;
        let ours = aside.values().filter(|l| l.given.is_some() && is_begun(l.place, l.number)).count();
        any.then(|| ours + sent.iter().enumerate().filter(|(i, s)| s.as_ref().is_some_and(|s| is_begun(*i, s.number))).count())
    }

    /// Every program at which the card may have been in the lists it had begun and not finished, once each, in the order the list came to it: how often it did, and whether no
    /// list before had it. Not those before the last wait, for they are done. (A line for each list: the launcher takes the middle out of one with more than 24,000 letters.)
    ///
    /// The report itself names the last [`NAMES`] pieces of work alone. A list of the world's things has more than three hundred that wait for nothing, and any of them can be the
    /// one: one report does not tell which. What two or three have in common narrows it down.
    fn which(&self) -> Vec<String> {
        let (Some(sent), Some(known)) = (soon(&self.sent), soon(&KNOWN)) else {
            return vec!["which lists these are and at which programs the card may be is not said: another thread has our notes of them".into()];
        };
        let mut lists: Vec<(usize, &Sent)> = sent.iter().enumerate().filter_map(|(i, s)| Some((i, s.as_ref()?))).collect();
        lists.retain(|(i, s)| self.word(*i, BEGUN) == s.number && self.word(*i, ENDED) != s.number);
        lists.sort_by_key(|(_, s)| s.number);
        let mut told: Vec<String> = lists.iter().take(TOLD).map(|(i, s)| each_once(s, self.word(*i, PROGRAM), self.word(*i, DONE), &known)).collect();
        if lists.len() > TOLD {
            told.push(format!("and {} lists more", lists.len() - TOLD));
        }
        told
    }

    fn says(&self, sent: &[Option<Sent>], known: &[Known], through: bool) -> String {
        if sent.iter().all(Option::is_none) {
            return NO_MARKS.into();
        }
        let name = |n: u32| match n {
            0 => "none of its programs".to_owned(),
            n if n < FIRST => OURS.get(n as usize).map_or_else(|| format!("work of kind {n}"), |&n| n.to_owned()),
            n => known.get((n - FIRST) as usize).map_or_else(|| format!("program {n}"), |k| k.name.clone()),
        };
        let mut stood = Vec::new();
        let (mut done, mut waits) = (0, Vec::new());
        for (i, s) in sent.iter().enumerate().filter_map(|(i, s)| Some((i, s.as_ref()?))) {
            match (self.word(i, BEGUN) == s.number, self.word(i, ENDED) == s.number) {
                (_, true) => done += 1,
                (true, false) => stood.push((s, self.word(i, PROGRAM), self.word(i, DONE), self.word(i, STEP))),
                (false, false) => waits.push(s),
            }
        }
        let not_begun = waits.len();
        stood.sort_by_key(|(s, ..)| s.number);
        waits.sort_by_key(|s| s.number);
        let mut text = format!("; of the lists it had, the card had finished {done}, begun and not finished {}, and not begun {not_begun}", stood.len());
        let unmarked = self.unmarked.load(Relaxed);
        if stood.is_empty() && not_begun == 0 {
            text += if unmarked == 0 && through { ": it was not at our work" } else { ": it was at none of them" };
        } else if stood.is_empty() {
            // (A list is noted as it is closed. Who gives it to a queue comes later.)
            text += ": it is in none of them. Those not begun may wait behind something, or no queue was given them yet; or the card is at work of another kind, \
                     told of behind this, or at some that has no marks at all";
        }
        if unmarked != 0 {
            let _ = write!(text, "; lists without marks: {unmarked}, where the card stands to them is not known");
        }
        if stood.len() > 1 {
            text += "; in the order they were recorded";
        }
        for (s, begun, done, step) in stood.iter().take(TOLD) {
            let (last, far) = came(&s.programs, *begun, *done, name);
            let queue = if s.queue == D3D12_COMMAND_LIST_TYPE_COMPUTE { "compute" } else { "graphics" };
            let _ = write!(text, "; list {} ({queue} queue) BEGUN AND NOT FINISHED, the last it went on with: {last}", s.number);
            let is_new = |n: u32| n >= FIRST && known.get((n - FIRST) as usize).is_some_and(|k| k.first == s.number);
            let mut new: Vec<u32> = s.programs.iter().map(|n| n & NUMBER).filter(|&n| is_new(n)).collect();
            new.sort_unstable();
            new.dedup();
            if !new.is_empty() {
                let _ = write!(text, "; IN USE FOR THE FIRST TIME in it: {}", new.iter().map(|&n| name(n)).collect::<Vec<_>>().join(", "));
            }
            let _ = write!(text, "; {far}{}", steps::told(&s.steps, *step));
        }
        text + &not_yet(&waits, known, name)
    }
}

/// So many programs of a list are named at the most by [`each_once`]: some sixty letters each.
const EACH: usize = 300;

/// Of the pieces a list had begun, how many are done for sure: all before the last one that [`WAITED`], and all the card noted as `done`. And of those behind them so many of which
/// one at least is not done: a later piece was begun, and the note in front of it has not come.
fn done_and_not(begun: &[u32], done: u32) -> (usize, Option<usize>) {
    let done = begun.iter().rposition(|n| n & WAITED != 0).unwrap_or(0).max((done as usize).min(begun.len()));
    let next = begun.iter().skip(done + 1).position(|n| n & NOTED != 0);
    (done, next.map(|n| n + 1))
}

/// See [`Marks::which`]. The card had begun so many pieces of the list's work (`begun`), and noted so many as done.
fn each_once(s: &Sent, begun: u32, done: u32, known: &[Known]) -> String {
    let queue = if s.queue == D3D12_COMMAND_LIST_TYPE_COMPUTE { "compute" } else { "graphics" };
    let list = format!("list {} ({queue} queue)", s.number);
    let begun = &s.programs[..(begun as usize).min(s.programs.len())];
    let Some(last) = begun.len().checked_sub(1) else { return format!("{list}, at none of its programs yet") };
    let (done, not) = done_and_not(begun, done);
    if done > last {
        return format!("{list}, at none of its programs: all {done} pieces of work that were begun are done");
    }
    let name = |n: u32| match n.checked_sub(FIRST) {
        None => OURS.get(n as usize).map_or_else(|| format!("work of kind {n}"), |&n| n.to_owned()),
        Some(n) => known.get(n as usize).map_or_else(|| format!("program {n}"), |k| k.name.clone()),
    };
    // (By name: the same programs with another state are another pipeline, and have a number of their own.)
    let each_of = |some: &[u32]| {
        let mut each: Vec<(String, u32)> = Vec::new();
        for name in some.iter().map(|n| name(n & NUMBER)) {
            match each.iter_mut().find(|(of, _)| *of == name) {
                Some((_, times)) => *times += 1,
                None => each.push((name, 1)),
            }
        }
        each
    };
    let told = |(name, times): &(String, u32)| {
        // (The first of that name is the first that any list went on with.)
        let new = known.iter().find(|k| k.name == *name).is_some_and(|k| k.first == s.number);
        format!("{name}{}{}", if *times == 1 { String::new() } else { format!(" x{times}") }, if new { " NEW" } else { "" })
    };
    let names = |each: &[(String, u32)]| {
        let more = each.len().saturating_sub(EACH);
        each.iter().take(EACH).map(told).collect::<Vec<_>>().join(", ") + &if more == 0 { String::new() } else { format!(" and {more} more") }
    };
    const HOW: &str = "each kind once, in the order the list came to it (x: so often; NEW: no list before had it)";
    if let Some(not) = not {
        let (these, others) = (each_of(&begun[done..done + not]), each_of(&begun[done + not..]));
        return format!(
            "{list}, {done} pieces of work done; ONE AT LEAST OF THE NEXT {not} IS NOT, or a copy of ours between them; {HOW}: {}; begun behind those, and done or not: {} pieces of {} \
             kinds: {}",
            names(&these),
            last + 1 - done - not,
            others.len(),
            names(&others)
        );
    }
    let each = each_of(&begun[done..]);
    format!("{list}, at one of {} pieces of work of {} kinds, or at a wait or a copy of ours between them; {HOW}: {}", last + 1 - done, each.len(), names(&each))
}

/// So many programs of lists that were not begun are named at the most.
const NOT_YET: usize = 40;

/// Of the lists that were not begun, `waits`, in the order they were recorded: what is in the first, and which programs no list before had. A driver may have to do with
/// a program as a list with it is given to a queue for the first time.
fn not_yet(waits: &[&Sent], known: &[Known], name: impl Fn(u32) -> String) -> String {
    let Some(first) = waits.first() else { return String::new() };
    let some = |all: Vec<String>| {
        let more = all.len().saturating_sub(NOT_YET);
        all.into_iter().take(NOT_YET).collect::<Vec<_>>().join(", ") + &if more == 0 { String::new() } else { format!(" and {more} more") }
    };
    let mut its: Vec<u32> = Vec::new();
    for n in first.programs.iter().map(|n| n & NUMBER) {
        if !its.contains(&n) {
            its.push(n);
        }
    }
    let queue = if first.queue == D3D12_COMMAND_LIST_TYPE_COMPUTE { "compute" } else { "graphics" };
    let mut text = format!("; the first list not begun, by the order they were recorded, is {} ({queue} queue), with: {}", first.number, some(its.into_iter().map(&name).collect()));
    let is_new = |n: u32, list: u32| n >= FIRST && known.get((n - FIRST) as usize).is_some_and(|k| k.first == list);
    let mut new: Vec<(u32, u32)> = waits.iter().flat_map(|s| s.programs.iter().map(|n| (s.number, n & NUMBER))).filter(|&(list, n)| is_new(n, list)).collect();
    new.sort_unstable();
    new.dedup();
    let _ = write!(text, "; in lists not begun and in none recorded before: {} programs", new.len());
    if !new.is_empty() {
        let _ = write!(text, ": {}", some(new.into_iter().map(|(list, n)| format!("{} (list {list})", name(n))).collect()));
    }
    text
}

fn writes(open: &Open, which: usize, number: u32, mode: D3D12_WRITEBUFFERIMMEDIATE_MODE) {
    write(&open.list, open.stood.at + (which * size_of::<u32>()) as u64, number, mode);
}

fn write(list: &ID3D12GraphicsCommandList7, at: u64, number: u32, mode: D3D12_WRITEBUFFERIMMEDIATE_MODE) {
    let write = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at, Value: number };
    // SAFETY: a list that is open, recorded by this thread; four bytes of the marks' buffer.
    unsafe { list.WriteBufferImmediate(1, &write, Some(&mode)) }
}

/// Whether lists are marked. (Of the tests, which have more than one device in a process and lists that are not Direct3D's, only in who says so.)
fn on() -> bool {
    #[cfg(test)]
    return tests::MARKED.get();
    #[cfg(not(test))]
    {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_CARD_MARKS").map_or(true, |v| v.trim() != "0"))
    }
}

static MARKS: OnceLock<Option<Marks>> = OnceLock::new();

/// `open` begins, and nothing is recorded into it yet.
pub(super) fn begins(open: &mut Open) {
    if on() && let Some(marks) = marks_of(&open.list) {
        marks.begins(open);
    }
}

/// The marks, made for the device of the first list that asks.
fn marks_of(list: &ID3D12GraphicsCommandList7) -> Option<&'static Marks> {
    let marks = MARKS.get_or_init(|| {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain question.
        let made = unsafe { list.GetDevice(&mut device) }.and_then(|()| Marks::new(device.as_ref().ok_or_else(windows::core::Error::empty)?));
        match &made {
            Ok(_) => {
                let steps = match (super::card::intel().is_some(), steps::noted()) {
                    (true, true) => ", and at which step of its work on structures for rays (LEONIDA_NATIVE_CARD_STEPS)",
                    (true, false) => ", but NOT at which step of its work on structures for rays: LEONIDA_NATIVE_CARD_STEPS=0",
                    _ => "",
                };
                tracing::info!("PC renderer: the card notes in which of our lists and at which program it is, for the report should it be lost (LEONIDA_NATIVE_CARD_MARKS){steps}");
            }
            Err(e) => tracing::warn!(error = %e, "PC renderer: no memory for the card to note in which of our lists it is"),
        }
        made.ok()
    });
    marks.as_ref()
}

/// `open` goes on with the program of this number ([`number`]), or with work of ours of a kind below [`FIRST`]. The card notes it at [`is_next`].
#[inline]
pub(super) fn goes_on(open: &mut Open, number: u32) {
    if open.stood.at != 0 && open.stood.programs.last().map(|n| n & NUMBER) != Some(number) {
        // (One whose barriers nobody has put into the list is noted late, not never.)
        was_begun(open);
        open.stood.programs.push(number);
        open.stood.waits = true;
    }
}

/// Which piece of a list's work the card went on with last, and how far it had come with all of them: of `programs` so many were `begun`, and so many noted as `done`, by what it
/// wrote ([`done_and_not`]).
fn came(programs: &[u32], begun: u32, done: u32, name: impl Fn(u32) -> String) -> (String, String) {
    let name = |n: u32| name(n & NUMBER);
    let begun = &programs[..(begun as usize).min(programs.len())];
    let last = name(begun.last().copied().unwrap_or(0));
    let mut text = format!("{} of its {} pieces of work begun", begun.len(), programs.len());
    // (Whether it stopped at a piece or at the end of the list.)
    if begun.len() < programs.len() {
        let _ = write!(text, " (the last of the {} is {})", programs.len(), name(programs[programs.len() - 1]));
    }
    let (done, not) = done_and_not(begun, done);
    if done != 0 && done == begun.len() {
        text += ", all of them done: it was at a wait or a copy of ours behind them";
    } else if let Some(not) = not {
        // (Those come first by themselves: of the many begun behind them nobody knows.)
        let names: Vec<String> = begun[done..done + not].iter().take(NAMES).map(|&n| name(n)).collect();
        let _ = write!(
            text,
            ", {done} of them done: ONE AT LEAST OF THE NEXT {not} IS NOT, or a copy of ours between them: {}; {} more were begun behind those, and may be done or not",
            names.join(", "),
            begun.len() - done - not
        );
    } else if let Some(before) = begun.len().checked_sub(1) {
        let or = match before - done {
            0 => String::new(),
            1 => " or at the one before it".to_owned(),
            n => format!(" or at one of the {n} before it"),
        };
        // (What stands between two pieces has no name: waits, what they copy for textures, and some copies of ours.)
        let behind = match programs.get(begun.len()) {
            Some(&next) => format!("in front of the next ({})", name(next)),
            None => "at the end of the list".to_owned(),
        };
        let names: Vec<String> = begun.iter().rev().take(NAMES).map(|&n| name(n)).collect();
        let _ = write!(
            text,
            ", {done} of them done{}: it was most likely at the last one{or}, else at a wait or a copy of ours {behind}; the last first: {}",
            if begun.get(done).is_some_and(|n| n & NOTED != 0) { "" } else { " before the last wait" },
            names.join(", ")
        );
    }
    (last, text)
}

/// The barriers in front of what `open` goes on with are in the list: the card notes it from here on. `waited`: one of them is for everything before it.
#[inline]
pub(super) fn is_next(open: &mut Open, waited: bool) {
    if std::mem::take(&mut open.stood.waits) {
        let of = &mut open.stood;
        let noted = !waited && is_noted(of.apart, every());
        if let Some(last) = of.programs.last_mut().filter(|_| waited || noted) {
            *last |= if waited { WAITED } else { NOTED };
            of.apart = 0;
        }
        of.apart += 1;
        let number = of.programs.len() as u32;
        if noted {
            // Once all before it is done. It waits for nothing itself.
            writes(open, DONE, number - 1, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
        }
        writes(open, PROGRAM, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
    }
}

/// The same for one whose barriers nobody has put into the list, and whose own work may be in it by now: it is noted late. Nothing is said of what is done, for that would
/// be written once this piece is done as well, and be missing if it is this one that stands. The next one says it.
fn was_begun(open: &mut Open) {
    if std::mem::take(&mut open.stood.waits) {
        open.stood.apart += 1;
        writes(open, PROGRAM, open.stood.programs.len() as u32, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
    }
}

/// Whether the card is to write, in front of a piece that waits for nothing, when all before it is done: so many were begun since it was last known.
fn is_noted(apart: u32, every: u32) -> bool {
    every != 0 && apart >= every
}

/// In front of how many such pieces it writes once ([`EVERY`]; 0: never).
fn every() -> u32 {
    #[cfg(test)]
    return tests::NOTES.get();
    #[cfg(not(test))]
    {
        static N: OnceLock<u32> = OnceLock::new();
        *N.get_or_init(|| every_of(std::env::var("LEONIDA_NATIVE_CARD_MARKS_DONE").ok().as_deref(), super::crash::on()))
    }
}

/// `said`: by the variable. `slowly`: this start is for finding out where a card is lost, whatever that costs ([`super::crash::on`]).
fn every_of(said: Option<&str>, slowly: bool) -> u32 {
    said.and_then(|said| said.trim().parse().ok()).unwrap_or(if slowly { 1 } else { EVERY })
}

/// What `open` went on with last, for the list that goes on with the same.
pub(super) fn last(open: &Open) -> Option<u32> {
    open.stood.programs.last().map(|n| n & NUMBER)
}

/// The next command of `open` is of work on structures for rays: this, with so much in it.
pub(super) fn step(open: &mut Open, does: Does, of: [u64; 2]) {
    if let Some(steps) = &mut open.stood.steps
        && steps.takes(does, of)
    {
        let number = steps.all.len() as u32;
        writes(open, STEP, number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN);
    }
}

/// What comes next of that work waits until all before it is done.
pub(super) fn step_waits(open: &mut Open) {
    if let Some(steps) = &mut open.stood.steps {
        steps.waits = true;
    }
}

/// Whether the card is to note something in front of what is recorded next.
#[inline]
pub(super) fn is_due(open: &Open) -> bool {
    open.stood.waits
}

/// What was to come next does not come.
#[inline]
pub(super) fn takes_back(open: &mut Open) {
    if std::mem::take(&mut open.stood.waits) {
        open.stood.programs.pop();
    }
}

/// `open`, a list of our own, goes on with this part of it ([`super::clock::part`]).
pub(super) fn part(open: &mut Open, name: &'static str) {
    static PARTS: Mutex<Vec<(&'static str, u32)>> = Mutex::new(Vec::new());
    if open.stood.at == 0 {
        return;
    }
    let mut parts = held(&PARTS);
    let known = parts.iter().find(|p| p.0 == name).map(|p| p.1);
    let which = known.unwrap_or_else(|| {
        let new = number(open, || format!("our own: {name}"));
        parts.push((name, new));
        new
    });
    drop(parts);
    goes_on(open, which);
    is_next(open, false);
}

/// The same for a kind of our own work, if it is one.
#[inline]
pub(super) fn goes_on_with_ours(open: &mut Open, kind: u64) {
    if kind != 0 && kind < u64::from(FIRST) {
        goes_on(open, kind as u32);
    }
}

/// The number of a program that `open` is the first list to be set to.
pub(super) fn number(open: &Open, name: impl FnOnce() -> String) -> u32 {
    let mut known = held(&KNOWN);
    known.push(Known { name: name(), first: open.stood.number });
    FIRST + known.len() as u32 - 1
}

/// `open` is closed next.
#[inline]
pub(super) fn ends(open: &mut Open) {
    was_begun(open);
    if open.stood.at != 0 {
        // Once all that is before it is done.
        writes(open, ENDED, open.stood.number, D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT);
    }
}

/// `open` is about to run. (Not once the device is gone: what was sent before stays as it was.)
#[inline]
pub(super) fn sent(open: &mut Open) {
    if let Some(Some(marks)) = MARKS.get()
        && !super::crash::gone()
    {
        marks.sent(open);
    }
}

/// `list`, which no recorder has, is open, and nothing is recorded into it yet.
pub(super) fn aside_begins(list: &ID3D12GraphicsCommandList7) {
    #[cfg(test)]
    tests::SAID.with_borrow_mut(|said| said.push("begins".into()));
    // (Not once the device is gone: what was given before stays as it was.)
    if on() && !super::crash::gone() && let Some(marks) = marks_of(list) {
        marks.aside_begins(list);
    }
}

/// It is closed next.
pub(super) fn aside_ends(list: &ID3D12GraphicsCommandList7) {
    #[cfg(test)]
    tests::SAID.with_borrow_mut(|said| said.push("ends".into()));
    if on() && let Some(marks) = marks_of(list) {
        marks.aside_ends(list);
    }
}

/// Its queue is given it next.
pub(super) fn aside_given(list: &ID3D12GraphicsCommandList7, of: Aside) {
    #[cfg(test)]
    tests::SAID.with_borrow_mut(|said| said.push(format!("given: {of:?}")));
    if on() && !super::crash::gone() && let Some(marks) = marks_of(list) {
        marks.aside_given(list, of);
    }
}

/// Said where the card noted nothing of our lists: they are off, or its driver takes none.
const NO_MARKS: &str = "; none of its lists has marks: where it stands is not known";

/// How many of our lists the card has begun and not finished, those without programs of the game's among them. `None`: that is not known, for lists have no marks, or
/// another thread has our notes of them. (Of those without programs of the game's, [`bare`] says how many have none.)
pub(super) fn begun() -> Option<usize> {
    MARKS.get()?.as_ref()?.begun()
}

/// How many lists without programs of the game's went to a queue without marks since the start.
pub(super) fn bare() -> u32 {
    MARKS.get().and_then(Option::as_ref).map_or(0, |marks| marks.bare.iter().map(|n| n.load(Relaxed)).sum())
}

/// Of each list the card had begun and not finished, a line for each: every program it may be at, once ([`Marks::which`]). None: it had begun none, or there are no marks.
pub(super) fn which() -> Vec<String> {
    MARKS.get().and_then(Option::as_ref).map_or_else(Vec::new, Marks::which)
}

/// For the report on a lost card, and on a game that stands still.
pub(super) fn told() -> String {
    told_of(MARKS.get().and_then(Option::as_ref))
}

fn told_of(marks: Option<&Marks>) -> String {
    marks.map_or_else(|| NO_MARKS.into(), Marks::told)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::render::queues::Queue;
    use crate::render::testgpu::Gpu;

    thread_local! {
        /// Whether the calling thread's lists are marked. One test alone may say so: all marks are of the first device that asks.
        pub(crate) static MARKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// The calling thread's lists get marks at this address each, though nobody has made any memory for them ([`as_if_marked`]).
        pub(crate) static AS_IF: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
        /// In front of how many pieces the calling thread's lists have a note of what is done.
        pub(crate) static NOTES: std::cell::Cell<u32> = const { std::cell::Cell::new(EVERY) };
    }

    /// For lists that all ran: what the card wrote last for each is what it went on with last. How many of them went on with anything.
    pub(crate) fn all_came_to_their_last_program() -> usize {
        let marks = MARKS.get().and_then(Option::as_ref).expect("marks");
        let sent = held(&marks.sent);
        let with_any = sent.iter().enumerate().filter_map(|(i, s)| Some((i, s.as_ref()?.programs.len() as u32))).filter(|&(_, all)| all != 0);
        with_any.inspect(|&(i, all)| assert_eq!(marks.word(i, PROGRAM), all, "list {i}")).count()
    }

    /// The steps `open` took with structures for rays, if the card notes them.
    pub(crate) fn steps_of(open: &Open) -> Option<Vec<Step>> {
        open.stood.steps.as_ref().map(|s| s.all.clone())
    }

    /// What `open` went on with, where all of it is ours.
    pub(crate) fn pieces(open: &Open) -> Vec<&'static str> {
        open.stood.programs.iter().map(|&kind| name_of_ours(kind & NUMBER)).collect()
    }
    /// Which of the pieces `open` went on with waited for all before them.
    pub(crate) fn waited(open: &Open) -> Vec<bool> {
        open.stood.programs.iter().map(|n| n & WAITED != 0).collect()
    }
    pub(crate) fn name_of_ours(kind: u32) -> &'static str {
        OURS[kind as usize]
    }

    /// The card's marks of `open` would go to the address `at`, though nobody has made any memory for them: for a list that only writes down what it is told.
    pub(crate) fn as_if_marked(open: &mut Open, at: u64) {
        open.stood = Stood { at, number: 7, steps: steps::noted().then(Steps::default), ..Stood::default() };
    }

    fn open(gpu: &Gpu, number: usize) -> (ID3D12CommandAllocator, Open) {
        // SAFETY: plain calls on a live device.
        unsafe {
            let memory: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList7 = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &memory, None).unwrap();
            (memory, Open { list, number, name: 0, marks: Vec::new(), crumbs: Vec::new(), stood: Stood::default() })
        }
    }

    /// A driver may take no marks in a kind of list, and they can be off: nothing is known then, and nothing else is said.
    #[test]
    fn without_marks_the_place_is_not_known() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks { kinds: 0, ..Marks::new(&gpu.device).expect("marks") };
        let (_memory, mut l) = open(&gpu, 0);
        marks.begins(&mut l);
        ends(&mut l);
        marks.sent(&mut l);
        assert_eq!(marks.told(), NO_MARKS);
        // It takes them in some kinds of lists alone: those it takes none in are counted.
        let marks = Marks { kinds: 1 << D3D12_COMMAND_LIST_TYPE_DIRECT.0, ..marks };
        let (_other, mut marked) = open(&gpu, 1);
        marks.begins(&mut marked);
        ends(&mut marked);
        marks.sent(&mut marked);
        // SAFETY: the lists are ours and complete.
        unsafe { l.list.Close().and_then(|()| marked.list.Close()) }.unwrap();
        gpu.execute(&marked.list);
        let one = "; of the lists it had, the card had finished 1, begun and not finished 0, and not begun 0: it was at none of them; lists without marks: 1, where the \
                   card stands to them is not known";
        assert_eq!(marks.told(), one);
        // (There may be no memory for marks, or they are off.)
        assert_eq!(told_of(None), NO_MARKS);
    }

    thread_local! {
        /// What the calling thread said of lists that no recorder has.
        pub(crate) static SAID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// A list of `kind`, open.
    fn list(gpu: &Gpu, kind: D3D12_COMMAND_LIST_TYPE) -> (ID3D12CommandAllocator, ID3D12GraphicsCommandList7) {
        // SAFETY: plain calls on a live device.
        unsafe {
            let memory: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(kind).unwrap();
            let list = gpu.device.CreateCommandList(0, kind, &memory, None).unwrap();
            (memory, list)
        }
    }

    /// The window's lists and those of the copies' queues are told of by name: how many were given to a queue, and whether the card is in one. (Reports of lost
    /// cards said "begun and not finished 0": it may have stood in one of these.)
    #[test]
    fn a_list_no_recorder_has_is_told_of_by_name() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks::new(&gpu.device).expect("marks");
        assert_eq!(marks.told(), NO_MARKS, "none was given");
        let (window, copies, waits, idle) = (
            list(&gpu, D3D12_COMMAND_LIST_TYPE_DIRECT),
            list(&gpu, D3D12_COMMAND_LIST_TYPE_DIRECT),
            list(&gpu, D3D12_COMMAND_LIST_TYPE_DIRECT),
            list(&gpu, D3D12_COMMAND_LIST_TYPE_DIRECT),
        );
        for (l, ends) in [(&window, true), (&copies, false), (&waits, true), (&idle, true)] {
            marks.aside_begins(&l.1);
            // (Left out of the second: a card cannot be made to stand in a list here.)
            if ends {
                marks.aside_ends(&l.1);
            }
            // SAFETY: the list is ours and complete.
            unsafe { l.1.Close() }.unwrap();
        }
        marks.aside_given(&window.1, Aside::Window);
        marks.aside_given(&copies.1, Aside::Textures);
        marks.aside_given(&waits.1, Aside::Textures);
        [&window, &copies].into_iter().for_each(|l| gpu.execute(&l.1));
        let told = "; lists without programs of the game's: the window's picture: 1 given, all finished; copies of textures: 2 given, 1 BEGUN AND NOT FINISHED, 1 not begun";
        assert_eq!(marks.told(), format!("{NO_MARKS}{told}"), "one that no queue was given is not in it");
        // Recorded again, what the card wrote for the time before counts no more, and what they are of may be something else.
        // SAFETY: the card is through with it.
        unsafe { window.0.Reset().and_then(|()| window.1.Reset(&window.0, None)) }.unwrap();
        marks.aside_begins(&window.1);
        marks.aside_ends(&window.1);
        // SAFETY: as above.
        unsafe { window.1.Close() }.unwrap();
        marks.aside_given(&window.1, Aside::Generated);
        assert!(marks.told().ends_with("the window's picture: 1 given, all finished; generated pictures: 1 given, 1 not begun; copies of textures: 2 given, 1 BEGUN AND NOT FINISHED, 1 not begun"), "{}", marks.told());
        [&window, &waits].into_iter().for_each(|l| gpu.execute(&l.1));
        assert!(marks.told().contains("generated pictures: 1 given, all finished; copies of textures: 2 given, 1 BEGUN AND NOT FINISHED"), "{}", marks.told());
        let books = held(&marks.aside);
        let said = std::thread::scope(|s| s.spawn(|| marks.told()).join().unwrap());
        drop(books);
        assert!(said.ends_with("; of the lists without programs of the game's nothing is said: another thread has our notes of them"), "{said}");
        // Where the driver takes no such writes it says that, and how many there were.
        let bare = Marks { kinds: 0, ..Marks::new(&gpu.device).expect("marks") };
        bare.aside_begins(&idle.1);
        bare.aside_ends(&idle.1);
        bare.aside_given(&idle.1, Aside::Written);
        assert!(bare.told().ends_with("; lists without programs of the game's: copies of what the processor wrote: 1 given, the driver takes no marks in them"), "{}", bare.told());
        assert!(gpu.complaints().is_empty());
    }

    /// A list's address may be another's later, of another kind: a window's list goes, and one for copies is made there. Where the driver takes no marks in those it
    /// gets none at its end either: it would not close, and what it copies would be lost.
    #[test]
    fn a_list_at_an_old_address_is_asked_for_its_kind() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks { kinds: 1 << D3D12_COMMAND_LIST_TYPE_DIRECT.0, ..Marks::new(&gpu.device).expect("marks") };
        let (window, copies) = (list(&gpu, D3D12_COMMAND_LIST_TYPE_DIRECT), list(&gpu, D3D12_COMMAND_LIST_TYPE_COMPUTE));
        marks.aside_begins(&window.1);
        let place = {
            let mut aside = held(&marks.aside);
            let old = aside.remove(&(window.1.as_raw() as usize)).expect("its place");
            let place = old.place;
            aside.insert(copies.1.as_raw() as usize, old);
            place
        };
        marks.aside_begins(&copies.1);
        marks.aside_ends(&copies.1);
        marks.aside_given(&copies.1, Aside::Textures);
        // SAFETY: lists of ours, complete; a queue of its kind, waited for.
        unsafe {
            window.1.Close().and_then(|()| copies.1.Close()).unwrap();
            let queue = Queue::of_kind(&gpu.device, D3D12_COMMAND_LIST_TYPE_COMPUTE).unwrap();
            queue.ExecuteCommandLists(&[Some(copies.1.cast().unwrap())]);
            let fence: ID3D12Fence = gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, Default::default()).unwrap();
        }
        assert_eq!(marks.word(place, ENDED), 0, "a mark in a list of a kind that takes none");
        assert!(marks.told().ends_with("; copies of textures: 1 given, the driver takes no marks in them") || marks.told().ends_with(": copies of textures: 1 given, the driver takes no marks in them"), "{}", marks.told());
    }

    /// The card is through with the game's lists and stands in one of ours: it is not said that it was not at our work.
    #[test]
    fn a_card_in_a_list_of_ours_was_at_our_work() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks::new(&gpu.device).expect("marks");
        let (_memory, mut l) = open(&gpu, 0);
        marks.begins(&mut l);
        ends(&mut l);
        marks.sent(&mut l);
        let copies = list(&gpu, D3D12_COMMAND_LIST_TYPE_DIRECT);
        marks.aside_begins(&copies.1);
        marks.aside_given(&copies.1, Aside::Textures);
        // SAFETY: lists of ours, complete.
        unsafe { l.list.Close().and_then(|()| copies.1.Close()) }.unwrap();
        gpu.execute(&l.list);
        assert_eq!(marks.begun(), Some(0), "one of ours waits, and is not begun");
        gpu.execute(&copies.1);
        // For whoever asks whether waiting may help it is begun as any other. One without marks among the game's lists, or our notes in another's hands: not known.
        assert_eq!(marks.begun(), Some(1));
        let books = held(&marks.aside);
        assert_eq!(std::thread::scope(|s| s.spawn(|| marks.begun()).join().unwrap()), None);
        drop(books);
        marks.unmarked.store(1, Relaxed);
        assert_eq!(marks.begun(), None);
        marks.unmarked.store(0, Relaxed);
        let told = "; of the lists it had, the card had finished 1, begun and not finished 0, and not begun 0: it was at none of them; lists without programs of the \
                    game's: copies of textures: 1 given, 1 BEGUN AND NOT FINISHED";
        assert_eq!(marks.told(), told);
    }

    /// The same on a queue for copies, whose lists a device takes such writes in or not.
    #[test]
    fn a_copy_queues_lists_have_marks_where_the_device_takes_them() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks::new(&gpu.device).expect("marks");
        let (_memory, l) = list(&gpu, D3D12_COMMAND_LIST_TYPE_COPY);
        marks.aside_begins(&l);
        marks.aside_ends(&l);
        // SAFETY: a list of ours, complete; a queue of its kind, waited for.
        unsafe {
            l.Close().unwrap();
            marks.aside_given(&l, Aside::Textures);
            let queue = Queue::of_kind(&gpu.device, D3D12_COMMAND_LIST_TYPE_COPY).unwrap();
            queue.ExecuteCommandLists(&[Some(l.cast().unwrap())]);
            let fence: ID3D12Fence = gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            fence.SetEventOnCompletion(1, Default::default()).unwrap();
        }
        let takes = marks.kinds & 1 << D3D12_COMMAND_LIST_TYPE_COPY.0 != 0;
        println!("the device takes marks in lists for copies: {takes}");
        let said = if takes { "1 given, all finished" } else { "1 given, the driver takes no marks in them" };
        assert!(marks.told().ends_with(&format!("copies of textures: {said}")), "{}", marks.told());
        assert!(gpu.complaints().is_empty());
    }

    /// One list the card ran whole, one it began and never ended (its last mark left out: a card cannot be made to stand in one here), and one that waits.
    #[test]
    fn a_lost_cards_report_names_the_list_the_program_and_what_was_new() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks::new(&gpu.device).expect("marks");
        let mut all: Vec<_> = (0..3).map(|n| open(&gpu, n)).collect();
        let mut old = 0;
        for (i, (_, l)) in all.iter_mut().enumerate() {
            marks.begins(l);
            assert!(l.stood.at != 0, "a direct list has marks");
            if i == 0 {
                old = number(l, || "cs 1111111122222222".into());
            }
            for n in [old, old, super::super::clock::COPIES as u32] {
                goes_on(l, n);
                is_next(l, true);
            }
            goes_on_with_ours(l, 0x7ff0_1234_5678);
            if i == 1 {
                let new = number(l, || "ms 3333333344444444 with ps 5555555566666666".into());
                goes_on(l, new);
                is_next(l, true);
                assert_eq!(l.stood.programs, [old, 2, new].map(|n| n | WAITED));
            } else {
                if i == 2 {
                    let new = number(l, || "cs 7777777788888888".into());
                    goes_on(l, new);
                    is_next(l, true);
                }
                ends(l);
            }
            marks.sent(l);
            // SAFETY: the list is ours and complete.
            unsafe { l.list.Close() }.unwrap();
        }
        // (What waits is told of last: the third list, all that is in it, and what no list before it had.)
        let third = all[2].1.stood.number;
        let waits = format!(
            "; the first list not begun, by the order they were recorded, is {third} (graphics queue), with: cs 1111111122222222, copies, cs 7777777788888888; in lists not begun and in none recorded before: 1 programs: \
             cs 7777777788888888 (list {third})"
        );
        all[..2].iter().for_each(|(_, l)| gpu.execute(&l.list));
        let told = marks.told();
        assert!(told.starts_with("; of the lists it had, the card had finished 1, begun and not finished 1, and not begun 1; list "), "{told}");
        assert_eq!(marks.begun(), Some(1));
        // The same of a card that is still there, in a game that stands still. A thread that stands with our notes in its hands keeps them: the report says
        // so, and does not stand there too.
        assert_eq!(marks.told(), told);
        let elsewhere = || std::thread::scope(|s| s.spawn(|| marks.told()).join().unwrap());
        let not_said = "; in which of its lists the card stands is not said: another thread has our notes of them";
        let lists = held(&marks.sent);
        assert_eq!(elsewhere(), not_said);
        assert_eq!(std::thread::scope(|s| s.spawn(|| marks.begun()).join().unwrap()), None, "it is not known then");
        drop(lists);
        let programs = held(&KNOWN);
        assert_eq!(elsewhere(), not_said);
        drop(programs);
        assert_eq!(elsewhere(), told);
        let at = "BEGUN AND NOT FINISHED, the last it went on with: ms 3333333344444444 with ps 5555555566666666; \
                  IN USE FOR THE FIRST TIME in it: ms 3333333344444444 with ps 5555555566666666; \
                  3 of its 3 pieces of work begun, 2 of them done before the last wait: it was most likely at the last one, else at a wait or a copy of ours at the end \
                  of the list; \
                  the last first: ms 3333333344444444 with ps 5555555566666666, copies, cs 1111111122222222";
        assert!(told.ends_with(&format!("{at}{waits}")), "{told}");
        // Recorded again, what the card wrote for the time before counts no more.
        let (memory, l) = &mut all[1];
        // SAFETY: the card is through with both.
        unsafe { memory.Reset().and_then(|()| l.list.Reset(&*memory, None)) }.unwrap();
        marks.begins(l);
        ends(l);
        marks.sent(l);
        // SAFETY: as above.
        unsafe { l.list.Close() }.unwrap();
        assert_eq!(marks.begun(), Some(0), "one is finished, two were not begun");
        // In none of them: that alone does not say that it waits in front of one.
        let in_none = "; of the lists it had, the card had finished 1, begun and not finished 0, and not begun 2: it is in none of them. Those not begun may \
                       wait behind something, or no queue was given them yet; or the card is at work of another kind, told of behind this, or at some that has no marks at all";
        assert_eq!(marks.told(), format!("{in_none}{waits}"));
        all[1..].iter().for_each(|(_, l)| gpu.execute(&l.list));
        assert_eq!(marks.told(), "; of the lists it had, the card had finished 3, begun and not finished 0, and not begun 0: it was not at our work");
        assert!(gpu.complaints().is_empty());
    }

    /// A long list with one wait in it: what is before that is done and not named, all behind it is, once each. One the card has not come to is not named either.
    #[test]
    fn each_program_the_card_may_be_at_is_named_once() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks::new(&gpu.device).expect("marks");
        let mut all: Vec<_> = (0..2).map(|n| open(&gpu, n)).collect();
        assert_eq!(marks.which(), [""; 0]);
        let mut old = Vec::new();
        for (i, (_, l)) in all.iter_mut().enumerate() {
            marks.begins(l);
            if i == 0 {
                old = ["ms 1111111111111111 with ps 2222222222222222", "ms 3333333333333333", "cs 4444444444444444"].map(|name| number(l, || name.into())).to_vec();
                goes_on(l, old[0]);
                is_next(l, false);
                ends(l);
            } else {
                let new = number(l, || "ms 5555555555555555 with ps 6666666666666666".into());
                // (The first pair once more, with another state: a pipeline of its own, which no list had, and no new program.)
                let again = number(l, || "ms 1111111111111111 with ps 2222222222222222".into());
                // (The third waits for all before it.)
                for (n, waited) in [(old[2], false), (old[1], false), (old[0], true), (new, false), (old[0], false), (super::super::clock::COPIES as u32, false), (again, false), (old[1], false)] {
                    goes_on(l, n);
                    is_next(l, waited);
                }
            }
            marks.sent(l);
            // SAFETY: the list is ours and complete.
            unsafe { l.list.Close() }.unwrap();
        }
        gpu.execute(&all[0].1.list);
        assert_eq!(marks.which(), [""; 0], "one is finished, the other not begun");
        gpu.execute(&all[1].1.list);
        let second = all[1].1.stood.number;
        let told = format!(
            "list {second} (graphics queue), at one of 6 pieces of work of 4 kinds, or at a wait or a copy of ours between them; each kind once, in the order the list came to it (x: so \
             often; NEW: no list before had it): \
             ms 1111111111111111 with ps 2222222222222222 x3, ms 5555555555555555 with ps 6666666666666666 NEW, copies, ms 3333333333333333"
        );
        assert_eq!(marks.which(), [&*told]);
        let books = held(&marks.sent);
        let said = std::thread::scope(|s| s.spawn(|| marks.which()).join().unwrap());
        drop(books);
        assert!(said.len() == 1 && said[0].contains("is not said: another thread has our notes"), "{said:?}");
        // Of a list the card has come half through, only so much is named.
        let lists = held(&marks.sent);
        let known = held(&KNOWN);
        let s = lists[1].as_ref().expect("the second");
        assert!(each_once(s, 4, 0, &known).ends_with(": ms 1111111111111111 with ps 2222222222222222, ms 5555555555555555 with ps 6666666666666666 NEW"), "{}", each_once(s, 4, 0, &known));
        assert!(each_once(s, 2, 0, &known).ends_with(": cs 4444444444444444, ms 3333333333333333"), "no wait yet: {}", each_once(s, 2, 0, &known));
        assert!(each_once(s, 0, 0, &known).ends_with("(graphics queue), at none of its programs yet"));
        // One with more kinds than are named.
        let programs = (0..EACH as u32 + 2).map(|n| FIRST + n).collect();
        let long = each_once(&Sent { number: 9, queue: D3D12_COMMAND_LIST_TYPE_DIRECT, programs, steps: Vec::new() }, u32::MAX, 0, &[]);
        assert!(long.contains("at one of 302 pieces of work of 302 kinds") && long.ends_with(", program 299 and 2 more"), "{long}");
        assert!(gpu.complaints().is_empty());
    }

    /// Of a list the card began and never ended the report says at which step of its structures for rays it was, on a card of Intel's; on another it says nothing
    /// of steps. (The list's last mark is left out: a card cannot be made to stand in one here.)
    #[test]
    fn a_report_says_at_which_step_of_its_structures_a_card_of_intels_was() {
        use super::super::card::{Intel, TEST_INTEL};
        let Some(gpu) = Gpu::get() else { return };
        for card in [Some(Intel::First), None] {
            let marks = Marks::new(&gpu.device).expect("marks");
            let (memory, mut l) = open(&gpu, 0);
            let structures = |l: &mut Open| {
                goes_on_with_ours(l, super::super::clock::STRUCTURES);
                is_next(l, true);
                step_waits(l);
                step(l, Does::Triangles, [90, 0]);
                step(l, Does::Triangles, [10, 0]);
                step_waits(l);
                step(l, Does::Updates, [3, 64]);
            };
            TEST_INTEL.set(card);
            marks.begins(&mut l);
            structures(&mut l);
            TEST_INTEL.set(None);
            marks.sent(&mut l);
            // SAFETY: the list is ours and complete.
            unsafe { l.list.Close() }.unwrap();
            gpu.execute(&l.list);
            let told = marks.told();
            let steps = "; of its structures for rays 2 of 2 steps begun, 1 of them done before the last wait; the last first: an update (3 geometries, 64 triangles), 2 unpackings of triangles \
                         in a row (100 triangles); in all of the list: 2 unpackings of triangles (100 triangles), an update (3 geometries, 64 triangles)";
            assert!(told.contains("BEGUN AND NOT FINISHED, the last it went on with: structures for rays"), "{told}");
            assert_eq!((told.ends_with(steps), told.contains("steps begun")), (card.is_some(), card.is_some()), "{card:?}: {told}");
            // Recorded again without any, it has none: what the card wrote for the time before is not taken for them.
            // SAFETY: the card is through with it.
            unsafe { memory.Reset().and_then(|()| l.list.Reset(&memory, None)) }.unwrap();
            TEST_INTEL.set(card);
            marks.begins(&mut l);
            TEST_INTEL.set(None);
            goes_on_with_ours(&mut l, super::super::clock::COPIES);
            is_next(&mut l, true);
            marks.sent(&mut l);
            // SAFETY: as above.
            unsafe { l.list.Close() }.unwrap();
            gpu.execute(&l.list);
            assert_eq!(marks.word(0, STEP), 0, "{card:?}");
            assert!(marks.told().ends_with("the last first: copies"), "{}", marks.told());
        }
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    /// The program named is the one the card stood at only if all before it is done. Else it can be any of those that are not, and the report says so.
    #[test]
    fn a_report_names_one_program_or_says_that_it_may_be_another() {
        // Four pieces of work, the second and the fourth of them the same program.
        // (Which of them waited until all before was done, by their places.)
        let told = |begun, waited: &[usize]| {
            let mut all = [1, 2, 3, 2];
            waited.iter().for_each(|&place| all[place - 1] |= WAITED);
            came(&all, begun, 0, |n| ["none", "a", "b", "c"][n as usize].to_owned())
        };
        let said = |last: &str, rest: &str| (last.to_owned(), rest.to_owned());
        assert_eq!(told(0, &[1]), said("none", "0 of its 4 pieces of work begun (the last of the 4 is b)"));
        assert_eq!(told(1, &[1, 2]), said("a", "1 of its 4 pieces of work begun (the last of the 4 is b), 0 of them done before the last wait: it was most likely at the last one, else at a wait or a copy of ours in front of the next (b); the last first: a"));
        assert_eq!(told(3, &[1, 3]), said("c", "3 of its 4 pieces of work begun (the last of the 4 is b), 2 of them done before the last wait: it was most likely at the last one, else at a wait or a copy of ours in front of the next (b); the last first: c, b, a"));
        let several = "3 of its 4 pieces of work begun (the last of the 4 is b), 0 of them done before the last wait: it was most likely at the last one or at one of the 2 before it, else at a wait or a copy of ours in front of the next (b); the last first: c, b, a";
        // (That one waits which the card has not come to says nothing.)
        assert_eq!([told(3, &[]), told(3, &[1, 4])], [said("c", several), said("c", several)]);
        // The same program twice: which of the two it was is known.
        assert_eq!(told(2, &[2]), said("b", "2 of its 4 pieces of work begun (the last of the 4 is b), 1 of them done before the last wait: it was most likely at the last one, else at a wait or a copy of ours in front of the next (c); the last first: b, a"));
        let two = "4 of its 4 pieces of work begun, 2 of them done before the last wait: it was most likely at the last one or at the one before it, else at a wait or a copy of ours at the end of the list; the last first: b, c, b, a";
        assert_eq!(told(4, &[2, 3]), said("b", two));
        // What the memory cannot have in it is not believed: no panic in a report on a lost card.
        assert_eq!(told(9, &[2, 3]), told(4, &[2, 3]));
    }

    /// Of a batch that waits for nothing the last piece that was begun says little. What the card noted as done says which ones it cannot be, and of which one at least it is.
    #[test]
    fn a_report_says_which_pieces_are_not_done_for_sure() {
        // Eight pieces. In front of the fourth and the seventh the card writes when all before is done.
        let told = |begun, done, waited: &[usize]| {
            let mut all = [1, 2, 3, 4, 5, 6, 7, 8];
            [4, 7].iter().for_each(|&place: &usize| all[place - 1] |= NOTED);
            waited.iter().for_each(|&place| all[place - 1] = place as u32 | WAITED);
            came(&all, begun, done, |n| ["none", "a", "b", "c", "d", "e", "f", "g", "h"][n as usize].to_owned()).1
        };
        assert_eq!(
            told(8, 3, &[]),
            "8 of its 8 pieces of work begun, 3 of them done: ONE AT LEAST OF THE NEXT 3 IS NOT, or a copy of ours between them: d, e, f; 2 more were begun behind those, and may be done \
             or not"
        );
        let first = "4 of its 8 pieces of work begun (the last of the 8 is h), 0 of them done: ONE AT LEAST OF THE NEXT 3 IS NOT, or a copy of ours between them: a, b, c; 1 more were \
                     begun behind those, and may be done or not";
        assert_eq!(told(4, 0, &[]), first);
        // The note in front of the seventh came: it is the seventh or the eighth, and nobody knows which.
        assert_eq!(
            told(8, 6, &[]),
            "8 of its 8 pieces of work begun, 6 of them done: it was most likely at the last one or at the one before it, else at a wait or a copy of ours at the end of the list; the \
             last first: h, g, f, e, d, c, b, a"
        );
        // It has not begun the fourth, so nobody knows whether it was to note anything by then.
        assert!(told(3, 0, &[]).contains("3 of its 8 pieces of work begun (the last of the 8 is h), 0 of them done before the last wait: it was most likely at the last one or at one of"));
        // All that was begun is done: the note came, and the piece behind it was not begun.
        assert_eq!(told(6, 6, &[]), "6 of its 8 pieces of work begun (the last of the 8 is h), all of them done: it was at a wait or a copy of ours behind them");
        // A wait behind the last note says more than that.
        assert!(told(6, 3, &[6]).contains(", 5 of them done before the last wait: it was most likely at the last one, else"), "{}", told(6, 3, &[6]));
        // A piece that waits has no note, and one behind it counts from there.
        assert!(told(8, 0, &[5]).contains(", 4 of them done: ONE AT LEAST OF THE NEXT 2 IS NOT, or a copy of ours between them: e, f; 2 more"), "{}", told(8, 0, &[5]));
        // What the memory cannot have in it: no panic in a report on a lost card.
        assert!(told(2, 99, &[]).contains("all of them done"));
        assert_eq!(told(0, 99, &[]), "0 of its 8 pieces of work begun (the last of the 8 is h)");
    }

    /// The notes themselves: in front of every so many pieces since the last wait, once all before it is done, and none where a wait says it already.
    #[test]
    fn what_is_done_is_noted_in_front_of_every_so_many_pieces() {
        let (all, list) = super::super::noted::tests::told(false, std::time::Duration::ZERO);
        let mut l = Open { list, number: 0, name: 0, marks: Vec::new(), crumbs: Vec::new(), stood: Stood::default() };
        let mut run = |every: u32, waits: &[u32]| {
            NOTES.set(every);
            as_if_marked(&mut l, 0x1000);
            for n in 1..=9 {
                goes_on(&mut l, 100 + n);
                is_next(&mut l, waits.contains(&n));
            }
            NOTES.set(EVERY);
            let said = std::mem::take(&mut *all.lock().unwrap());
            // (Those of what is begun: one for each, in between.)
            assert_eq!(said.iter().filter(|s| s.starts_with("marks 1008=") && s.ends_with(" as 1")).count(), 9);
            let done: Vec<(usize, String)> = said.iter().enumerate().filter(|(_, s)| s.starts_with("marks 1010=")).map(|(i, s)| (i, s["marks 1010=".len()..].to_owned())).collect();
            // (Each stands in front of the one it speaks for.)
            done.iter().for_each(|(i, s)| assert_eq!(said[i + 1], format!("marks 1008={:x} as 1", s.split(' ').next().unwrap().parse::<u32>().unwrap() + 1)));
            (done.into_iter().map(|(_, s)| s).collect::<Vec<_>>(), waited(&l))
        };
        assert_eq!(run(3, &[]).0, ["3 as 2", "6 as 2"]);
        assert_eq!(run(3, &[1, 5]), (vec!["3 as 2".into(), "7 as 2".into()], (1..=9).map(|n| n == 1 || n == 5).collect()));
        assert_eq!(run(3, &[4, 7]).0, [""; 0], "a wait says it");
        assert_eq!(run(1, &[]).0, (1..=8).map(|n| format!("{n} as 2")).collect::<Vec<_>>());
        assert_eq!(run(0, &[]).0, [""; 0]);
        assert_eq!(run(EVERY, &[]).0, [""; 0], "nine are too few");
        assert_eq!([every_of(None, false), every_of(None, true), every_of(Some(" 8 "), true), every_of(Some("0"), false), every_of(Some("each"), false)], [EVERY, 1, 8, 0, EVERY]);
    }

    /// A piece that is noted late has its own work in the list by then: a note there would wait for it, too, and the report would look for the one that stands before it.
    #[test]
    fn a_piece_that_is_noted_late_says_nothing_of_what_is_done() {
        let (all, list) = super::super::noted::tests::told(false, std::time::Duration::ZERO);
        let mut l = Open { list, number: 0, name: 0, marks: Vec::new(), crumbs: Vec::new(), stood: Stood::default() };
        NOTES.set(3);
        as_if_marked(&mut l, 0x1000);
        for n in 1..=6 {
            goes_on(&mut l, 100 + n);
            // (The fourth, whose turn it is, is noted as the fifth comes.)
            if n != 4 {
                is_next(&mut l, false);
            }
        }
        let note = |place: u32| format!("marks 1008={place:x} as 1");
        assert_eq!(*all.lock().unwrap(), [note(1), note(2), note(3), note(4), "marks 1010=4 as 2".to_owned(), note(5), note(6)]);
        assert_eq!(l.stood.programs.iter().map(|n| n & NOTED != 0).collect::<Vec<_>>(), [false, false, false, false, true, false]);
        all.lock().unwrap().clear();
        // The last of a list may be late, too: what is behind it says that all of it is done.
        [107, 108, 109].into_iter().for_each(|n| goes_on(&mut l, n));
        ends(&mut l);
        assert_eq!(*all.lock().unwrap(), [note(7), note(8), note(9), "marks 1004=7 as 2".to_owned()]);
        all.lock().unwrap().clear();
        // It counts all the same: notes are never further apart than so many pieces for that.
        as_if_marked(&mut l, 0x1000);
        for n in 1..=4 {
            goes_on(&mut l, 100 + n);
            if n != 2 {
                is_next(&mut l, false);
            }
        }
        NOTES.set(EVERY);
        assert_eq!(*all.lock().unwrap(), [note(1), note(2), note(3), "marks 1010=3 as 2".to_owned(), note(4)]);
    }

    /// A list that ran has all of its notes. And from one that stands the report names those first of which one is not done.
    #[test]
    fn the_card_notes_what_is_done_and_the_report_goes_by_it() {
        let Some(gpu) = Gpu::get() else { return };
        let marks = Marks::new(&gpu.device).expect("marks");
        let (memory, mut l) = open(&gpu, 0);
        NOTES.set(3);
        marks.begins(&mut l);
        let names: Vec<u32> = (0..9).map(|n| number(&l, || format!("cs {:016x}", 0xa0 + n % 5))).collect();
        for n in names {
            goes_on(&mut l, n);
            is_next(&mut l, false);
        }
        NOTES.set(EVERY);
        marks.sent(&mut l);
        // SAFETY: the list is ours and complete.
        unsafe { l.list.Close() }.unwrap();
        gpu.execute(&l.list);
        assert_eq!((marks.word(0, PROGRAM), marks.word(0, DONE)), (9, 6), "all of its notes are there, and nobody said that the list is done");
        assert!(marks.which()[0].contains("at one of 3 pieces of work of 3 kinds"), "{:?}", marks.which());
        // As if it stood in the fifth.
        // SAFETY: a word of the marks' memory, which the card is through with.
        unsafe { &*marks.words.add(DONE) }.store(3, Relaxed);
        let cs = |n: u32| format!("cs {n:016x} NEW");
        let told = format!(
            "list {} (graphics queue), 3 pieces of work done; ONE AT LEAST OF THE NEXT 3 IS NOT, or a copy of ours between them; each kind once, in the order the list came to it (x: so \
             often; NEW: no list before had it): {}, {}, {}; begun behind those, and done or not: 3 pieces of 3 kinds: {}, {}, {}",
            l.stood.number, cs(0xa3), cs(0xa4), cs(0xa0), cs(0xa1), cs(0xa2), cs(0xa3)
        );
        assert_eq!(marks.which(), [told]);
        assert!(marks.told().contains("9 of its 9 pieces of work begun, 3 of them done: ONE AT LEAST OF THE NEXT 3 IS NOT, or a copy of ours between them: cs 00000000000000a3, "), "{}", marks.told());
        // As if it stood in front of the seventh, with all before it done.
        // SAFETY: as above.
        unsafe { &*marks.words.add(PROGRAM) }.store(6, Relaxed);
        unsafe { &*marks.words.add(DONE) }.store(6, Relaxed);
        assert!(marks.which()[0].ends_with("(graphics queue), at none of its programs: all 6 pieces of work that were begun are done"), "{:?}", marks.which());
        // Begun again it keeps nothing of the time before.
        // SAFETY: the card is through with both.
        unsafe { memory.Reset().and_then(|()| l.list.Reset(&memory, None)) }.unwrap();
        marks.begins(&mut l);
        marks.sent(&mut l);
        // SAFETY: as above.
        unsafe { l.list.Close() }.unwrap();
        gpu.execute(&l.list);
        assert_eq!((marks.word(0, PROGRAM), marks.word(0, DONE)), (0, 0));
    }

    /// Each piece is noted once, by one number. Where nobody said that its barriers are in the list, it is noted before the next one or the list's end, and none
    /// is lost.
    #[test]
    fn a_piece_is_noted_where_its_barriers_end() {
        let (all, list) = super::super::noted::tests::told(false, std::time::Duration::ZERO);
        let mut l = Open { list, number: 0, name: 0, marks: Vec::new(), crumbs: Vec::new(), stood: Stood::default() };
        let marks = |l: &mut Open, f: &dyn Fn(&mut Open)| {
            f(l);
            std::mem::take(&mut *all.lock().unwrap())
        };
        // (Begun is written once all before it has begun, the end once all is done.)
        let note = |place: u32| format!("marks 1008={place:x} as 1");
        as_if_marked(&mut l, 0x1000);
        assert_eq!(marks(&mut l, &|l| goes_on(l, 20)), [""; 0], "not before its barriers");
        assert_eq!(marks(&mut l, &|l| is_next(l, true)), [note(1)]);
        assert_eq!(marks(&mut l, &|l| is_next(l, true)), [""; 0], "once");
        assert_eq!(marks(&mut l, &|l| { goes_on(l, 20); is_next(l, false) }), [""; 0], "it goes on with the same");
        assert_eq!(marks(&mut l, &|l| { goes_on(l, 21); goes_on(l, 22) }), [note(2)], "late, but noted");
        assert_eq!(marks(&mut l, &|l| ends(l)), [note(3), "marks 1004=7 as 2".to_owned()]);
        assert_eq!(waited(&l), [true, false, false], "of one that is noted late nobody knows it");
        // One that does not come after all, and the same one when it does.
        assert_eq!(marks(&mut l, &|l| { goes_on(l, 23); takes_back(l); takes_back(l); ends(l) }), ["marks 1004=7 as 2"]);
        assert_eq!((last(&l), is_due(&l)), (Some(22), false));
        assert_eq!(marks(&mut l, &|l| { goes_on(l, 23); assert!(is_due(l)); is_next(l, false) }), [note(4)]);
        // The parts of a list of our own have their names, whether or not a clock runs.
        let own = |l: &mut Open| super::super::clock::parts(None, l, || ["a part of a test", "another of it", "a part of a test"].into_iter().for_each(super::super::clock::part));
        assert_eq!(marks(&mut l, &own), [note(5), note(6), note(7)]);
        let named = |n: u32| held(&KNOWN)[(n - FIRST) as usize].name.clone();
        assert_eq!(l.stood.programs[4..].iter().map(|&n| named(n)).collect::<Vec<_>>(), ["our own: a part of a test", "our own: another of it", "our own: a part of a test"]);
        super::super::clock::part("of no list of ours");
        assert_eq!(l.stood.programs.len(), 7);
        // Without marks nothing is written at all.
        l.stood = Stood::default();
        assert_eq!(marks(&mut l, &|l| { goes_on(l, 20); is_next(l, true); ends(l) }), [""; 0]);
    }
}
