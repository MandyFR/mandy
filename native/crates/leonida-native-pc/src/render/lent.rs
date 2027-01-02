//! Pages of the title's memory that the card reads where they are, and that come and go: only on a Mac, whose card reads the processor's memory as fast as its own.
//!
//! What the processor alone fills had a copy on the card. Here whole runs of such pages ([`GRANULE`]) are opened for the card, and the copy goes. They are numbered like
//! the blocks that stay ([`Space::show`]), behind those, so that all who ask where an address lies find them ([`Space::place`], [`Space::va`]).
//!
//! Two rules keep the card from reading noughts (`docs/macos.md`): a run is shown only when the card is through with every list that was sent before it was opened, for
//! those do not know its memory; and its memory goes to nobody else before the card is through with every list that may read it.
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering::AcqRel, Ordering::Acquire, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::super::fresh;
use super::*;

/// So many runs at the most.
const MOST: usize = BLOCK as usize - SHOWS;

pub(super) struct Lent {
    slots: Box<[AtomicPtr<Shown>]>,
    books: Mutex<Books>,
    pub(super) runs: AtomicU64,
    pub(super) bytes: AtomicU64,
    given: AtomicU64,
    back: AtomicU64,
    /// Held while pages go from one memory to the other ([`Space::changes`]).
    between: Mutex<()>,
    /// Where such runs can come: whether all of some bytes was handed out for the card. Nothing: they are not asked for.
    pub(super) can_come: OnceLock<fn(u64, u64) -> bool>,
}

#[derive(Default)]
struct Books {
    /// By their first granule.
    runs: BTreeMap<u64, Run>,
    free: Vec<u16>,
    /// So many slots were ever used.
    used: u16,
    /// What is not shown any more, as it came: nobody else gets its memory yet.
    leaving: VecDeque<Leaving>,
}

struct Run {
    slot: u16,
    count: u64,
    /// The calls that may not know it ([`fresh::now`]).
    since: u64,
    shown: bool,
}

struct Leaving {
    slot: u16,
    from: u64,
    to: u64,
    /// The frame it was in, and the calls that may read it.
    frame: u64,
    since: u64,
}

impl Lent {
    pub(super) fn new() -> Lent {
        let none = || AtomicPtr::new(std::ptr::null_mut());
        Lent { slots: (0..MOST).map(|_| none()).collect(), books: Mutex::default(), between: Mutex::default(), runs: AtomicU64::new(0), bytes: AtomicU64::new(0), given: AtomicU64::new(0), back: AtomicU64::new(0), can_come: OnceLock::new() }
    }

    /// The run with a number ([`Space::shown_at`]), counted from the first behind those that stay.
    #[inline]
    pub(super) fn get(&self, n: usize) -> Option<&Shown> {
        // SAFETY: nought, or a box that is taken back only when nobody can have it any more ([`Space::lent_turn`]).
        unsafe { self.slots.get(n)?.load(Acquire).as_ref() }
    }

    /// Whether the card may read an address where it lies, sooner or later.
    #[inline]
    pub(super) fn may_come(&self, address: u64) -> bool {
        self.can_come.get().is_some_and(|the_cards| the_cards(address, 1))
    }

    fn books(&self) -> MutexGuard<'_, Books> {
        self.books.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        for slot in &self.slots {
            let p = slot.swap(std::ptr::null_mut(), AcqRel);
            if !p.is_null() {
                // SAFETY: made by `Box::into_raw`, and nobody has the space any more.
                drop(unsafe { Box::from_raw(p) });
            }
        }
    }
}

impl Space {
    /// From now on pages are lent ([`Self::lend`]) where `the_cards` says that all of some bytes was handed out for the card: whoever writes a view there has to be told when
    /// its memory changes ([`Self::may_go`]), so this comes before the first of them.
    pub(crate) fn lends(&self, the_cards: fn(u64, u64) -> bool) {
        let _ = self.lent.can_come.set(the_cards);
    }

    /// Whether the card's memory for a granule can go for the title's own: `holders` buffers have it and nobody else, it has no second address, and nobody copied
    /// something there.
    pub(crate) fn can_lend(&self, g: u64, holders: u32) -> bool {
        self.can_lend_locked(&self.lock(), g, holders)
    }

    fn can_lend_locked(&self, b: &Backing, g: u64, holders: u32) -> bool {
        let second = self.part(g / PER).is_some_and(|p| p.second[(g % PER) as usize].load(Acquire) != 0) || b.second.as_ref().is_some_and(|s| s.at.contains_key(&g));
        b.places.contains_key(&g) && b.held.get(&g) == Some(&holders) && self.shown_at(g) == 0 && !second && !b.copied.contains(&g) && !b.meant.contains_key(&g)
    }

    /// Opens `count` granules from `first` on for the card. They are shown once it is through with what it was sent before ([`Self::lent_turn`]).
    pub(crate) fn lend(&self, first: u64, count: u64) -> Result<(), String> {
        let (from, to) = (first * GRANULE, (first + count) * GRANULE);
        let mut books = self.lent.books();
        if books.runs.range(..first + count).next_back().is_some_and(|(at, run)| at + run.count > first) {
            return Err("some of these pages are the card's to read already".into());
        }
        let slot = match books.free.pop() {
            Some(slot) => slot,
            None if usize::from(books.used) < MOST => {
                books.used += 1;
                books.used - 1
            }
            None => return Err("no more runs of pages for the card".into()),
        };
        match self.open_pages(from, to) {
            Ok(shown) => {
                let before = self.lent.slots[usize::from(slot)].swap(Box::into_raw(Box::new(shown)), AcqRel);
                debug_assert!(before.is_null(), "a slot that is free");
                books.runs.insert(first, Run { slot, count, since: fresh::now(), shown: false });
                self.lent.given.fetch_add(1, Relaxed);
                Ok(())
            }
            Err(why) => {
                books.free.push(slot);
                Err(why)
            }
        }
    }

    fn open_pages(&self, from: u64, to: u64) -> Result<Shown, String> {
        let device: ID3D12Device13 = self.device.cast().map_err(err("a device that opens memory in place"))?;
        let (begin, end) = Self::committed(from, to)?;
        if (begin, end) != (from, to) {
            return Err(format!("pages {from:#x} to {to:#x} are not whole"));
        }
        // SAFETY: committed memory of the title's, whole granules of one allocation; whoever gives it back asks [`Self::still_read`] first.
        let heap: ID3D12Heap = unsafe { device.OpenExistingHeapFromAddress1(from as *const _, (to - from) as usize) }.map_err(err("opening pages in place"))?;
        ours::counted(Kind::Shown, &heap, to - from);
        let flags = D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER;
        let resource = self.over(&heap, 0, to - from, flags)?;
        // SAFETY: a plain query.
        let va = unsafe { resource.GetGPUVirtualAddress() };
        Ok(Shown { resource, va, from, to, at: 0, later: Default::default(), memory: Behind::Whole(heap), opened: Some(Instant::now()), lent: false, flags })
    }

    /// Once a frame. `through`: whether the card is through with so many calls. What it was waited for is shown from now on, if `holders` still says as many buffers as the
    /// card's memory has: their bytes are returned with `true`, for views of them are to be made anew, and with `false` those that came to nothing. And what nobody reads any
    /// more goes.
    pub(crate) fn lent_turn(&self, through: &dyn Fn(u64) -> bool, holders: &dyn Fn(u64) -> u32) -> Vec<(u64, u64, bool)> {
        let (now, mut books) = (self.frame.load(Relaxed), self.lent.books());
        while books.leaving.front().is_some_and(|l| l.frame + FRAMES <= now && through(l.since)) {
            let Some(l) = books.leaving.pop_front() else { break };
            self.forget(&mut books, l.slot);
        }
        let ready: Vec<u64> = books.runs.iter().filter(|(_, run)| !run.shown && through(run.since)).map(|(&first, _)| first).collect();
        let mut turned = Vec::new();
        for first in ready {
            let Some(&Run { slot, count, .. }) = books.runs.get(&first) else { continue };
            let mut b = self.lock();
            if !(first..first + count).all(|g| self.can_lend_locked(&b, g, holders(g))) {
                drop(b);
                // (Something came or went meanwhile. Nobody ever saw it.)
                books.runs.remove(&first);
                self.forget(&mut books, slot);
                turned.push((first * GRANULE, count * GRANULE, false));
                continue;
            }
            for g in first..first + count {
                self.part_of(g / PER).shown_at[(g % PER) as usize].store((SHOWS as u16 + slot + 1) | LOOSE, Release);
                // The card's memory goes, when the lists that read it are done.
                b.held.remove(&g);
                b.left.insert(g, now);
                b.leaving.push_back((now, g));
            }
            drop(b);
            self.gone.fetch_add(1, Release);
            books.runs.get_mut(&first).expect("just looked").shown = true;
            self.lent.runs.fetch_add(1, Relaxed);
            self.lent.bytes.fetch_add(count * GRANULE, Relaxed);
            turned.push((first * GRANULE, count * GRANULE, true));
        }
        turned
    }

    /// A slot nobody has any more.
    fn forget(&self, books: &mut Books, slot: u16) {
        let p = self.lent.slots[usize::from(slot)].swap(std::ptr::null_mut(), AcqRel);
        if !p.is_null() {
            // SAFETY: made by `Box::into_raw`. No granule leads to it since [`FRAMES`] frames or ever, and the card is through with it.
            drop(unsafe { Box::from_raw(p) });
        }
        books.free.push(slot);
    }

    /// The card reads the title's memory in all of these bytes, in one run that was lent. (Over the edge of two no address of the card's has all of them.)
    pub(crate) fn is_lent(&self, address: u64, len: u64) -> bool {
        let of = |g| self.shown_at(g) & BLOCK;
        address < SPAN && usize::from(of(address / GRANULE)) > SHOWS && Self::touched(address, len).all(|(g, _)| of(g) == of(address / GRANULE))
    }

    /// The run a byte lies in that the card reads where it is: its first granule and how many.
    pub(crate) fn lent_run(&self, address: u64) -> Option<(u64, u64)> {
        let g = address / GRANULE;
        let books = self.lent.books();
        let (&first, run) = books.runs.range(..=g).next_back()?;
        (run.shown && g < first + run.count).then_some((first, run.count))
    }

    /// Whoever has this may have pages that lie nowhere for a moment: they are shown no more, and the card's memory is not behind them yet ([`Self::take_back`], then
    /// [`Self::hold`]). Meanwhile nobody else opens them by their address ([`Self::show`]): that would be for good, and a buffer that begins in the page before would
    /// have its end in another memory.
    pub(crate) fn lent_changes(&self) -> MutexGuard<'_, ()> {
        self.lent.between.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The runs with any of these bytes are shown no more: a buffer that lies there needs memory of the card's again. All of their bytes, and whether they had been shown.
    /// ([`Self::changes`] first.)
    pub(crate) fn take_back(&self, address: u64, len: u64) -> Vec<(u64, u64, bool)> {
        let (first, last) = (address / GRANULE, (address + len.max(1) - 1) / GRANULE);
        let mut books = self.lent.books();
        let those: Vec<u64> = books.runs.range(..=last).rev().take_while(|(at, run)| *at + run.count > first).map(|(&at, _)| at).collect();
        let mut gone = Vec::new();
        for at in those {
            let Some(Run { slot, count, shown, .. }) = books.runs.remove(&at) else { continue };
            self.lent.back.fetch_add(1, Relaxed);
            let (from, to) = (at * GRANULE, (at + count) * GRANULE);
            gone.push((from, to - from, shown));
            if !shown {
                self.forget(&mut books, slot);
                continue;
            }
            {
                let _b = self.lock();
                for g in at..at + count {
                    self.part_of(g / PER).shown_at[(g % PER) as usize].store(0, Release);
                }
            }
            self.gone.fetch_add(1, Release);
            self.lent.runs.fetch_sub(1, Relaxed);
            self.lent.bytes.fetch_sub(count * GRANULE, Relaxed);
            books.leaving.push_back(Leaving { slot, from, to, frame: self.frame.load(Relaxed), since: fresh::now() });
        }
        gone
    }

    /// The card may still read some of these bytes, though no run is shown there any more.
    pub(crate) fn still_read(&self, address: u64, len: u64) -> bool {
        self.lent.books().leaving.iter().any(|l| l.from < address + len && address < l.to)
    }

    #[cfg(test)]
    pub(crate) fn lent_bytes(&self) -> u64 {
        self.lent.bytes.load(Relaxed)
    }

    /// Bytes of the card's memory behind addresses.
    #[cfg(test)]
    pub(crate) fn held_bytes(&self) -> u64 {
        self.lock().places.len() as u64 * GRANULE
    }

    pub(super) fn lent_line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        let l = &self.lent;
        if n(&l.given) == 0 {
            return String::new();
        }
        format!("; {} MiB read where they lie, in {} runs ({} opened, {} taken back, {} leaving)", n(&l.bytes) >> 20, n(&l.runs), n(&l.given), n(&l.back), l.books().leaving.len())
    }
}
