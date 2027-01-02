//! The heaps of views that programs see (`docs/PC_RENDER.md`, "Views that stand still").
//!
//! Direct3D does not let a view be written over while a list that may read it is being recorded or is on the card. A texture of the files comes
//! whenever it comes, though, and its slot is read in every frame. So there are [`HEAPS`] heaps with the same slots, and lists get one of them: the
//! present one. What comes is written where views are copied from (the plain heap) and only marked here. At the end of a frame a heap that no list has
//! any more is brought up to date and becomes the present one ([`Views::turn_heaps`]). Until then a draw that names such a view itself is given a copy in the
//! ring of its list's heap ([`Views::copy_of`]).
//!
//! What the engine writes goes into the present heap at once: it writes a place when nobody reads what was there, and a draw of the same frame wants
//! it. A list that is still recorded may have an older heap, which gets it too. The others are marked.
//!
//! What a borrower is given goes into every heap a list has: an entry of a ready table may borrow another place's view, and the word that tells programs whose
//! is one for all heaps. Where that other place is written anew, the entry gets a view of its own and another word at once ([`GIVEN`]), and a list on its way with
//! an older heap reads that word, and finds its view with it. (Nobody was given the entry's own slot while it borrowed, or not for some frames: `Vacant`.)
//!
//! On a Mac a list must not find a view of memory that was made after it was sent ([`super::super::fresh`]). What is only marked keeps to that by itself: whoever gets the next
//! heap is sent later. What goes into heaps at once may find such lists there. So it is marked as well ([`To::Late`]), and goes into the same heaps before the next lists are sent, once the
//! card is through with those that do not know its memory ([`Views::before_sending`]).
//!
//! A heap takes 30 MiB of the card. Where that is much ([`card::small`]) there are two from the start, and the third is made when it is missed
//! ([`Views::one_more_heap`]). With two what comes waits for a frame or two more; no heap a list has is written for it either way.
use std::sync::atomic::fence;
use std::sync::{OnceLock, RwLock, RwLockReadGuard};

use super::super::card;
use super::super::ends::LONGEST;
use super::*;

/// The present one, and two for the frames the card may be behind: with two in all every other frame would find none free, and one list that stays
/// open while a loading screen goes by would hold up all that comes.
const HEAPS: usize = 3;
/// What came has waited so long for one of two heaps: a list stays open, as behind a loading screen, and it takes the third.
const LATE: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 250 });
/// So few slots are copied while nobody else may write one.
const FEW: u32 = 64;

/// `LEONIDA_NATIVE_RENDER_VIEWS_AT_ONCE=1`: one heap, and what comes is written over what is there at once, as it was.
fn at_once() -> bool {
    static IS: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| leonida_native_core::switch::on("LEONIDA_NATIVE_RENDER_VIEWS_AT_ONCE"));
    *IS
}

/// How many there are from the start: as `LEONIDA_NATIVE_RENDER_VIEW_HEAPS` says (`2` or `3`), or by the card's memory.
fn from_the_start(said: Option<&str>, small: bool) -> usize {
    match said.map(str::trim) {
        Some("2") => 2,
        Some("3") => HEAPS,
        _ if small => 2,
        _ => HEAPS,
    }
}

/// Of an entry of a ready table ([`Slot::ready`]): it borrowed a view and is given its own just now.
pub(super) const GIVEN: u8 = 2;

/// Where a view is written. (Beside the plain heap, but for the last two.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum To {
    /// A lasting slot: the present heap and whichever is still recorded with. One of the ring: its block's heap.
    Now,
    /// A lasting slot: heaps nobody has yet. Lists go on reading what was there.
    Behind,
    /// As [`Self::Now`], a little later: only on a Mac, for memory that lists on their way do not know.
    Late,
    /// A slot of the ring: its block's heap alone, and the plain heap alone.
    Seen,
    Plain,
}

/// One of the heaps.
pub(in crate::render) struct Visible {
    pub(super) heap: Heap,
    index: usize,
    /// How many were the present one before it was that last.
    serial: AtomicU64,
    /// Lists that have it, until their queue is through with them; and those of them that are still recorded.
    held: AtomicU64,
    open: AtomicU64,
    /// The lasting slots that show something else here than in the plain heap, a bit for each.
    behind: Box<[AtomicU64]>,
    /// When it was the present one last (microseconds since the heaps were made).
    left: AtomicU64,
    /// It may become the present one. (Not while it is made behind the others' back: [`Views::one_more_heap`].)
    ready: AtomicBool,
}

impl Visible {
    fn new(device: &ID3D12Device, index: usize) -> Result<Visible, String> {
        Ok(Visible {
            heap: Heap::new(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, SLOTS, true)?,
            index,
            serial: AtomicU64::new(0),
            held: AtomicU64::new(0),
            open: AtomicU64::new(0),
            behind: (0..TITLE.div_ceil(64)).map(|_| AtomicU64::new(0)).collect(),
            left: AtomicU64::new(0),
            ready: AtomicBool::new(true),
        })
    }

    #[inline]
    pub(in crate::render) fn card(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        self.heap.card(slot)
    }

    /// Whether something came for a lasting slot that lists with this heap do not find there.
    #[inline]
    pub(in crate::render) fn is_behind(&self, slot: u32) -> bool {
        self.behind[slot as usize / 64].load(Relaxed) >> (slot % 64) & 1 != 0
    }
}

/// A list's hold on its heap: from its beginning until its queue is through with it, or it is let go of unsent.
pub(in crate::render) struct Bound {
    heap: Arc<Visible>,
    /// Another number for every heap that was ever the present one.
    pub(in crate::render) serial: u64,
    recorded: bool,
}

impl Bound {
    /// Nothing more is recorded into the list.
    pub(in crate::render) fn is_recorded(&mut self) {
        if !std::mem::replace(&mut self.recorded, true) {
            self.heap.open.fetch_sub(1, Release);
        }
    }

    pub(in crate::render) fn heap(&self) -> &Arc<Visible> {
        &self.heap
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        self.is_recorded();
        self.heap.held.fetch_sub(1, Release);
    }
}

/// Since when no heap was free, and how many frames asked.
#[derive(Default)]
struct Waits(Option<(Instant, u64)>);

/// See the module.
pub(super) struct Heaps {
    /// From the first on as many as there are. (One more is put there by whoever has [`Self::present`] to write.)
    all: [OnceLock<Arc<Visible>>; HEAPS],
    /// The third is missed; and the card had no memory for it.
    missed: AtomicBool,
    refused: AtomicBool,
    /// The present one's place among them. Whoever writes a lasting view has this to read, for that one view; it is changed when a heap is up to date.
    present: RwLock<usize>,
    /// Something came that the present one does not show.
    wanted: AtomicBool,
    /// How many writes behind the lists' backs began (the upper half) and how many of them are done.
    coming: AtomicU64,
    /// The heap of each block of the ring.
    owners: Box<[AtomicU8]>,
    at_once: bool,
    began: Instant,
    waits: Mutex<Waits>,
    turns: AtomicU64,
    put_off: AtomicU64,
    most_put_off: AtomicU64,
    longest: AtomicU64,
    /// Slots that were copied to bring heaps up to date, in how many calls, the most at once; and the microseconds all of that took, and the longest.
    copied: AtomicU64,
    calls: AtomicU64,
    most: AtomicU64,
    took: AtomicU64,
    took_most: AtomicU64,
}

impl Heaps {
    pub(super) fn new(device: &ID3D12Device) -> Result<Heaps, String> {
        if at_once() {
            tracing::info!("PC renderer: LEONIDA_NATIVE_RENDER_VIEWS_AT_ONCE=1: one heap of views, written over as textures come");
            return Heaps::of(device, 1);
        }
        // (Tests have all three, whatever card they run on.)
        let count = if cfg!(test) { HEAPS } else { from_the_start(std::env::var("LEONIDA_NATIVE_RENDER_VIEW_HEAPS").ok().as_deref(), card::small()) };
        if count < HEAPS {
            tracing::info!("PC renderer: {count} heaps of views, and one more when it is missed: each takes 30 MiB of the card (LEONIDA_NATIVE_RENDER_VIEW_HEAPS=3: all from the start)");
        }
        Heaps::of(device, count)
    }

    /// With `count` of them. One alone is written over at once.
    fn of(device: &ID3D12Device, count: usize) -> Result<Heaps, String> {
        let all = [const { OnceLock::new() }; HEAPS];
        for (index, place) in all.iter().enumerate().take(count) {
            let _ = place.set(Arc::new(Visible::new(device, index)?));
        }
        Ok(Heaps {
            all,
            missed: AtomicBool::new(false),
            refused: AtomicBool::new(false),
            present: RwLock::new(0),
            wanted: AtomicBool::new(false),
            coming: AtomicU64::new(0),
            owners: (0..BLOCKS).map(|_| AtomicU8::new(0)).collect(),
            at_once: count == 1,
            began: Instant::now(),
            waits: Mutex::default(),
            turns: AtomicU64::new(0),
            put_off: AtomicU64::new(0),
            most_put_off: AtomicU64::new(0),
            longest: AtomicU64::new(0),
            copied: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            most: AtomicU64::new(0),
            took: AtomicU64::new(0),
            took_most: AtomicU64::new(0),
        })
    }

    pub(super) fn all(&self) -> impl Iterator<Item = &Arc<Visible>> {
        self.all.iter().map_while(OnceLock::get)
    }

    #[inline]
    fn one(&self, index: usize) -> &Arc<Visible> {
        self.all[index].get().expect("a heap that is there")
    }

    pub(super) fn are_at_once(&self) -> bool {
        self.at_once
    }

    fn present(&self) -> RwLockReadGuard<'_, usize> {
        self.present.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn present_one(&self) -> Arc<Visible> {
        self.one(*self.present()).clone()
    }

    /// From which heap on (by [`Bound::serial`]) lists do not find any more what was just written over.
    pub(super) fn gone_from(&self, to: To) -> u64 {
        self.one(*self.present()).serial.load(Relaxed) + u64::from(to == To::Behind && !self.at_once)
    }

    /// The oldest heap a list has or may get. (One whose list does not end counts no longer than [`super::super::ends`] waits for such a list: it is never written
    /// then, but what it shows goes, like all else that list may read.)
    pub(super) fn oldest(&self) -> u64 {
        let present = self.present();
        let long_ago = (self.began.elapsed().saturating_sub(LONGEST)).as_micros() as u64;
        let used = |v: &&Arc<Visible>| v.index == *present || v.held.load(Acquire) != 0 && v.left.load(Relaxed) >= long_ago;
        self.all().filter(used).map(|v| v.serial.load(Relaxed)).min().unwrap_or(0)
    }

    pub(super) fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        if self.at_once {
            return "; one heap of views, written over at once".into();
        }
        format!(
            "; {} heaps of views, changed {} times ({} slots copied for that in {} calls, at most {} at once; {:.1} ms in all, the longest {:.2}), put off {} times because lists had the others \
             (at most {} frames in a row, {} ms)",
            self.all().count(),
            n(&self.turns),
            n(&self.copied),
            n(&self.calls),
            n(&self.most),
            n(&self.took) as f64 / 1000.0,
            n(&self.took_most) as f64 / 1000.0,
            n(&self.put_off),
            n(&self.most_put_off),
            n(&self.longest) / 1000,
        )
    }
}

impl Views {
    /// The heap of a list that begins now, which is the list's until [`Bound`] is dropped. (The list is among those that were begun by then:
    /// [`super::super::recorder::Lists::still`] lets none begin.)
    pub(in crate::render) fn bind(&self, list: &ID3D12GraphicsCommandList7) -> Bound {
        let bound = {
            // (No heap is changed meanwhile: what is free stays so, and what is not is seen to be.)
            let present = self.heaps.present();
            let heap = self.heaps.one(*present).clone();
            heap.held.fetch_add(1, Relaxed);
            heap.open.fetch_add(1, Relaxed);
            Bound { serial: heap.serial.load(Relaxed), heap, recorded: false }
        };
        self.set_heaps(list, &bound.heap);
        bound
    }

    /// The heaps every list of ours has: again, where somebody else may have set his.
    pub(in crate::render) fn set_heaps(&self, list: &ID3D12GraphicsCommandList7, heap: &Visible) {
        // SAFETY: an open list; whoever records it holds the one heap ([`Bound`]), and the other stays as long as we do.
        unsafe { list.SetDescriptorHeaps(&[Some(heap.heap.heap.clone()), Some(self.samplers.heap.clone())]) };
    }

    /// A block of the ring for lists with this heap ([`Blocks::free`]).
    pub(in crate::render) fn block(&self, heap: &Visible, through: &dyn Fn(Instant) -> bool) -> Option<u64> {
        let block = self.blocks.free(through)?;
        self.heaps.owners[block as usize].store(heap.index as u8, Relaxed);
        Some(block)
    }

    /// A block that is never any list's, for one recorder: where it writes views for a call that is left out.
    pub(in crate::render) fn spare(&self) -> u64 {
        BLOCKS - SPARES + self.spares.fetch_add(1, Relaxed) % SPARES
    }

    /// The heap a slot of the ring is in.
    #[inline]
    pub(super) fn ring_heap(&self, slot: u32) -> &Heap {
        &self.heaps.one(usize::from(self.heaps.owners[((slot - RING) / BLOCK) as usize].load(Relaxed))).heap
    }

    /// Has a view written by `create`. (Whoever writes a lasting slot has [`Places::making`] of it.) The heaps it is still to go into, a bit for each: none but for [`To::Late`]
    /// ([`Self::pay`]).
    #[inline]
    pub(super) fn put(&self, slot: u32, to: To, create: impl Fn(D3D12_CPU_DESCRIPTOR_HANDLE)) -> u8 {
        if slot >= RING {
            if to != To::Plain {
                create(self.ring_heap(slot).at(slot));
            }
            if to != To::Seen {
                create(self.plain.at(slot));
            }
            return 0;
        }
        debug_assert!(slot < TITLE, "slot {slot} is the same in all heaps, from the start");
        let h = &self.heaps;
        let behind = to == To::Behind && !h.at_once;
        if behind {
            h.coming.fetch_add(1 << 32, AcqRel);
        }
        let (late, given) = (to == To::Late, !behind && self.slots[slot as usize].ready.load(Acquire) == GIVEN);
        let mut owed = 0;
        {
            let present = h.present();
            create(self.plain.at(slot));
            let (word, bit) = (slot as usize / 64, 1u64 << (slot % 64));
            for v in h.all() {
                let at_once = !behind && (v.index == *present || v.open.load(Acquire) != 0);
                if late {
                    owed |= u8::from(at_once || given && v.held.load(Acquire) != 0) << v.index;
                    v.behind[word].fetch_or(bit, AcqRel);
                } else if at_once {
                    self.copy_into(&v.heap, slot, slot, 1);
                    if v.behind[word].load(Relaxed) & bit != 0 {
                        v.behind[word].fetch_and(!bit, AcqRel);
                    }
                } else {
                    if given && v.held.load(Acquire) != 0 {
                        self.copy_into(&v.heap, slot, slot, 1);
                    }
                    // (Always, though it may be marked: who brings that heap up to date may have taken the mark just now, with the view from before.)
                    v.behind[word].fetch_or(bit, AcqRel);
                }
            }
            if behind || late && !h.at_once {
                h.wanted.store(true, Relaxed);
            }
        }
        if behind {
            h.coming.fetch_add(1, AcqRel);
        }
        owed
    }

    /// A view that was written [`To::Late`] goes into the heaps it is owed to, but for those that were brought up to date meanwhile. (Whoever calls this has [`Places::making`] of the
    /// slot.)
    pub(super) fn pay(&self, slot: u32, owed: u8) {
        let (word, bit) = (slot as usize / 64, 1u64 << (slot % 64));
        for v in self.heaps.all().filter(|v| owed >> v.index & 1 != 0) {
            if v.behind[word].load(Relaxed) & bit != 0 {
                self.copy_into(&v.heap, slot, slot, 1);
                v.behind[word].fetch_and(!bit, AcqRel);
            }
        }
    }

    #[inline]
    pub(super) fn copy_into(&self, heap: &Heap, to: u32, from: u32, count: u32) {
        // SAFETY: slots of our own heaps, the source the plain one.
        unsafe { self.device.CopyDescriptorsSimple(count, heap.at(to), self.plain.at(from), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) };
    }

    /// How far the writes behind the lists' backs are, for [`Self::came_meanwhile`].
    #[inline]
    pub(super) fn coming_now(&self) -> u64 {
        self.heaps.coming.load(Acquire)
    }

    /// Whether a view may have been written behind the lists' backs since [`Self::coming_now`] said `then`: what was copied meanwhile may be half of it.
    #[inline]
    pub(super) fn came_meanwhile(&self, then: u64) -> bool {
        fence(Acquire);
        (then >> 32) as u32 != then as u32 || self.heaps.coming.load(Relaxed) != then
    }

    /// Copies what lasting slot `slot` shows by now to `to`, a slot of the ring of `heap`, whose own does not have it yet: its turn ([`Self::turn_of`]). `None`: it has.
    pub(in crate::render) fn copy_of(&self, to: u32, slot: u32, heap: &Visible) -> Option<u64> {
        let _making = self.places.making(slot);
        if !heap.is_behind(slot) {
            return None;
        }
        self.copy_into(&heap.heap, to, slot, 1);
        // (Runs are copied from the plain heap.)
        self.copy_into(&self.plain, to, slot, 1);
        let s = &self.slots[slot as usize];
        self.says(to, s.va.load(Relaxed), 0, 4 * u32::from(s.shift.load(Relaxed)), s.stride.load(Relaxed));
        Some(self.turn_of(slot))
    }

    /// The engine ended a frame: if something came that lists do not find in the present heap, the next ones get one that nobody has, with all of it. If lists have
    /// all the others, they go on with this one, and nothing waits.
    pub(crate) fn turn_heaps(&self) {
        let h = &self.heaps;
        if !h.wanted.load(Relaxed) {
            return;
        }
        let mut waits = h.waits.lock().unwrap_or_else(|e| e.into_inner());
        let (present, count) = (*h.present(), h.all().count());
        // (The oldest first. Nobody gets one that is not the present one, so one that is free stays so.)
        let Some(free) = (1..count).map(|n| h.one((present + n) % count)).find(|v| v.ready.load(Acquire) && v.held.load(Acquire) == 0) else {
            let (since, frames) = waits.0.get_or_insert((Instant::now(), 0));
            if count < HEAPS && since.elapsed() >= LATE && !h.refused.load(Relaxed) {
                h.missed.store(true, Relaxed);
            }
            *frames += 1;
            h.put_off.fetch_add(1, Relaxed);
            h.most_put_off.fetch_max(*frames, Relaxed);
            h.longest.fetch_max(since.elapsed().as_micros() as u64, Relaxed);
            return;
        };
        if let Some((since, _)) = waits.0.take() {
            h.longest.fetch_max(since.elapsed().as_micros() as u64, Relaxed);
        }
        self.becomes_present(free, false);
    }

    /// The present heap shows what came at once: only while no list has one. `false`: one has.
    pub(super) fn bring_up_to_date(&self) -> bool {
        let h = &self.heaps;
        let _turning = h.waits.lock().unwrap_or_else(|e| e.into_inner());
        if h.all().any(|v| v.held.load(Acquire) != 0) {
            return false;
        }
        self.becomes_present(&h.present_one(), true);
        true
    }

    /// Makes the third heap if it is missed. Takes some milliseconds: for a thread nobody waits for.
    pub(in crate::render) fn one_more_heap(&self) {
        let h = &self.heaps;
        if !h.missed.swap(false, Relaxed) {
            return;
        }
        let Some(place) = h.all.iter().position(|one| one.get().is_none()) else { return };
        let began = Instant::now();
        match self.make_heap(place) {
            Ok(new) => {
                {
                    // (Who writes a view does it before this and is in the plain heap by now, or behind it and marks it here.)
                    let _nobody_writes = h.present.write().unwrap_or_else(|e| e.into_inner());
                    let _ = h.all[place].set(new.clone());
                }
                // Every lasting slot is marked: that is what it shows then, and what comes meanwhile is marked again for its turn.
                self.catch_up(&new);
                new.ready.store(true, Release);
                tracing::info!("PC renderer: a list stays open and has one of {place} heaps of views: there is one more now, after {:.1} ms", began.elapsed().as_secs_f64() * 1e3);
            }
            Err(why) => {
                h.refused.store(true, Relaxed);
                tracing::warn!(why, "PC renderer: no heap of views more: textures that come wait until the list that has one ends");
            }
        }
    }

    /// One that shows nothing, but what is the same in all; with all lasting slots marked.
    fn make_heap(&self, index: usize) -> Result<Arc<Visible>, String> {
        /// Views of nothing that are copied at a time.
        const MANY: u32 = 4096;
        let mut new = Visible::new(&self.device, index)?;
        new.ready = AtomicBool::new(false);
        new.behind.iter().for_each(|word| word.store(u64::MAX, Relaxed));
        // (The ring of the plain heap shows what draws had. Programs read slots by wrong numbers, so here it is nothing until a list with this heap writes some.)
        let nothing = Heap::new(&self.device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, MANY, false)?;
        // SAFETY: views of nothing in a heap of our own; copies between slots of our own heaps, which nobody else has yet.
        unsafe {
            (0..MANY).for_each(|slot| self.device.CreateShaderResourceView(None, Some(&null_view(4)), nothing.at(slot)));
            let mut at = 0;
            while at < SLOTS {
                let count = MANY.min(SLOTS - at);
                self.device.CopyDescriptorsSimple(count, new.heap.at(at), nothing.at(0), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
                at += count;
            }
        }
        self.copy_into(&new.heap, TITLE, TITLE, RING - TITLE);
        Ok(Arc::new(new))
    }

    /// `alone`: it is the present one already, so nobody may write or get it meanwhile.
    fn becomes_present(&self, to: &Visible, alone: bool) {
        let h = &self.heaps;
        let began = Instant::now();
        let mut copied = 0;
        // Nearly all of it while others go on: lists begin, and views are written. What is written meanwhile is marked behind that, and copied again.
        for _ in 0..if alone { 0 } else { 4 } {
            let now = self.catch_up(to);
            copied += now;
            if now < FEW {
                break;
            }
        }
        {
            let mut present = h.present.write().unwrap_or_else(|e| e.into_inner());
            copied += self.catch_up(to);
            let before = h.one(*present);
            before.left.store(h.began.elapsed().as_micros() as u64, Relaxed);
            to.serial.store(before.serial.load(Relaxed) + 1, Relaxed);
            *present = to.index;
            h.wanted.store(false, Relaxed);
        }
        let took = began.elapsed().as_micros() as u64;
        h.turns.fetch_add(1, Relaxed);
        h.copied.fetch_add(copied.into(), Relaxed);
        h.most.fetch_max(copied.into(), Relaxed);
        h.took.fetch_add(took, Relaxed);
        h.took_most.fetch_max(took, Relaxed);
    }

    /// Copies what is marked into a heap, neighbours in one call: how many slots.
    fn catch_up(&self, to: &Visible) -> u32 {
        let (mut from, mut count, mut all, mut calls) = (0, 0, 0, 0);
        for (i, word) in to.behind.iter().enumerate() {
            if word.load(Relaxed) == 0 {
                continue;
            }
            let mut bits = word.swap(0, AcqRel);
            while bits != 0 {
                let first = bits.trailing_zeros();
                let run = (bits >> first).trailing_ones();
                bits &= !(u64::MAX >> (64 - run) << first);
                let slot = i as u32 * 64 + first;
                if count != 0 && from + count == slot {
                    count += run;
                    continue;
                }
                if count != 0 {
                    self.copy_into(&to.heap, from, from, count);
                    (all, calls) = (all + count, calls + 1);
                }
                (from, count) = (slot, run);
            }
        }
        if count != 0 {
            self.copy_into(&to.heap, from, from, count);
            (all, calls) = (all + count, calls + 1);
        }
        self.heaps.calls.fetch_add(calls, Relaxed);
        all
    }
}

#[cfg(test)]
impl Visible {
    pub(in crate::render) fn serial(&self) -> u64 {
        self.serial.load(Relaxed)
    }
}

#[cfg(test)]
pub(in crate::render) mod tests {
    use super::super::super::space::Space;
    use super::super::super::testgpu::Gpu;
    use super::*;

    pub(in crate::render) fn views(device: &ID3D12Device) -> Arc<Views> {
        views_in(device, Heaps::of(device, HEAPS).expect("heaps"))
    }

    fn views_in(device: &ID3D12Device, heaps: Heaps) -> Arc<Views> {
        let space = Arc::new(Space::new(device).expect("space"));
        let textures = Arc::new(Textures::new(device).expect("textures"));
        let tables = Arc::new(Mapped::new(device, WORDS + 65536).expect("tables"));
        Views::new_with(device, space, textures, tables, Files::new(device).expect("the books"), false, heaps).expect("views")
    }

    /// Something comes for a slot, and the engine ends a frame: the number of the heap lists get then.
    pub(in crate::render) fn comes(v: &Views, slot: u32) -> u64 {
        v.null_to(slot, 4, To::Behind);
        v.turn_heaps();
        v.present().serial()
    }

    /// What each slot's first four bytes are for a program that reads it as raw bytes, in one heap.
    fn words(gpu: &Gpu, v: &Views, heap: &Visible, slots: &[u32]) -> Option<Vec<u32>> {
        read(gpu, v, heap, slots, "ByteAddressBuffer of = ResourceDescriptorHeap[slot]; o.Store(to, of.Load(0));")
    }

    /// Five where a slot shows nothing.
    const FLAT: &str = "Texture2D<float4> of = ResourceDescriptorHeap[slot]; o.Store(to, 5 + asuint(of.Load(int3(0, 0, 0)).x));";

    fn read(gpu: &Gpu, v: &Views, heap: &Visible, slots: &[u32], how: &str) -> Option<Vec<u32>> {
        const SIGNATURE: &str = "RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), RootConstants(num32BitConstants=2, b0), UAV(u0)";
        let program = format!(
            "cbuffer Of : register(b0) {{ uint slot; uint to; }}; RWByteAddressBuffer o : register(u0); [RootSignature(\"{SIGNATURE}\")] [numthreads(1, 1, 1)] void main() {{ {how} }}"
        );
        let code = super::super::super::pipelines::tests::compiled("cs_6_6", &program)?;
        let out = 20u64 << 30;
        v.space.hold(out, 65536).expect("held");
        // SAFETY: a program of ours with its own signature; heaps, views and memory that live until the list has run.
        unsafe {
            let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, &code).expect("a signature");
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let state: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).expect("a pipeline");
            gpu.run(|l| {
                v.set_heaps(l, heap);
                l.SetComputeRootSignature(&signature);
                l.SetPipelineState(&state);
                l.SetComputeRootUnorderedAccessView(1, v.space.va(out));
                for (i, &slot) in slots.iter().enumerate() {
                    l.SetComputeRoot32BitConstants(0, 2, [slot, 4 * i as u32].as_ptr().cast(), 0);
                    l.Dispatch(1, 1, 1);
                }
            });
        }
        let (buffer, at) = v.space.place(out).expect("memory");
        Some(gpu.read_buffer(buffer, at, 4 * slots.len() as u64).as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect())
    }

    /// A texture with nothing in it.
    fn flat(device: &ID3D12Device) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 4,
            Height: 4,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let mut r: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        // SAFETY: a plain creation.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r) }.expect("a texture");
        r.expect("a texture")
    }

    fn bound(gpu: &Gpu, v: &Views) -> Bound {
        let mut bound = None;
        gpu.run(|l| bound = Some(v.bind(l)));
        bound.expect("a list")
    }

    /// Numbers in memory of the card's, and a raw view of the one at `n`.
    fn numbers(gpu: &Gpu, v: &Views) -> impl Fn(u32) -> BufferView + Sync {
        let address = (9u64 << 30) + 0x1_0000;
        v.space.hold(address, 65536).expect("held");
        let (window, at) = v.space.place_of_any(address).expect("a window");
        gpu.write_buffer(window, at, &(0..4096u32).flat_map(|n| (1000 + n).to_le_bytes()).collect::<Vec<_>>());
        move |n| BufferView { unordered: false, form: Form::Raw, address: address + 16 * u64::from(n), count: 4, shift: 0, stride: 0 }
    }

    /// Programs read slots by wrong numbers: whichever heap they have, they find nothing where nobody has written.
    #[test]
    fn every_heap_shows_nothing_where_nothing_was_written() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views(&gpu.device);
        let slots = [0, TITLE - 1, NULL, RING, RING + 1, RING + BLOCK, (RING + SLOTS) / 2, SLOTS - BLOCK, SLOTS - 1];
        for heap in v.heaps.all() {
            let Some(read) = read(&gpu, &v, heap, &slots, FLAT) else { return };
            assert_eq!(read, [5; 9], "heap {}", heap.index);
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// A draw's view goes into the heap its list has, which need not be the present one; and so does nothing, where the card has no such view.
    #[test]
    fn a_draws_view_is_in_the_heap_of_its_list() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views(&gpu.device);
        let number = numbers(&gpu, &v);
        let list = bound(&gpu, &v);
        assert_eq!(comes(&v, 70), list.serial + 1);
        let other = bound(&gpu, &v);
        let [first, others] = [&list, &other].map(|b| Views::ring_slot(v.block(b.heap(), &|_| true).expect("room"), 0));
        assert!((0..3).all(|n| v.buffer_ring(first + n, &number(n), n == 2) && v.buffer_ring(others + n, &number(10 + n), false)));
        let all = |from: u32| [0, 1, 2].map(|n| from + n);
        let Some(read) = words(&gpu, &v, list.heap(), &all(first)) else { return };
        assert_eq!((read, words(&gpu, &v, other.heap(), &all(others)).unwrap()), (vec![1000, 1004, 1008], vec![1040, 1044, 1048]));
        // It begins between two texels.
        let refused = BufferView { form: Form::Typed { format: 42, texel: 4 }, address: number(0).address + 2, ..number(0) };
        assert!(!v.buffer_ring(first, &refused, false));
        // One that is refused only when it is to be copied leaves alone what programs may have by then.
        v.buffer_plain(first + 1, &refused);
        assert_eq!(words(&gpu, &v, list.heap(), &all(first)).unwrap(), [0, 1004, 1008]);
        v.copy_run(first + 8, &[first + 2, first + 1]);
        assert_eq!(words(&gpu, &v, list.heap(), &[first + 8, first + 9]).unwrap(), [1008, 0]);
        assert_eq!(words(&gpu, &v, other.heap(), &all(others)).unwrap(), [1040, 1044, 1048]);
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// A list that stays open while frames go by keeps its heap, and the others take turns. With all of them held nothing waits: what came does.
    #[test]
    fn frames_go_on_while_lists_have_heaps() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views(&gpu.device);
        let held = bound(&gpu, &v);
        for n in 1..=50 {
            let mut list = bound(&gpu, &v);
            list.is_recorded();
            assert_eq!(comes(&v, 70), held.serial + n);
        }
        assert!(!Arc::ptr_eq(&v.present(), held.heap()) && held.heap().is_behind(70) && !v.present().is_behind(70));
        // (Nothing came: nothing changes.)
        v.turn_heaps();
        assert_eq!(v.present().serial(), held.serial + 50);
        let second = bound(&gpu, &v);
        assert_eq!(comes(&v, 71), second.serial + 1);
        let third = bound(&gpu, &v);
        for slot in 72..75 {
            assert_eq!(comes(&v, slot), third.serial);
        }
        for list in [&held, &second, &third] {
            assert!((72..75).all(|slot| list.heap().is_behind(slot)));
        }
        assert_eq!([&v.heaps.put_off, &v.heaps.most_put_off].map(|n| n.load(Relaxed)), [3, 3]);
        assert!(v.heaps.line().contains("put off 3 times because lists had the others (at most 3 frames in a row"), "{}", v.heaps.line());
        // What a list may still read goes when it is through, and what was shown after it began no sooner.
        assert_eq!((v.heaps.oldest(), v.heaps.gone_from(To::Now), v.heaps.gone_from(To::Behind)), (held.serial, third.serial, third.serial + 1));
        drop(held);
        assert_eq!(v.heaps.oldest(), second.serial);
        v.turn_heaps();
        assert_eq!(v.present().serial(), third.serial + 1);
        assert!((70..75).all(|slot| !v.present().is_behind(slot)));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// An entry of a ready table borrows a place's view. That place is written anew while a list is on its way with an older heap: by the entry's new word it finds
    /// what the entry showed all along.
    #[test]
    fn a_list_on_its_way_finds_the_view_a_borrower_was_given() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views(&gpu.device);
        let number = numbers(&gpu, &v);
        let memory = vec![0u64; 4 * 6000];
        let heap = memory.as_ptr() as u64;
        let device = Writer::new(v.clone(), (&raw const heap) as usize);
        let at = |slot: u32| heap + 32 * u64::from(slot);
        let lender = |n: u32| {
            let (mut desc, BufferView { address, .. }) = ([0u32; 16], number(0));
            (desc[0], desc[1], desc[2], desc[4], desc[6], desc[8]) = (39, 1, 0x1688, 4 * n, 16, 1);
            (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
            device.placed(at(100), false, &[1; 14], &desc);
            // SAFETY: a record in memory of this test's.
            unsafe { v.record(100, at(100)) };
        };
        lender(1);
        // SAFETY: as before.
        unsafe {
            std::ptr::copy_nonoverlapping(at(100) as *const Words, at(5000) as *mut Words, 1);
            v.entry(5000, at(5000));
        }
        assert_eq!(v.of(5000), 100);
        let mut list = bound(&gpu, &v);
        list.is_recorded();
        assert_eq!(comes(&v, 70), list.serial + 1);
        lender(2);
        assert_eq!((v.of(5000), v.counts.given.load(Relaxed)), (5000, 1));
        let Some(read) = words(&gpu, &v, list.heap(), &[5000, 100]) else { return };
        assert_eq!((read, words(&gpu, &v, &v.present(), &[5000, 100]).unwrap()), (vec![1004, 1004], vec![1004, 1008]));
        // And every heap has both, once its turn comes.
        drop(list);
        for _ in 0..HEAPS {
            comes(&v, 70);
            assert_eq!(words(&gpu, &v, &v.present(), &[5000, 100]).unwrap(), [1004, 1008]);
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Textures that go at once leave the present heap too, where something had come in their place.
    #[test]
    fn what_goes_at_once_is_in_no_heap_that_is_next() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views(&gpu.device);
        v.null_to(70, 4, To::Behind);
        let list = bound(&gpu, &v);
        assert!(!v.bring_up_to_date() && v.present().is_behind(70), "a list has it");
        drop(list);
        v.let_go_of(&HashSet::new());
        assert!(!v.present().is_behind(70) && Arc::ptr_eq(&v.present(), v.heaps.one(0)));
    }

    /// As it was, with the switch: one heap, written over at once.
    #[test]
    fn at_once_there_is_one_heap() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views_in(&gpu.device, Heaps::of(&gpu.device, 1).expect("a heap"));
        let list = bound(&gpu, &v);
        assert_eq!((comes(&v, 70), v.heaps.all().count(), list.heap().is_behind(70)), (0, 1, false));
        assert_eq!((v.heaps.gone_from(To::Behind), v.heaps.oldest()), (0, 0));
    }

    /// On a Mac, a texture that was made behind lists that were sent: what would go into a heap they may have is marked there, and goes in when its time has come. With one heap that is
    /// all that comes, too.
    #[test]
    fn a_view_of_new_memory_is_owed_to_heaps_that_lists_have() {
        let Some(gpu) = Gpu::get() else { return };
        let texture = flat(&gpu.device);
        for at_once in [false, true] {
            let v = views_in(&gpu.device, Heaps::of(&gpu.device, if at_once { 1 } else { 3 }).expect("heaps"));
            v.hold_new_memory_back();
            let shows = |slot, to, since| {
                let _making = v.places.making(slot);
                v.texture(slot, &texture, None, false, to, (since, Of::Ours, true));
            };
            let owed = |slot| v.late.lock().unwrap().get(&slot).map(|l| l.owed);
            let behind = |slot| v.heaps.all().map(|h| h.is_behind(slot)).collect::<Vec<_>>();
            // One list is still recorded with the heap from before, and the third heap is nobody's.
            let open = bound(&gpu, &v);
            comes(&v, 70);
            shows(71, To::Now, 0);
            shows(72, To::Now, 5);
            shows(73, To::Behind, 5);
            let (all, free) = if at_once { (vec![true], vec![false]) } else { (vec![true; 3], vec![false, false, true]) };
            assert_eq!([71, 72].map(behind), [free.clone(), all.clone()], "only what was there before is shown");
            assert_eq!([71, 72, 73].map(owed), if at_once { [None, Some(1), Some(1)] } else { [None, Some(0b11), None] });
            // What comes for a place that waits is newer still, and waits with it.
            shows(72, To::Behind, 7);
            assert_eq!((behind(72), v.late.lock().unwrap()[&72].since), (all.clone(), 7));
            v.pay(72, owed(72).unwrap());
            assert_eq!(behind(72), free);
            // A heap that was brought up to date meanwhile has it, and is not written over.
            if !at_once {
                v.turn_heaps();
                shows(74, To::Now, 5);
                assert_eq!((v.present().index, owed(74)), (2, Some(0b101)));
                v.turn_heaps();
                assert_eq!((v.present().index, behind(74)), (1, vec![true, false, true]));
                v.pay(74, 0b101);
                assert_eq!(behind(74), [false; 3]);
            }
            drop(open);
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn a_card_with_little_memory_has_two_heaps_unless_it_is_said() {
        assert_eq!([None, Some(" 2 "), Some("3"), Some("7"), Some("")].map(|said| from_the_start(said, true)), [2, 2, 3, 2, 2]);
        assert_eq!([None, Some("2"), Some("3"), Some("1")].map(|said| from_the_start(said, false)), [3, 2, 3, 3]);
    }

    /// With two heaps what comes has to wait while lists have both, and no longer. While one list stays open a third is made, and it shows what the others do.
    #[test]
    fn with_two_heaps_a_third_is_made_when_a_list_stays_open() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views_in(&gpu.device, Heaps::of(&gpu.device, 2).expect("two heaps"));
        let number = numbers(&gpu, &v);
        let count = || v.heaps.all().count();
        assert!(v.buffer_to(69, &number(3), To::Now));
        // A frame behind: every other one waits.
        let list = bound(&gpu, &v);
        assert_eq!(comes(&v, 70), list.serial + 1);
        let next = bound(&gpu, &v);
        assert_eq!(comes(&v, 71), next.serial);
        drop(list);
        v.turn_heaps();
        assert_eq!((v.present().serial(), count()), (next.serial + 1, 2));
        v.one_more_heap();
        assert_eq!(count(), 2, "nobody missed it");
        // `next` stays open, as behind a loading screen.
        let second = bound(&gpu, &v);
        assert!(v.buffer_to(72, &number(5), To::Behind));
        v.turn_heaps();
        std::thread::sleep(LATE);
        v.turn_heaps();
        assert_eq!(v.present().serial(), second.serial);
        // (A draw wrote into the ring: of that the new heap knows nothing.)
        let drawn = Views::ring_slot(v.block(second.heap(), &|_| true).expect("room"), 0);
        assert!(v.buffer_ring(drawn, &number(9), false));
        v.one_more_heap();
        assert_eq!(count(), 3);
        assert!(v.buffer_to(73, &number(6), To::Behind));
        v.turn_heaps();
        assert_eq!(v.present().serial(), second.serial + 1);
        let third = bound(&gpu, &v);
        assert!(third.heap().index == 2 && !third.heap().is_behind(72) && !third.heap().is_behind(73));
        let own = Views::ring_slot(v.block(third.heap(), &|_| true).expect("room"), 0);
        assert!(v.buffer_ring(own, &number(7), false));
        let Some(shown) = words(&gpu, &v, third.heap(), &[69, 72, 73, own]) else { return };
        assert_eq!((shown, read(&gpu, &v, third.heap(), &[drawn, 1000, TITLE - 1, NULL, SLOTS - 1], FLAT).unwrap()), (vec![1012, 1020, 1024, 1028], vec![5; 5]));
        // Frames go on with two of them while `next` has its own.
        drop((second, third));
        for n in 1..=10 {
            let mut list = bound(&gpu, &v);
            list.is_recorded();
            assert_eq!((comes(&v, 70), count()), (next.serial + 2 + n, 3));
        }
        v.one_more_heap();
        assert_eq!((count(), gpu.complaints()), (3, Vec::<String>::new()));
    }

    /// Threads write views, now this way, now that, while heaps change and lists come and go: no write is lost on its way to a heap. One of them comes late.
    #[test]
    fn no_view_is_lost_between_heaps() {
        const SLOTS: u32 = 200;
        let Some(gpu) = Gpu::get() else { return };
        let v = views_in(&gpu.device, Heaps::of(&gpu.device, 2).expect("two heaps"));
        let number = numbers(&gpu, &v);
        let busy = AtomicU64::new(3);
        let all: Vec<u32> = (0..SLOTS).map(|n| 1000 + 7 * n).collect();
        let last: Vec<AtomicU32> = all.iter().map(|_| AtomicU32::new(0)).collect();
        std::thread::scope(|s| {
            for t in 0..3u32 {
                let (v, number, all, last, busy) = (&v, &number, &all, &last, &busy);
                s.spawn(move || {
                    // (And on, until the heaps have changed often enough: making the third one takes a while, and more on a busy card.)
                    for n in (0..5_000_000u32).take_while(|&n| n < 20_000 || v.heaps.turns.load(Relaxed) < 8) {
                        let i = n.wrapping_mul(2_654_435_761).wrapping_add(t * 77) as usize % all.len();
                        let _making = v.places.making(all[i]);
                        let of = (n + t) % 1000;
                        assert!(v.buffer_to(all[i], &number(of), if n % 3 == 0 { To::Now } else { To::Behind }));
                        last[i].store(1000 + 4 * of, Relaxed);
                    }
                    busy.fetch_sub(1, Relaxed);
                });
            }
            let mut lists = VecDeque::new();
            while busy.load(Relaxed) != 0 {
                lists.push_back(bound(&gpu, &v));
                lists.back_mut().expect("just put there").is_recorded();
                if lists.len() > 2 {
                    lists.pop_front();
                }
                v.turn_heaps();
                if v.heaps.turns.load(Relaxed) == 2 {
                    v.heaps.missed.store(true, Relaxed);
                    v.one_more_heap();
                }
            }
        });
        assert_eq!(v.heaps.all().count(), 3);
        assert!(v.heaps.turns.load(Relaxed) > 3, "{}", v.heaps.line());
        let want: Vec<u32> = last.iter().map(|n| n.load(Relaxed)).collect();
        for _ in 0..HEAPS {
            comes(&v, 70);
            let Some(read) = words(&gpu, &v, &v.present(), &all) else { return };
            assert_eq!(read, want);
        }
        println!("{}", v.heaps.line());
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// What it costs to write a lasting view, and to bring a heap up to date after a frame of play.
    #[test]
    #[ignore = "a measurement"]
    fn what_a_change_of_heaps_costs() {
        let Some(gpu) = Gpu::get() else { return };
        let v = views(&gpu.device);
        let number = numbers(&gpu, &v);
        for frame in 0..200u32 {
            let began = Instant::now();
            (0..1300).for_each(|n| _ = v.buffer(10_000 + (n / 8 * 97 + n % 8 + frame * 1300) % 300_000, &number(n % 1000)));
            let wrote = began.elapsed();
            let began = Instant::now();
            comes(&v, 70);
            if frame % 50 == 49 {
                eprintln!("1300 views written in {wrote:?}, the heap changed in {:?}", began.elapsed());
            }
        }
        eprintln!("{}", v.heaps.line());
    }
}
