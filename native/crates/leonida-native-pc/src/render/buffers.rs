//! The engine's buffers: which bytes of the title's memory have a copy on the card (`docs/PC_RENDER.md`, "Memory").
//!
//! A buffer object of the engine's names bytes of the title's memory. Most are filled by the processor alone: once, when the object is
//! made, or between a lock and its unlock. The card gets a copy then, at the same address of its own space ([`Space`]). Memory in which both
//! are to see each other's writes at any time is shown to the card where it is, and nothing is ever copied. But only what was opened for that when it
//! was new ([`pieces`]). The dents of a car are such buffers in streamed memory: they get a copy when the engine has filled them ([`Buffers::filled`]).
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use windows::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};

use super::files;
use super::rings;
use super::slow::{self, On};
use super::space::{GRANULE, Space, Wants};
use super::written;
use crate::system::{memory, pieces};
use crate::title::get;

/// A buffer object of the engine's as it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    address: u64,
    len: u64,
    bind: u16,
    flags: u16,
}

/// Its bind bit for constants: the object then has a view record of its own.
const CONSTANTS: u16 = 4;
/// Its bind bit for what shaders write.
const UNORDERED: u16 = 0x80;
/// The memory flags that say it lies inside another object's bytes.
const INSIDE: u16 = 0x2040;

impl Seen {
    /// # Safety
    /// `object` is a buffer or a texture object of the engine's, alive for the call.
    unsafe fn at(object: usize) -> Seen {
        // SAFETY: the caller's.
        unsafe {
            let bind = get::<u16>(object + 0xe);
            let len = u64::from(get::<u32>(object + 8)) * u64::from(get::<u16>(object + 0xc) & 0xfff);
            let memory = get::<u64>(object + 0x18);
            Seen {
                address: if memory == 0 && bind & CONSTANTS == 0 { get::<u64>(object + 0x38) } else { memory },
                // (What programs read as constants, vertices or indices the engine makes a multiple of 16.)
                len: if bind & 7 != 0 { len.next_multiple_of(16) } else { len },
                bind,
                flags: get::<u16>(object + 0x10),
            }
        }
    }

    fn texture(&self) -> bool {
        self.flags & 0x1f80 == 0x980
    }

    /// The processor and the card see each other's writes in this memory.
    fn coherent(&self) -> bool {
        self.flags & 3 >= 2
    }

    /// The processor alone fills it: no program writes it, nor are it the arguments of draws, which programs mostly write.
    fn processors_alone(&self) -> bool {
        const CARD_WRITES: u16 = 0x180;
        !self.coherent() && self.bind & CARD_WRITES == 0
    }
}

/// How many pages the card reads in one piece where they lie, at the most: if one of their buffers has to have memory of the card's again, all of them have.
const IN_ONE: u64 = 16;
/// So many frames a page has to have been as it is: what comes and goes at once keeps its copy.
pub(super) const SETTLED: u64 = 30;
/// So many runs are opened in a frame.
const A_FRAME: usize = 64;

/// The buffers of a page of the title's ([`GRANULE`]).
#[derive(Default, Clone, Copy, Debug)]
struct Page {
    /// Those the processor alone fills, and the others.
    alone: u32,
    others: u32,
    /// The last frame one came or went.
    since: u64,
    /// So many of them go on in the next page.
    over: u32,
    /// It is opened for the card, or shown by now.
    lent: bool,
}

/// Which pages hold what, where the card may read them in place ([`Buffers::shares`]).
#[derive(Default)]
struct Pages {
    of: BTreeMap<u64, Page>,
    /// Those that changed, and in which frame.
    changed: std::collections::VecDeque<(u64, u64)>,
    /// The buffers in pages the card reads where they lie: they have no memory of the card's.
    lent: Books,
    /// Of those that have it: the ones the processor alone fills, in pages of the card's.
    alone: HashSet<usize>,
}

fn pages_of(address: u64, len: u64) -> std::ops::RangeInclusive<u64> {
    address / GRANULE..=(address + len.max(1) - 1) / GRANULE
}

impl Pages {
    fn come(&mut self, address: u64, len: u64, alone: bool, frame: u64) {
        let all = pages_of(address, len);
        for g in all.clone() {
            let page = self.of.entry(g).or_default();
            *(if alone { &mut page.alone } else { &mut page.others }) += 1;
            page.over += u32::from(g != *all.end());
            page.since = frame;
            self.changed.push_back((frame, g));
        }
    }

    fn go(&mut self, address: u64, len: u64, alone: bool, frame: u64) {
        let all = pages_of(address, len);
        for g in all.clone() {
            let Some(page) = self.of.get_mut(&g) else { continue };
            let n = if alone { &mut page.alone } else { &mut page.others };
            *n = n.saturating_sub(1);
            page.over = page.over.saturating_sub(u32::from(g != *all.end()));
            page.since = frame;
            if page.alone + page.others == 0 && !page.lent {
                self.of.remove(&g);
            } else {
                self.changed.push_back((frame, g));
            }
        }
    }

    /// Whether any buffer is left in some pages.
    fn any(&self, mut pages: std::ops::Range<u64>) -> bool {
        pages.any(|g| self.of.get(&g).is_some_and(|page| page.alone + page.others != 0))
    }

    /// They are the card's to read where they lie, or not any more.
    fn mark(&mut self, pages: std::ops::Range<u64>, lent: bool, frame: u64) {
        for g in pages {
            let Some(page) = self.of.get_mut(&g) else { continue };
            (page.lent, page.since) = (lent, frame);
            if page.alone + page.others == 0 && !lent {
                self.of.remove(&g);
            } else if !lent {
                self.changed.push_back((frame, g));
            }
        }
    }

    /// The pages that have been as they are since [`SETTLED`] frames, of those that changed.
    fn settled(&mut self, now: u64) -> BTreeSet<u64> {
        let mut all = BTreeSet::new();
        while self.changed.front().is_some_and(|(frame, _)| frame + SETTLED <= now) {
            let Some((frame, g)) = self.changed.pop_front() else { break };
            if self.of.get(&g).is_some_and(|page| page.since == frame && page.others == 0 && page.alone != 0 && !page.lent) {
                all.insert(g);
            }
        }
        all
    }
}

/// Pages in a row out of `may`, each run with every buffer that touches it whole inside, [`IN_ONE`] at the most: the first and how many. `over`: whether a buffer lies in
/// this page and in the next one.
fn runs(may: &BTreeSet<u64>, over: impl Fn(u64) -> bool) -> Vec<(u64, u64)> {
    let mut all = Vec::new();
    let mut left = may.iter().copied().peekable();
    while let Some(first) = left.next() {
        let mut last = first;
        while left.next_if_eq(&(last + 1)).is_some() {
            last += 1;
        }
        // (Behind the last edge that no buffer crosses; what is before the first such edge belongs to a page that may not.)
        let mut from = if over(first.wrapping_sub(1)) { (first..=last).find(|&g| !over(g)).map_or(last + 1, |g| g + 1) } else { first };
        while from <= last {
            let most = last.min(from + IN_ONE - 1);
            match (from..=most).rev().find(|&g| !over(g)) {
                Some(end) => {
                    all.push((from, end - from + 1));
                    from = end + 1;
                }
                // (One buffer longer than that: not in place.)
                None => from = (most..=last).find(|&g| !over(g)).map_or(last + 1, |g| g + 1),
            }
        }
    }
    all
}

/// Which bytes are held for which object.
#[derive(Default)]
struct Books {
    by_object: HashMap<usize, (u64, u64)>,
    by_address: BTreeMap<(u64, usize), u64>,
}

impl Books {
    /// Those that begin in these bytes.
    fn within(&self, address: u64, len: u64) -> Vec<usize> {
        self.by_address.range((address, 0)..(address + len.max(1), 0)).map(|((_, object), _)| *object).collect()
    }
    fn insert(&mut self, object: usize, address: u64, len: u64) {
        self.by_object.insert(object, (address, len));
        self.by_address.insert((address, object), len);
    }
    fn remove(&mut self, object: usize) -> Option<(u64, u64)> {
        let (address, len) = self.by_object.remove(&object)?;
        self.by_address.remove(&(address, object));
        Some((address, len))
    }
}

/// See the module.
pub(crate) struct Buffers {
    space: Arc<Space>,
    books: Mutex<Books>,
    /// Those shown where they lie, by object: address and bytes.
    in_place: Mutex<HashMap<usize, (u64, u64)>>,
    /// The pages of the title's memory the card reads where they lie, without a copy: on a Mac, if that is asked for.
    pages: Option<Mutex<Pages>>,
    /// Whether all of some bytes was handed out for the card ([`crate::system::streamed_for_the_card`]): then nobody else has anything in those pages.
    the_cards: fn(u64, u64) -> bool,
    /// Is told of the view record a buffer of constants was made with (the device wrote it, not the function that says so for the others).
    constants: Box<dyn Fn(usize) + Send + Sync>,
    /// Is told of bytes that the card finds somewhere else from now on ([`Space::hold`]): views of them may be there already.
    moved: Box<dyn Fn(u64, u64) + Send + Sync>,
    counts: Counts,
    left: written::Left,
    whys: Mutex<HashMap<String, u64>>,
}

#[derive(Default)]
struct Counts {
    made: AtomicU64,
    gone: AtomicU64,
    streamed_out: AtomicU64,
    shown: AtomicU64,
    /// Coherent ones that lie beside memory of the card's: they get a copy at each unlock.
    beside: AtomicU64,
    /// Coherent ones in memory that was not opened when it was new. They get copies, too.
    streamed: AtomicU64,
    /// Those in the block of the frames' data, which is the card's memory itself.
    framed: AtomicU64,
    nowhere: AtomicU64,
    /// Those that came into pages the card reads where they lie.
    in_pages: AtomicU64,
    /// Those in the pool of the render targets, which only the card writes: it has memory for them, and there are no bytes to copy.
    pooled: AtomicU64,
    unlocks: AtomicU64,
    parts: AtomicU64,
    bytes: AtomicU64,
    filled: AtomicU64,
    microseconds: AtomicU64,
}

/// Whether the processor may read all of the bytes, of which there are some.
///
/// The game's memory comes and goes in whole pages of ours, so a byte of each is enough. (Windows has a function that says it, but it goes over all
/// the memory round the address that is of the same kind, a page at a time: up to a millisecond, and a hundred models can arrive in one frame.)
fn readable(address: u64, len: u64) -> bool {
    let next = (address + 1).next_multiple_of(GRANULE);
    std::iter::once(address).chain((next..address + len).step_by(GRANULE as usize)).all(|at| files::copied(at, &mut [0]))
}

impl Buffers {
    pub(crate) fn new(space: Arc<Space>, constants: Box<dyn Fn(usize) + Send + Sync>, moved: Box<dyn Fn(u64, u64) + Send + Sync>) -> Buffers {
        // (Not by itself yet: docs/macos.md, "Memory".)
        let shares = !cfg!(test) && crate::panels::on_mac() && !std::env::var("LEONIDA_NATIVE_RENDER_BUFFERS_IN_PLACE").is_ok_and(|v| v.trim() == "0");
        let the_cards = crate::system::streamed_for_the_card;
        if shares {
            space.lends(the_cards);
        }
        Buffers { space, books: Mutex::default(), in_place: Mutex::default(), pages: shares.then(Mutex::default), the_cards, constants, moved, counts: Counts::default(), left: Default::default(), whys: Mutex::default() }
    }

    fn in_place(&self) -> MutexGuard<'_, HashMap<usize, (u64, u64)>> {
        self.in_place.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn books(&self) -> MutexGuard<'_, Books> {
        self.books.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn why(&self, whole: &str) {
        let why = whole;
        // (Without its numbers, so that it is one reason.)
        let why = why.split(" at 0x").next().unwrap_or(why);
        let mut n = self.whys.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = n.get_mut(why) {
            *c += 1;
        } else if n.len() < 50 {
            tracing::warn!(whole, "PC renderer: a buffer the card does not get (counted from here on)");
            n.insert(why.to_owned(), 1);
        }
    }

    /// What an object says, with the title's address of its memory (the processor finds the frames' data elsewhere).
    ///
    /// # Safety
    /// As [`Seen::at`].
    unsafe fn seen(&self, object: usize) -> Seen {
        // SAFETY: the caller's.
        let mut s = unsafe { Seen::at(object) };
        s.address = self.space.title_address(s.address);
        s
    }

    /// Copies the processor's bytes at `from` to where the card reads the title's `address`.
    ///
    /// # Safety
    /// `from` is readable for `len` bytes.
    unsafe fn put(&self, address: u64, from: usize, len: u64) {
        // SAFETY: the caller's.
        match unsafe { self.space.write(address, from as *const u8, len) } {
            Ok(()) => _ = self.counts.bytes.fetch_add(len, Relaxed),
            Err(why) => self.why(&why),
        }
    }

    /// Whether a buffer both use lies in memory that was opened for the card when it was new. Opened later, by its address, a page of streamed memory
    /// would never go back to Windows, and what others write into it at that moment could be lost.
    fn may_be_shown(&self, s: &Seen) -> bool {
        /// How many are told of.
        const TOLD: u64 = 8;
        let yes = pieces::around(s.address as usize).is_some();
        if !yes && self.counts.streamed.fetch_add(1, Relaxed) < TOLD {
            tracing::info!("PC renderer: a buffer the processor and the card both use lies in streamed memory, and gets copies: {s:x?}");
        }
        yes
    }

    /// Where the bytes of a buffer lie that both use and that has memory of the card's: its processor does not see what the card writes.
    pub(crate) fn on_card(&self, object: usize) -> Option<(u64, u64)> {
        let held = self.books().by_object.get(&object).copied();
        // SAFETY: an object in the books is alive: the engine says when one goes.
        held.filter(|_| unsafe { self.seen(object) }.coherent())
    }

    fn took(&self, began: Instant) {
        self.counts.microseconds.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Buffers, began);
    }

    /// The engine made a buffer, or made it again; its first bytes are in its memory.
    ///
    /// # Safety
    /// `object` is a buffer object of the engine's, alive for the call.
    pub(crate) unsafe fn created(&self, object: usize) {
        let began = Instant::now();
        // SAFETY: the caller's.
        let s = unsafe { self.seen(object) };
        self.let_go(object);
        self.left.made(s.address);
        self.counts.made.fetch_add(1, Relaxed);
        if self.space.in_arena(s.address) {
            self.space.in_place(s.address, s.len);
            self.counts.framed.fetch_add(1, Relaxed);
            return;
        }
        if s.texture() || s.len == 0 || !Space::holds(s.address, s.len) {
            self.counts.nowhere.fetch_add(1, Relaxed);
            if s.address != 0 && s.len != 0 && !s.texture() {
                self.why(&format!("a buffer past the space's end at {:#x}: {s:?}", s.address));
            }
            return;
        }
        // SAFETY: the caller's.
        let alone = unsafe { rings::alone(get(object + 8), get(object + 0xc), s.bind) };
        let mut went = Vec::new();
        if let Some(mut pages) = self.pages() {
            let may = !alone && s.processors_alone() && s.bind & CONSTANTS == 0 && (self.the_cards)(s.address, s.len);
            let frame = self.space.frames();
            if may && self.space.is_lent(s.address, s.len) {
                // (The card reads these pages where they lie already: what the processor wrote is there.)
                pages.come(s.address, s.len, true, frame);
                pages.lent.insert(object, s.address, s.len);
                self.counts.in_pages.fetch_add(1, Relaxed);
                drop(pages);
                return self.took(began);
            }
            went = self.take_back(&mut pages, s.address, s.len);
            pages.come(s.address, s.len, may, frame);
            if may {
                pages.alone.insert(object);
            }
        }
        went.into_iter().for_each(|(address, len)| (self.moved)(address, len));
        let shown = if s.coherent() && !alone && self.may_be_shown(&s) {
            match self.space.show(s.address, s.len, Wants::Buffer) {
                Ok(true) => {
                    self.counts.shown.fetch_add(1, Relaxed);
                    self.in_place().insert(object, (s.address, s.len));
                    true
                }
                Ok(false) => {
                    self.counts.beside.fetch_add(1, Relaxed);
                    false
                }
                Err(why) => {
                    self.why(&why);
                    false
                }
            }
        } else {
            false
        };
        if !shown {
            if s.bind & UNORDERED != 0 || memory::in_pool(s.address) {
                self.space.card_writes(s.address, s.len);
            }
            match self.space.hold(s.address, s.len) {
                Ok(moved) => {
                    self.books().insert(object, s.address, s.len);
                    if memory::in_pool(s.address) {
                        self.counts.pooled.fetch_add(1, Relaxed);
                    } else if readable(s.address, s.len) {
                        // SAFETY: just looked.
                        unsafe { self.put(s.address, s.address as usize, s.len) };
                    } else {
                        self.why("memory the processor cannot read");
                    }
                    if moved {
                        (self.moved)(s.address, s.len);
                    }
                }
                Err(why) => self.why(&why),
            }
        }
        if s.bind & CONSTANTS != 0 {
            // SAFETY: the caller's: such an object has its record's address there.
            let record = unsafe { get::<usize>(object + 0x38) };
            if record != 0 {
                (self.constants)(record);
            }
        }
        self.took(began);
    }

    /// The processor is through with writing, by the engine's record of its lock (before the engine's own function ends that). `written`: how many bytes
    /// from the first on it wrote, where that is known without the record ([`written::bytes`]).
    ///
    /// # Safety
    /// `lock` is a lock of the engine's (64 bytes), its object and the memory it hands out alive for the call.
    pub(crate) unsafe fn unlocked(&self, lock: usize, written: Option<u64>) {
        const TO_READ: u8 = 1;
        // SAFETY: the caller's.
        let (from, object, mode) = unsafe { (get::<usize>(lock), get::<usize>(lock + 0x30), get::<u8>(lock + 0x3c)) };
        if from == 0 || object == 0 || mode == TO_READ {
            return;
        }
        let began = Instant::now();
        // SAFETY: the caller's.
        let s = unsafe { self.seen(object) };
        if self.space.in_arena(s.address) {
            self.space.in_place(s.address, s.len);
            return;
        }
        if s.texture() {
            // Rows of texels, which the card copies from where it has memory for them.
            // SAFETY: the caller's: the lock says how many bytes it handed out.
            let len = u64::from(unsafe { get::<u32>(lock + 0x18) });
            if len != 0 && self.space.backed(from as u64, len) {
                // SAFETY: the memory of the lock.
                unsafe { self.put(from as u64, from, len) };
            }
            return;
        }
        if s.len == 0 || !Space::holds(s.address, s.len) {
            return;
        }
        // SAFETY: the caller's: what was written, if the engine says it (from the first byte of the whole).
        let [begin, end] = unsafe { get::<[u64; 2]>(lock + 0x20) };
        let inside = s.flags & INSIDE != 0;
        let part = !inside && begin < end && end <= s.len;
        let (at, len) = if part { (begin, end - begin) } else { (0, s.len) };
        self.counts.unlocks.fetch_add(1, Relaxed);
        self.counts.parts.fetch_add(u64::from(part), Relaxed);
        // (Inside another object's bytes the pointer says where.)
        let address = if inside { from as u64 } else { s.address };
        // (Behind it nothing has changed since the unlock before, or since the buffer was made: the card has that.)
        let len = match written.filter(|&w| !inside && !part && w < len) {
            Some(written) => {
                // SAFETY: the memory of the lock.
                unsafe { self.left.out(address, from, written, len) };
                written
            }
            None => len,
        };
        if len != 0 {
            // SAFETY: the memory of the lock, or the part of it that was written.
            unsafe { self.put(address + at, from + at as usize, len) };
        }
        self.took(began);
    }

    /// The processor wrote a buffer's bytes without a lock (the engine's copies of vertices for its editor).
    ///
    /// # Safety
    /// As [`Self::created`].
    pub(crate) unsafe fn filled(&self, object: usize) {
        let held = self.books().by_object.get(&object).copied();
        if let Some((address, len)) = held {
            self.counts.filled.fetch_add(1, Relaxed);
            // SAFETY: the memory of a live buffer of the engine's.
            unsafe { self.put(address, address as usize, len) };
        }
    }

    fn pages(&self) -> Option<MutexGuard<'_, Pages>> {
        self.pages.as_ref().map(|pages| pages.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The pages with any of these bytes are not the card's to read where they lie any more: the buffers in them get memory of the card's again. All bytes that lie
    /// elsewhere on the card now: whoever has views of them has to be told, when nobody has `pages`.
    fn take_back(&self, pages: &mut Pages, address: u64, len: u64) -> Vec<(u64, u64)> {
        let (frame, mut went, _still) = (self.space.frames(), Vec::new(), self.space.lent_changes());
        for (from, bytes, shown) in self.space.take_back(address, len) {
            pages.mark(from / GRANULE..(from + bytes) / GRANULE, false, frame);
            if !shown {
                continue;
            }
            for object in pages.lent.within(from, bytes) {
                let Some((address, len)) = pages.lent.remove(object) else { continue };
                if let Err(why) = self.space.hold(address, len) {
                    self.why(&why);
                    continue;
                }
                self.books().insert(object, address, len);
                pages.alone.insert(object);
                if readable(address, len) {
                    // SAFETY: just looked.
                    unsafe { self.put(address, address as usize, len) };
                }
            }
            went.push((from, bytes));
        }
        went
    }

    /// Once a frame: pages that have been as they are for a while are opened for the card, and read there once it is `through` with the calls that do not know them.
    pub(crate) fn turn(&self, through: &dyn Fn(u64) -> bool) {
        let Some(mut pages) = self.pages() else { return };
        let (now, mut went) = (self.space.frames(), Vec::new());
        let turned = self.space.lent_turn(through, &|g| pages.of.get(&g).filter(|page| page.others == 0).map_or(0, |page| page.alone));
        for (from, bytes, shown) in turned {
            if !shown {
                pages.mark(from / GRANULE..(from + bytes) / GRANULE, false, now);
                continue;
            }
            let mut books = self.books();
            for object in books.within(from, bytes) {
                if let Some((address, len)) = books.remove(object) {
                    pages.lent.insert(object, address, len);
                    pages.alone.remove(&object);
                }
            }
            went.push((from, bytes));
        }
        let mut may = pages.settled(now);
        may.retain(|g| (self.the_cards)(g * GRANULE, GRANULE));
        let all = runs(&may, |g| pages.of.get(&g).is_some_and(|page| page.over != 0));
        for (n, (first, count)) in all.into_iter().enumerate() {
            if n >= A_FRAME {
                // (In the next frame.)
                for g in (first..first + count).rev() {
                    let since = pages.of.get(&g).map_or(0, |page| page.since);
                    pages.changed.push_front((since, g));
                }
            } else {
                match self.space.lend(first, count) {
                    Ok(()) => (first..first + count).for_each(|g| _ = pages.of.get_mut(&g).map(|page| page.lent = true)),
                    Err(why) => self.why(&why),
                }
            }
        }
        drop(pages);
        went.into_iter().for_each(|(address, len)| (self.moved)(address, len));
    }

    /// The engine gives a buffer's memory up.
    pub(crate) fn released(&self, object: usize) {
        if self.let_go(object) {
            self.counts.gone.fetch_add(1, Relaxed);
        }
    }

    fn let_go(&self, object: usize) -> bool {
        rings::gone(object);
        let both = self.in_place().remove(&object);
        if let Some((address, len)) = both {
            self.space.no_longer(address, len);
        }
        let mut pages = self.pages();
        if let Some(pages) = &mut pages
            && let Some((address, len)) = pages.lent.remove(object)
        {
            self.goes_from(pages, address, len);
            return true;
        }
        let held = self.books().remove(object);
        if let Some((address, len)) = held {
            if let Some(pages) = &mut pages {
                let alone = pages.alone.remove(&object);
                pages.go(address, len, alone, self.space.frames());
            }
            self.space.let_go(address, len);
        }
        held.is_some()
    }

    /// A buffer goes from pages the card reads where they lie. With the last one of a run the card is done with that.
    fn goes_from(&self, pages: &mut Pages, address: u64, len: u64) {
        let frame = self.space.frames();
        pages.go(address, len, true, frame);
        if let Some((first, count)) = self.space.lent_run(address)
            && !pages.any(first..first + count)
        {
            // (Nobody is left in it, so nobody has to be told.)
            self.take_back(pages, address, len);
        }
    }

    /// Streamed memory goes back: the buffers that lie in it are gone, whatever becomes of their objects.
    pub(crate) fn streamed_out(&self, address: u64, len: u64) {
        let mut pages = self.pages();
        let mut went = Vec::new();
        if let Some(pages) = &mut pages {
            let (frame, objects) = (self.space.frames(), pages.lent.within(address, len));
            self.counts.streamed_out.fetch_add(objects.len() as u64, Relaxed);
            for object in objects {
                rings::gone(object);
                if let Some((address, len)) = pages.lent.remove(object) {
                    pages.go(address, len, true, frame);
                }
            }
            // (Others get this memory next. What else lies in the same runs is copied, as far as it stays.)
            went = self.take_back(pages, address, len);
        }
        let gone: Vec<(u64, u64)> = {
            let mut b = self.books();
            let objects = b.within(address, len);
            let of = |o: usize| {
                rings::gone(o);
                let (address, len) = b.remove(o)?;
                if let Some(pages) = &mut pages {
                    let alone = pages.alone.remove(&o);
                    pages.go(address, len, alone, self.space.frames());
                }
                Some((address, len))
            };
            objects.into_iter().filter_map(of).collect()
        };
        drop(pages);
        went.into_iter().for_each(|(address, len)| (self.moved)(address, len));
        let both: Vec<_> = self.in_place().extract_if(|_, (a, _)| a.wrapping_sub(address) < len.max(1)).map(|(_, bytes)| bytes).collect();
        both.into_iter().for_each(|(address, len)| self.space.no_longer(address, len));
        self.counts.streamed_out.fetch_add(gone.len() as u64, Relaxed);
        for (address, len) in gone {
            self.space.let_go(address, len);
        }
    }

    /// Every buffer there is, by address: its bytes, bind and memory flags, whether the card reads the title's own memory there, and for those
    /// that are meant to be read there what the system says of that memory.
    ///
    /// # Safety
    /// The engine makes and releases no buffer meanwhile (else a line is wrong).
    pub(crate) unsafe fn all(&self) -> String {
        let meant = self.in_place().clone();
        let mut all: Vec<(u64, u64, usize, bool)> = self.books().by_object.iter().map(|(&o, &(a, len))| (a, len, o, false)).collect();
        all.extend(meant.into_iter().map(|(o, (a, len))| (a, len, o, true)));
        all.sort_unstable();
        let mut text = String::new();
        for (address, len, object, meant) in all {
            // SAFETY: the caller's: an object that is alive.
            let s = unsafe { Seen::at(object) };
            let there = self.space.pointer(address) == Some(address as *mut u8);
            text += &format!("{address:#x} +{len:#x} object {object:#x} bind {:#x} flags {:#x} {}", s.bind, s.flags, if there { "title" } else { "card" });
            if meant {
                let mut m = MEMORY_BASIC_INFORMATION::default();
                // SAFETY: a plain query into our own structure.
                unsafe { VirtualQuery(Some(address as *const _), &mut m, size_of_val(&m)) };
                text += &format!(
                    " MEANT allocation {:#x} region {:#x} +{:#x} protect {:#x} type {:#x}",
                    m.AllocationBase as usize, m.BaseAddress as usize, m.RegionSize, m.Protect.0, m.Type.0
                );
            }
            text.push('\n');
        }
        text
    }

    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let held = self.books().by_object.len();
        format!(
            "buffers: {} made ({} shown in place, {} beside memory of the card's, {} in the frames' data, {} the card's alone, {} without memory, {} in pages the card reads where they lie), {} gone, {} streamed out, {held} held; {} unlocks ({} of a part), \
             {} filled; {} MiB copied, {:.1} ms; {:?}",
            n(&c.made),
            n(&c.shown),
            n(&c.beside),
            n(&c.framed),
            n(&c.pooled),
            n(&c.nowhere),
            n(&c.in_pages),
            n(&c.gone),
            n(&c.streamed_out),
            n(&c.unlocks),
            n(&c.parts),
            n(&c.filled),
            n(&c.bytes) >> 20,
            n(&c.microseconds) as f64 / 1000.0,
            self.whys.lock().unwrap_or_else(|e| e.into_inner()),
        ) + &self.left.line()
            + &rings::line()
            + &super::recorder::near()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;
    use windows::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    /// Memory at an address of the title's, for good.
    fn memory(at: usize, bytes: usize) -> usize {
        // SAFETY: a plain reservation of our own.
        let p = unsafe { VirtualAlloc(Some(at as *const _), bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_eq!(p, at, "the place is free");
        p
    }

    fn put<T>(at: usize, value: T) {
        // SAFETY: memory of the test's.
        unsafe { (at as *mut T).write_unaligned(value) }
    }

    /// An engine's buffer: its bytes' address, count, stride, bind and memory flags.
    pub(in crate::render) fn object(address: usize, count: u32, stride: u16, bind: u16, flags: u16) -> Box<[u64; 9]> {
        let o = Box::new([0u64; 9]);
        let at = o.as_ptr() as usize;
        put(at + 8, count);
        put(at + 0xc, stride);
        put(at + 0xe, bind);
        put(at + 0x10, flags);
        put(at + 0x18, address);
        o
    }

    fn lock(pointer: usize, object: usize, part: [u64; 2], mode: u8) -> Box<[u64; 8]> {
        let l = Box::new([0u64; 8]);
        let at = l.as_ptr() as usize;
        put(at, pointer);
        put(at + 0x20, part);
        put(at + 0x30, object);
        put(at + 0x3c, mode);
        l
    }

    /// Buffers of a Mac whose card reads what the processor alone fills where it lies; all memory counts as handed out for the card.
    pub(in crate::render) fn in_pages(space: &Arc<Space>, moved: Box<dyn Fn(u64, u64) + Send + Sync>) -> Buffers {
        space.lends(|_, _| true);
        let mut buffers = Buffers::new(space.clone(), Box::new(|_| ()), moved);
        (buffers.pages, buffers.the_cards) = (Some(Mutex::default()), |_, _| true);
        buffers
    }

    /// So many frames, in which the card is through with all it was sent, or with nothing.
    pub(in crate::render) fn frames(buffers: &Buffers, n: u64, through: bool) {
        for _ in 0..n {
            buffers.space.frame();
            buffers.turn(&|_| through);
        }
    }

    #[test]
    fn only_whole_pages_that_hold_nothing_else_are_shared() {
        let of = |pages: &[u64], over: &[u64]| runs(&pages.iter().copied().collect(), |g| over.contains(&g));
        assert_eq!(of(&[1, 2, 3, 7], &[]), [(1, 3), (7, 1)]);
        assert_eq!(of(&[], &[]), []);
        // A buffer that goes on in the next page needs that one, too, and one that came from the page before needs that.
        assert_eq!(of(&[1, 2, 3, 7], &[3, 7]), [(1, 2)]);
        assert_eq!(of(&[1, 2, 3, 7], &[0, 1, 6]), [(3, 1)]);
        // No more in one than [`IN_ONE`], cut where no buffer is cut.
        let many: Vec<u64> = (10..10 + 2 * IN_ONE + 3).collect();
        assert_eq!(of(&many, &[]), [(10, IN_ONE), (10 + IN_ONE, IN_ONE), (10 + 2 * IN_ONE, 3)]);
        assert_eq!(of(&many[..20], &[10 + IN_ONE - 1]), [(10, IN_ONE - 1), (10 + IN_ONE - 1, 5)]);
        // One that is longer than that keeps its copy; what lies behind it does not.
        let long: Vec<u64> = (10..10 + IN_ONE + 1).collect();
        assert_eq!(of(&many[..IN_ONE as usize + 4], &long), [(12 + IN_ONE, 2)]);
    }

    #[test]
    fn what_the_card_writes_or_both_use_keeps_its_copy() {
        let of = |bind, flags| Seen { address: 0x1000, len: 64, bind, flags }.processors_alone();
        assert!([(0x9, 0x1601), (0x8, 0x1380), (1, 0), (2, 0)].iter().all(|&(bind, flags)| of(bind, flags)));
        assert!([(0x88, 0), (0x108, 0), (0x188, 0), (1, 2), (1, 3)].iter().all(|&(bind, flags)| !of(bind, flags)));
    }

    /// The whole way of a page: a copy first, then read where it lies when the card is through with what does not know it, and a copy again when something of the card's
    /// comes into it.
    #[test]
    fn on_a_mac_a_page_changes_hands_only_behind_the_lists_that_read_it() {
        let Some(gpu) = Gpu::get().filter(|_| crate::panels::on_mac()) else { return };
        const G: usize = GRANULE as usize;
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let went = Arc::new(Mutex::new(Vec::new()));
        let buffers = in_pages(&space, {
            let went = went.clone();
            Box::new(move |address, len| went.lock().unwrap().push((address, len)))
        });
        let m = memory(0x9_5000_0000, 32 * G);
        let at = |o: &Box<[u64; 9]>| o.as_ptr() as usize;
        let on_card = |a: usize| gpu.word_at(&space, a as u64);
        // Two in the first page, one over the edge of the second and the third, and one of the card's in the fifth.
        let all = [object(m + 0x100, 64, 4, 9, 0x1601), object(m + 0x8000, 64, 4, 8, 0x1380), object(m + 2 * G - 64, 32, 4, 9, 0x1601), object(m + 4 * G, 64, 4, 0x88, 0)];
        for (i, o) in all.iter().enumerate() {
            put(o[3] as usize, 100 + i as u32);
            // SAFETY: objects and locks of the test's, here and below.
            unsafe { buffers.created(at(o)) };
        }
        frames(&buffers, SETTLED + 2, false);
        let held = space.held_bytes();
        assert!(all.iter().all(|o| !space.is_shown(o[3])), "the card is at lists that do not know these pages");
        put(m + 0x100, 1u32);
        assert_eq!(on_card(m + 0x100), 100, "and reads its copy");
        frames(&buffers, 1, true);
        assert_eq!(all.each_ref().map(|o| space.is_shown(o[3])), [true, true, true, false]);
        assert_eq!(went.lock().unwrap().as_slice(), [(m as u64, 3 * GRANULE)], "whoever has views of them was told");
        assert_eq!([m + 0x100, m + 0x8000, m + 2 * G - 64].map(on_card), [1, 101, 102], "as it is in the title's memory now");
        frames(&buffers, 10, true);
        assert_eq!(held - space.held_bytes(), 3 * GRANULE, "their copies are gone");
        // Written again, in place and from somewhere else.
        put(m + 0x8000, 55u32);
        unsafe { buffers.unlocked(lock(m + 0x8000, at(&all[1]), [0, 0], 2).as_ptr() as usize, None) };
        let aside = [77u32; 64];
        unsafe { buffers.unlocked(lock(aside.as_ptr() as usize, at(&all[0]), [0, 0], 2).as_ptr() as usize, None) };
        assert_eq!([m + 0x100, m + 0x8000].map(on_card), [77, 55]);
        // One more that fits in is there at once. One that the card writes brings copies for all of that run.
        let more = object(m + 0xc000, 64, 4, 9, 0x1601);
        put(m + 0xc000, 66u32);
        unsafe { buffers.created(at(&more)) };
        assert_eq!((space.is_shown(m as u64), on_card(m + 0xc000)), (true, 66));
        went.lock().unwrap().clear();
        let written = object(m + 0xe000, 64, 4, 0x88, 0);
        put(m + 0xe000, 67u32);
        unsafe { buffers.created(at(&written)) };
        assert!((0..3).all(|g| !space.is_shown((m + g * G) as u64)));
        assert_eq!([m + 0x100, m + 0x8000, m + 2 * G - 64, m + 0xc000, m + 0xe000].map(on_card), [77, 55, 102, 66, 67]);
        assert_eq!(went.lock().unwrap().as_slice(), [(m as u64, 3 * GRANULE)]);
        // The title's memory is still the card's to read until it is through with that.
        assert!(space.still_read(m as u64, 16) && !space.still_read((m + 3 * G) as u64, 16));
        frames(&buffers, 10, false);
        assert!(space.still_read(m as u64, 16), "frames alone are not enough");
        frames(&buffers, 1, true);
        assert!(!space.still_read(m as u64, 16));
        for o in all.iter().chain([&more, &written]) {
            buffers.released(at(o));
        }
        frames(&buffers, 100, true);
        let pages = buffers.pages().unwrap();
        assert!(pages.of.is_empty() && pages.lent.by_object.is_empty() && pages.alone.is_empty() && buffers.books().by_object.is_empty());
        assert_eq!((space.held_bytes(), gpu.complaints()), (0, Vec::<String>::new()));
    }

    /// What goes takes its pages along, and what the same addresses hold next, with other memory behind them, is read as it is then.
    #[test]
    fn on_a_mac_memory_taken_anew_is_opened_anew() {
        let Some(gpu) = Gpu::get().filter(|_| crate::panels::on_mac()) else { return };
        const G: usize = GRANULE as usize;
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let buffers = in_pages(&space, Box::new(|_, _| ()));
        let m = memory(0x9_5100_0000, 8 * G);
        let at = |o: &Box<[u64; 9]>| o.as_ptr() as usize;
        for turn in 0..3u32 {
            let both = [0, 1].map(|i| object(m + i * G, 64, 4, 9, 0x1601));
            for (i, o) in both.iter().enumerate() {
                put(o[3] as usize, 10 * turn + i as u32);
                // SAFETY: an object of the test's.
                unsafe { buffers.created(at(o)) };
            }
            frames(&buffers, SETTLED + 2, true);
            assert!(space.is_shown(m as u64));
            assert_eq!([0, 1].map(|i| gpu.word_at(&space, (m + i * G) as u64)), [10 * turn, 10 * turn + 1], "turn {turn}");
            if turn == 1 {
                // One by one.
                buffers.released(at(&both[0]));
                assert!(space.is_shown(m as u64), "the other is still there");
                buffers.released(at(&both[1]));
            } else {
                buffers.streamed_out(m as u64, 2 * GRANULE);
            }
            assert!(!space.is_shown(m as u64) && space.still_read(m as u64, 2 * GRANULE));
            frames(&buffers, 10, true);
            assert!(!space.still_read(m as u64, 2 * GRANULE));
            // SAFETY: the test's memory, which the card is done with.
            unsafe {
                VirtualFree(m as *mut _, 2 * G, MEM_DECOMMIT).unwrap();
                assert!(!VirtualAlloc(Some(m as *const _), 2 * G, MEM_COMMIT, PAGE_READWRITE).is_null());
            }
        }
        assert!(buffers.pages().unwrap().of.is_empty());
        assert_eq!((space.held_bytes(), gpu.complaints()), (0, Vec::<String>::new()));
    }

    /// Of a list that goes back only some of a run goes: what stays there is read as before, from a copy.
    #[test]
    fn on_a_mac_what_stays_of_a_run_gets_its_copy_again() {
        let Some(gpu) = Gpu::get().filter(|_| crate::panels::on_mac()) else { return };
        const G: usize = GRANULE as usize;
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let buffers = in_pages(&space, Box::new(|_, _| ()));
        let m = memory(0x9_5200_0000, 8 * G);
        let at = |o: &Box<[u64; 9]>| o.as_ptr() as usize;
        let all: Vec<_> = (0..4).map(|i| object(m + i * G, 64, 4, 9, 0x1601)).collect();
        for (i, o) in all.iter().enumerate() {
            put(o[3] as usize, 20 + i as u32);
            // SAFETY: an object of the test's.
            unsafe { buffers.created(at(o)) };
        }
        frames(&buffers, SETTLED + 2, true);
        assert!((0..4).all(|i| space.is_shown((m + i * G) as u64)));
        buffers.streamed_out((m + G) as u64, GRANULE);
        put(m + G, 99u32);
        assert!((0..4).all(|i| !space.is_shown((m + i * G) as u64)));
        assert_eq!([0, 2, 3].map(|i| gpu.word_at(&space, (m + i * G) as u64)), [20, 22, 23]);
        // And later in place again, without the one that went.
        frames(&buffers, SETTLED + 12, true);
        assert_eq!([0, 1, 2, 3].map(|i| space.is_shown((m + i * G) as u64)), [true, false, true, true]);
        assert_eq!([0, 2, 3].map(|i| gpu.word_at(&space, (m + i * G) as u64)), [20, 22, 23]);
        for o in [&all[0], &all[2], &all[3]] {
            buffers.released(at(o));
        }
        frames(&buffers, 20, true);
        assert_eq!((space.held_bytes(), gpu.complaints()), (0, Vec::<String>::new()));
    }

    /// Between the two memories a page lies nowhere. Whoever looks for its bytes then waits, and does not open it by its address: that is for good. (In a game it was, once
    /// in three minutes, and 608 bytes began in the card's memory and ended in the title's.)
    #[test]
    fn on_a_mac_nobody_opens_a_page_that_is_on_its_way_back() {
        let Some(gpu) = Gpu::get().filter(|_| crate::panels::on_mac()) else { return };
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let buffers = in_pages(&space, Box::new(|_, _| ()));
        let m = memory(0x9_5300_0000, 2 * GRANULE as usize);
        let o = object(m, 64, 4, 9, 0x1601);
        put(m, 7u32);
        // SAFETY: an object of the test's.
        unsafe { buffers.created(o.as_ptr() as usize) };
        frames(&buffers, SETTLED + 2, true);
        assert!(space.is_shown(m as u64));
        // As `Buffers::take_back` does it, but slowly.
        let still = space.lent_changes();
        assert_eq!(space.take_back(m as u64, 64).len(), 1);
        let (told, hears) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let space = &space;
            s.spawn(move || told.send(space.show(m as u64 + 0x20, 4, Wants::Always("a root address"))));
            assert!(hears.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "it was opened meanwhile");
            space.hold(m as u64, 64).unwrap();
            drop(still);
            assert_eq!(hears.recv().unwrap(), Ok(false), "the card's memory is there");
        });
        assert!(!space.is_shown(m as u64) && space.backed(m as u64, 64));
    }

    /// Buffers of all kinds come and go in any order, close to each other: each always lies in one memory, and the card reads there what was written last.
    #[test]
    fn on_a_mac_whatever_comes_and_goes_the_card_reads_what_was_written_last() {
        let Some(gpu) = Gpu::get().filter(|_| crate::panels::on_mac()) else { return };
        const G: usize = GRANULE as usize;
        const ROOM: usize = 96 * G;
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let buffers = in_pages(&space, Box::new(|_, _| ()));
        let m = memory(0x9_5300_0000, ROOM);
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut any = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as usize % n
        };
        let at = |o: &Box<[u64; 9]>| o.as_ptr() as usize;
        let mut live: BTreeMap<usize, (Box<[u64; 9]>, usize, u32)> = BTreeMap::new();
        let (mut in_place, mut on_card, mut most) = (0, 0, 0);
        for turn in 0..1500u32 {
            let len = [256, 4096, G / 2, G, 3 * G, 20 * G][[0, 1, 1, 2, 2, 3, 3, 4, 5][any(9)]].next_multiple_of(256);
            let from = m + any((ROOM - len) / 256) * 256;
            let there: Vec<usize> = live.range(..from + len).filter(|(a, (_, l, _))| **a + l > from).map(|(a, _)| *a).collect();
            for a in there {
                let (o, ..) = live.remove(&a).unwrap();
                buffers.released(at(&o));
            }
            // (The processor's alone, nearly always; or one the card writes.)
            let o = object(from, len as u32 / 4, 4, if any(12) == 0 { 0x88 } else { 9 }, 0x1601);
            [from, from + len - 4].iter().for_each(|a| put(*a, turn));
            // SAFETY: objects and locks of the test's, here and below.
            unsafe { buffers.created(at(&o)) };
            live.insert(from, (o, len, turn));
            if turn % 3 == 0 {
                let n = any(live.len());
                let (&a, (o, len, says)) = live.iter_mut().nth(n).unwrap();
                *says = turn + 1_000_000;
                [a, a + *len - 4].iter().for_each(|a| put(*a, *says));
                unsafe { buffers.unlocked(lock(a, at(o), [0, 0], 2).as_ptr() as usize, None) };
            }
            // (Now and then it is quiet for long enough, and the card is not always through.)
            frames(&buffers, if turn % 25 == 0 { SETTLED + 2 } else { 1 }, turn % 4 != 0);
            for (&a, (_, len, _)) in &live {
                let shown: HashSet<bool> = pages_of(a as u64, *len as u64).map(|g| space.is_shown(g * GRANULE)).collect();
                assert!(shown.len() == 1 && space.backed(a as u64, *len as u64), "turn {turn}: {a:#x} +{len:#x} lies in two memories, or in none");
            }
            if turn % 50 == 0 {
                for (&a, (_, len, says)) in &live {
                    assert_eq!([a, a + len - 4].map(|a| gpu.word_at(&space, a as u64)), [*says; 2], "turn {turn}: {a:#x} +{len:#x}");
                    *(if space.is_shown(a as u64) { &mut in_place } else { &mut on_card }) += 1;
                }
                most = most.max(space.lent_bytes());
            }
        }
        assert!(in_place > 100 && on_card > 20 && most > 10 * GRANULE, "each kind was there: {in_place} in place, {on_card} on the card, {most} bytes");
        live.values().for_each(|(o, ..)| buffers.released(at(o)));
        frames(&buffers, 100, true);
        assert!(buffers.pages().unwrap().of.is_empty() && buffers.books().by_object.is_empty());
        assert_eq!((space.held_bytes(), space.lent_bytes(), gpu.complaints()), (0, 0, Vec::<String>::new()));
    }

    #[test]
    fn bytes_with_a_page_missing_are_not_read() {
        const AT: usize = 0x9_4e00_0000;
        const BYTES: usize = 4 * GRANULE as usize;
        // Memory behind the first, the second and the fourth page.
        // SAFETY: plain reservations of our own.
        unsafe {
            assert_eq!(VirtualAlloc(Some(AT as *const _), BYTES, MEM_RESERVE, PAGE_READWRITE) as usize, AT, "the place is free");
            for page in [0, 1, 3] {
                assert!(!VirtualAlloc(Some((AT + page * GRANULE as usize) as *const _), GRANULE as usize, MEM_COMMIT, PAGE_READWRITE).is_null());
            }
        }
        let (at, page) = (AT as u64, GRANULE);
        for (from, len, there) in [
            (0, 1, true),
            (0, 2 * page, true),
            (page - 1, 2, true),
            (8, 2 * page - 8, true),
            (8, 2 * page - 7, false),
            (2 * page - 1, 1, true),
            (2 * page - 1, 2, false),
            (2 * page, 16, false),
            (page, 3 * page, false),
            (3 * page, page, true),
            (3 * page + 5, page, false),
        ] {
            assert_eq!(readable(at + from, len), there, "{from:#x} +{len:#x}");
        }
        assert!(!readable(0x10, 16));
    }

    #[test]
    fn the_card_has_what_the_processor_wrote_as_long_as_the_buffer_lives() {
        let Some(gpu) = Gpu::get() else { return };
        const AT: usize = 0x9_4000_0000;
        let m = memory(AT, 1 << 20);
        let space = Arc::new(Space::new(&gpu.device).expect("the space"));
        let (told, went) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let buffers = Buffers::new(space.clone(), {
            let told = told.clone();
            Box::new(move |record| told.lock().unwrap().push(record))
        }, {
            let went = went.clone();
            Box::new(move |address, len| went.lock().unwrap().push((address, len)))
        });
        let on_card = |at: usize| gpu.word_at(&space, at as u64);
        let at = |o: &Box<[u64; 9]>| o.as_ptr() as usize;

        // Made with bytes in it, 20 of them rounded up to 32 (vertices).
        put(m + 0x100, [1u32, 2, 3, 4, 5]);
        let a = object(m + 0x100, 5, 4, 1, 0);
        // SAFETY: objects and locks of the test's, here and below.
        unsafe { buffers.created(at(&a)) };
        assert_eq!([0, 4, 16].map(|i| on_card(m + 0x100 + i)), [1, 2, 5]);
        assert_eq!(buffers.books().by_object[&at(&a)], ((m + 0x100) as u64, 32));
        // Written again, but the lock says only which part; then all of it; a lock to read changes nothing.
        put(m + 0x100, [10u32, 20, 30, 40, 50]);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [4, 12], 2).as_ptr() as usize, None) };
        assert_eq!([0, 4, 8, 12].map(|i| on_card(m + 0x100 + i)), [1, 20, 30, 4]);
        put(m + 0x100, [11u32, 21]);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [0, 0], 1).as_ptr() as usize, None) };
        assert_eq!(on_card(m + 0x100), 1);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [0, 0], 2).as_ptr() as usize, None) };
        assert_eq!([0, 4, 8].map(|i| on_card(m + 0x100 + i)), [11, 21, 30]);
        // How far it wrote is known without the lock: that much is copied, and never more than there is.
        put(m + 0x100, [13u32, 23, 33]);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [0, 0], 2).as_ptr() as usize, Some(8)) };
        assert_eq!([0, 4, 8].map(|i| on_card(m + 0x100 + i)), [13, 23, 30]);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [0, 0], 2).as_ptr() as usize, Some(0)) };
        assert_eq!(on_card(m + 0x108), 30);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [8, 12], 2).as_ptr() as usize, Some(4)) };
        assert_eq!(on_card(m + 0x108), 33);
        put(m + 0x108, 34u32);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [0, 0], 2).as_ptr() as usize, Some(1 << 40)) };
        assert_eq!(on_card(m + 0x108), 34);
        put(m + 0x100, [11u32, 21, 30]);
        unsafe { buffers.unlocked(lock(m + 0x100, at(&a), [0, 0], 2).as_ptr() as usize, None) };
        // Without a lock.
        put(m + 0x100, 12u32);
        unsafe { buffers.filled(at(&a)) };
        assert_eq!(on_card(m + 0x100), 12);

        // Memory both write is shown in place, if it was opened when it was new: nothing is copied, nothing is held.
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let new = pieces::new(1 << 20, 0).expect("a piece") + 0x2_0000;
        let b = object(new, 64, 4, 0, 2);
        unsafe { buffers.created(at(&b)) };
        put(new, 77u32);
        assert_eq!((on_card(new), space.pointer(new as u64).is_none_or(|p| p as usize == new)), (77, true));
        // Streamed memory was not: a copy when it is made and whenever the engine has filled it, and Windows gets the page back.
        let dents = object(m + 0x8_0000, 16, 4, 1, 2);
        put(m + 0x8_0000, 70u32);
        unsafe { buffers.created(at(&dents)) };
        put(m + 0x8_0000, 71u32);
        assert_eq!((space.is_shown((m + 0x8_0000) as u64), on_card(m + 0x8_0000)), (false, 70));
        unsafe { buffers.filled(at(&dents)) };
        assert_eq!((on_card(m + 0x8_0000), space.opened_by_address()), (71, 0));
        buffers.released(at(&dents));
        // SAFETY: memory of the test's that nobody has any more.
        unsafe { VirtualFree((m + 0x8_0000) as *mut _, 0x1_0000, MEM_DECOMMIT) }.expect("the page goes back");
        // Shown because a view of it came first: the buffer has the card's memory all the same, and who has views of it is told.
        let early = (m + 0x5_0000) as u64;
        assert_eq!(space.show(early, 64, Wants::Perhaps), Ok(true));
        let f = object(m + 0x5_0000, 16, 4, 0, 0);
        put(m + 0x5_0000, 8u32);
        unsafe { buffers.created(at(&f)) };
        assert_eq!((space.is_shown(early), on_card(m + 0x5_0000), std::mem::take(&mut *went.lock().unwrap())), (false, 8, vec![(early, 64)]));
        put(m + 0x5_0000, 9u32);
        assert_eq!(on_card(m + 0x5_0000), 8);
        buffers.released(at(&f));
        // The one both use goes, and nobody needs the title's memory there any more; made again it does.
        assert!(!space.may_go(new as u64));
        buffers.released(at(&b));
        assert!(space.may_go(new as u64));
        unsafe { buffers.created(at(&b)) };
        unsafe { buffers.created(at(&b)) };
        buffers.released(at(&b));
        assert!(space.may_go(new as u64) && went.lock().unwrap().is_empty());
        // Beside memory of the card's it gets a copy like the others.
        put(m + 0x200, 5u32);
        let c = object(m + 0x200, 4, 4, 0, 3);
        unsafe { buffers.created(at(&c)) };
        put(m + 0x200, 6u32);
        assert_eq!(on_card(m + 0x200), 5);
        unsafe { buffers.unlocked(lock(m + 0x200, at(&c), [0, 0], 2).as_ptr() as usize, None) };
        assert_eq!(on_card(m + 0x200), 6);

        // Constants: the record is passed on.
        let d = object(m + 0x3000, 4, 16, CONSTANTS, 0);
        put(at(&d) + 0x38, 0x1234usize);
        unsafe { buffers.created(at(&d)) };
        assert_eq!(*told.lock().unwrap(), [0x1234]);

        // Gone: by the engine's word, by streaming, and because the object was made again.
        let far = memory(AT + (32 << 20), 1 << 20);
        buffers.released(at(&a));
        buffers.released(at(&a));
        put(at(&d) + 0x18, far);
        unsafe { buffers.created(at(&d)) };
        assert_eq!(buffers.books().by_address.keys().copied().collect::<Vec<_>>(), [((m + 0x200) as u64, at(&c)), (far as u64, at(&d))]);
        assert!(space.backed(far as u64, 64));
        buffers.streamed_out(far as u64, 0x1000);
        assert_eq!(buffers.books().by_object.len(), 1);
        buffers.released(at(&d));
        // (The memory goes some frames later, and only what nobody holds.)
        (0..10).for_each(|_| space.frame());
        assert!(space.backed((m + 0x200) as u64, 16) && !space.backed(far as u64, 16));
        // An object whose memory cannot be read has some on the card all the same.
        let e = object(AT + (64 << 20), 4, 4, 0, 0);
        unsafe { buffers.created(at(&e)) };
        assert_eq!(buffers.whys.lock().unwrap().keys().cloned().collect::<Vec<_>>(), ["memory the processor cannot read"]);
        // One in the pool of the render targets has too, and there it is as it should be.
        let pool = memory::pool_range(1 << 20);
        let f = object(pool + 0x100, 4, 4, 0, 1);
        // SAFETY: an object of the test's.
        unsafe { buffers.created(at(&f)) };
        assert!(space.backed(pool as u64 + 0x100, 16) && memory::in_pool(pool as u64) && !memory::in_pool(pool as u64 + (1 << 20)));
        assert_eq!((buffers.whys.lock().unwrap().values().sum::<u64>(), buffers.counts.pooled.load(Relaxed)), (1, 1));
        assert!(gpu.complaints().is_empty());
    }
}
