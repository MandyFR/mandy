//! The title's own memory, opened for the card portion by portion, where [`pieces::later`] says so: with one of AMD's cards under Linux.
//!
//! Elsewhere a piece of it is one heap that was opened when the piece was new, and what the card was never shown of it is put away. Under Wine nothing of
//! this kind can be put away (`Evict` is for the card's own memory there), and Linux's driver for these cards looks through every page that is open each
//! time a list goes out. With all of the title's memory open that was most of a frame, in the menus too.
//!
//! So a block of it is a reserved buffer there, as long as the block, and portions of it are opened as somebody asks for bytes in them. What nobody has
//! asked for in a while is closed again. A portion's address on the card is the same whether it is open or not, and where it is not the card reads noughts.
//! Whoever asks each time ([`Space::backed`], [`Space::show`], [`Space::known_bytes`]) finds it open; what asks once and shows it for long says so
//! ([`Space::pin`]).
//!
//! Memory that is no piece goes back to the system when the title lets go of it. From the moment pages of something that is open are gone, that driver
//! refuses every list, whatever is in it. So such memory is lent for as long as it is open ([`pieces::lend`]).
//!
//! Windows does none of this, and could not: it lays no memory that was opened by its address into reserved buffers. (origin: NOTICE.md)
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Memory::*;
use windows::core::Interface;

use super::super::asked;
use super::super::mapper::Row;
use super::super::ours::{self, Kind};
use super::super::slow::{self, On};
use super::{BLOCK, Backing, GRANULE, LOOSE, NAMED, Shown, Space, buffer_desc};
use crate::d3d::err;
use crate::system::pieces;

/// What stands behind a buffer over a block of the title's memory.
pub(super) enum Behind {
    /// All of the block, in one heap.
    Whole(ID3D12Heap),
    /// What somebody uses of it, each portion a heap of its own ([`Backing::open`]).
    Portions(Box<[Portion]>),
}

/// It is open from when somebody asks for bytes in it until nobody has for a while ([`Space::close_unused`]).
#[derive(Default)]
pub(super) struct Portion {
    open: AtomicBool,
    /// The last frame somebody asked in. (Written before `open` is read, and by whoever closes the other way round: one of them sees the other.)
    used: AtomicU64,
    /// How many views that outlast a list show some of it ([`Space::pin`]).
    views: AtomicU32,
    /// How often it was closed: each time it stays open for longer.
    closed: AtomicU32,
    /// It could not be opened: nobody tries before this frame.
    again: AtomicU64,
}

/// How much of a piece is opened at a time. (Portions begin on multiples of it.)
const PORTION: u64 = 512 << 10;

/// The same of a block that is no piece (`lent`): its pages came one by one, for whoever was there before, and some may be gone. Linux keeps what came at
/// different times as several mappings, and what lies in two of them cannot be opened as one. A granule is always of one.
const fn portion_size(lent: bool) -> u64 {
    if lent { GRANULE } else { PORTION }
}

/// After how many frames without use a portion is closed, how often that is looked at, and how many go at once. (Lists are through long before. Taking
/// memory away holds the card up, so it is done seldom, and for many together.)
const UNUSED: u64 = 300;
const LOOKED_AT: u64 = 60;
const AT_ONCE: usize = 64;
/// How often the time without use doubles at the most.
const DOUBLED: u32 = 4;
/// After how many frames opening is tried again where it did not work.
const RETRY: u64 = 60;
/// How much is taken to be read behind an address that comes without a length.
const AHEAD: u64 = 4 << 20;

/// The portions that the bytes from `at` to `end` of a block from `from` to `to` lie in: their numbers in the block, and where they begin and end.
fn portions_of(size: u64, [from, to]: [u64; 2], at: u64, end: u64) -> impl Iterator<Item = (usize, u64, u64)> {
    (at.max(from) / size..end.min(to).div_ceil(size)).map(move |n| ((n - from / size) as usize, (n * size).max(from), ((n + 1) * size).min(to)))
}

/// A heap over a portion, which goes when this does.
pub(super) struct Opened {
    heap: Option<ID3D12Heap>,
    /// Where it begins and ends if it is of no piece and may go again: it stays for as long as the heap is there ([`pieces::lend`]).
    lent: Option<[usize; 2]>,
}

impl Opened {
    /// Nothing yet, but if it is `lent` the memory stays from now on.
    fn new(from: u64, to: u64, lent: bool) -> Opened {
        let lent = lent.then_some([from as usize, to as usize]);
        if let Some(lent) = lent {
            pieces::lend(lent);
        }
        Opened { heap: None, lent }
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        // (The heap first.)
        self.heap = None;
        if let Some(lent) = self.lent {
            pieces::returned(lent);
        }
    }
}

impl Shown {
    fn portions(&self) -> Option<&[Portion]> {
        match &self.memory {
            Behind::Whole(_) => None,
            Behind::Portions(portions) => Some(portions),
        }
    }

    fn portions_in(&self, at: u64, end: u64) -> impl Iterator<Item = (usize, u64, u64)> {
        portions_of(portion_size(self.lent), [self.from, self.to], at, end)
    }

    /// Where one of them begins and ends.
    fn portion_at(&self, i: usize) -> (u64, u64) {
        let size = portion_size(self.lent);
        let begin = (self.from / size + i as u64) * size;
        (begin.max(self.from), (begin + size).min(self.to))
    }

    /// All of these bytes are the block's and open, and stay so for whoever asks in frame `now`, for as long as a list lives.
    #[inline]
    pub(super) fn has(&self, now: u64, address: u64, len: u64) -> bool {
        address + len <= self.to
            && match &self.memory {
                Behind::Whole(_) => true,
                // (Of each of them, though one be closed: whoever opens that finds the others used.)
                Behind::Portions(portions) => self.portions_in(address, address + len.max(1)).fold(true, |all, (i, ..)| {
                    let p = &portions[i];
                    if p.used.load(SeqCst) < now {
                        p.used.store(now, SeqCst);
                    }
                    all & p.open.load(SeqCst)
                }),
            }
    }

    /// Whether what lies at an address is open and stays so for the lists of the next frames.
    pub(super) fn asked_lately(&self, address: u64, now: u64) -> bool {
        self.portions().is_none_or(|portions| {
            self.portions_in(address, address + 1).all(|(i, ..)| portions[i].open.load(SeqCst) && portions[i].used.load(SeqCst) + LOOKED_AT >= now)
        })
    }
}

impl Space {
    /// Bytes of the block `s` are the card's to read from now on, as long as a list lives: what of them was closed is open again. `false`: they are not all
    /// in it, or cannot be opened.
    #[inline]
    pub(super) fn stays_open(&self, s: &Shown, address: u64, len: u64) -> bool {
        match &s.memory {
            Behind::Whole(_) => address + len <= s.to,
            Behind::Portions(_) => address + len <= s.to && (s.has(self.frame.load(SeqCst), address, len) || self.opens_again(address, len)),
        }
    }

    #[cold]
    #[inline(never)]
    fn opens_again(&self, address: u64, len: u64) -> bool {
        let mut b = self.lock();
        match self.block_at(address) {
            Some(n) => self.open_portions(&mut b, n, address, address + len.max(1)).is_ok(),
            // (Until the lock was ours a buffer got memory of the card's there: the address is another by now.)
            None => {
                drop(b);
                self.backed(address, len)
            }
        }
    }

    /// The number of the block that stands for an address. (None for pages that come and go, which have numbers behind the blocks': [`super::lent`].)
    pub(super) fn block_at(&self, address: u64) -> Option<usize> {
        usize::from(self.shown_at(address / GRANULE) & BLOCK).checked_sub(1).filter(|&n| n < super::SHOWS)
    }

    /// An address lies in a block that is opened by portions: what is said of it holds for a while only.
    pub(super) fn in_portions(&self, address: u64) -> bool {
        self.shown(address).is_some_and(|s| s.portions().is_some())
    }

    /// [`Self::backed`] for one who has the lock.
    pub(super) fn backed_locked(&self, b: &mut Backing, address: u64, len: u64) -> bool {
        if Self::holds(address, len) && self.in_portions(address) {
            return self.begins_shown(b, address, address + len.max(1)) == Ok(true) && self.shown(address).is_some_and(|s| address + len <= s.to);
        }
        self.backed(address, len)
    }

    /// The bytes from `address` to `end` that lie in the block the first of them does are open. `Ok(false)`: that one is in none.
    pub(super) fn begins_shown(&self, b: &mut Backing, address: u64, end: u64) -> Result<bool, String> {
        match self.block_at(address) {
            Some(n) => self.open_portions(b, n, address, end).map(|()| true),
            None => Ok(false),
        }
    }

    /// The card may read more bytes than anybody asked for: what of them lies in the same block is open too.
    #[inline]
    pub(crate) fn also(&self, address: u64, len: u64) {
        if let Some(s) = self.shown(address) {
            self.stays_open(s, address, len.min(s.to - address));
        }
    }

    /// Something that kept these bytes open is gone. (Lists under way may still read them: they are used up to now.)
    pub(super) fn was_used(&self, address: u64, len: u64) {
        if let Some(s) = self.shown(address) {
            s.has(self.frame.load(SeqCst), address, len.min(s.to - address));
        }
    }

    /// The card is given an address without a length: what lies behind it is open too.
    pub(crate) fn ahead(&self, address: u64) {
        self.also(address, AHEAD);
    }

    /// Whether each granule these bytes touch has memory to go to. ([`Self::backed`] goes by the block the first byte lies in, which is right for an address.
    /// What goes granule by granule, as a copy does ([`Self::run`]), finds nothing where nobody has asked for one yet.)
    pub(crate) fn each_backed(&self, address: u64, len: u64) -> bool {
        self.backed(address, len) && Self::touched(address, len).all(|(g, _)| self.shown_at(g) != 0 || self.granule(g) != 0)
    }

    /// Opens the portions of block `n` with these bytes in them that are closed, if it is one that has any. (What cannot be opened reads as noughts, and the
    /// others are opened all the same.)
    pub(super) fn open_portions(&self, b: &mut Backing, n: usize, address: u64, end: u64) -> Result<(), String> {
        let Some(s) = self.shown[n].get() else { return Ok(()) };
        let Some(portions) = s.portions() else { return Ok(()) };
        let (now, began) = (self.frame.load(SeqCst), Instant::now());
        let (mut worked, mut some) = (Ok(()), false);
        for (i, from, to) in s.portions_in(address, end) {
            let p = &portions[i];
            p.used.fetch_max(now, SeqCst);
            if p.open.load(SeqCst) {
                continue;
            }
            if p.again.load(Relaxed) > now {
                worked = Err("memory that could not be opened in place just now".into());
                continue;
            }
            some = true;
            match self.opened(s, from, to) {
                Ok(opened) => {
                    self.lay_all(s, opened.heap.as_ref(), from, to);
                    b.open.insert((n, i), opened);
                    // (Whoever finds it open submits lists after this, and those wait for the mapping: [`Mapper::before`](super::Mapper::before).)
                    p.open.store(true, SeqCst);
                    self.counts.portions_opened.fetch_add(1, Relaxed);
                    self.counts.shown.fetch_add(to - from, Relaxed);
                }
                Err(why) => {
                    /// How many are told of.
                    const TOLD: u64 = 16;
                    p.again.store(now + RETRY, Relaxed);
                    if self.counts.portions_refused.fetch_add(1, Relaxed) < TOLD {
                        tracing::warn!(why, "space: {} bytes at {from:#x} cannot be opened in place, the card reads noughts there", to - from);
                    }
                    worked = Err(why);
                }
            }
        }
        if some {
            slow::spent(On::Mapping, began);
        }
        worked
    }

    fn opened(&self, s: &Shown, from: u64, to: u64) -> Result<Opened, String> {
        // (Lent before anybody looks whether it is there: from then on it does not go.)
        let mut opened = Opened::new(from, to, s.lent);
        if s.lent {
            Self::committed(from, to)?;
        }
        let device: ID3D12Device13 = self.device.cast().map_err(err("a device that opens memory in place"))?;
        let call = asked::begins(asked::What::Opened, "the title's memory", to - from);
        // SAFETY: committed memory of the title's that stays: a piece does, and so does what is lent.
        let heap: windows::core::Result<ID3D12Heap> = unsafe { device.OpenExistingHeapFromAddress1(from as *const _, (to - from) as usize) };
        drop(call);
        let heap = heap.map_err(err("opening memory in place"))?;
        ours::counted(Kind::Shown, &heap, to - from);
        opened.heap = Some(heap);
        Ok(opened)
    }

    /// Lays a heap over the title's memory from `from` to `to` into all buffers over the block that has it, or takes what lies there out of them.
    fn lay_all(&self, s: &Shown, heap: Option<&ID3D12Heap>, from: u64, to: u64) {
        self.lay(&s.resource, s.from, heap, from, to);
        for (buffer, begin) in s.later.iter().zip(1..).filter_map(|(cell, skip)| Some((cell.get()?, s.from + skip * GRANULE))) {
            self.lay(buffer, begin, heap, from, to);
        }
    }

    /// The same for one reserved buffer whose first byte is the one at `begin`, as far as it reaches there.
    fn lay(&self, buffer: &ID3D12Resource, begin: u64, heap: Option<&ID3D12Heap>, from: u64, to: u64) {
        // (On Windows the card is lost with the first of these: such a heap is shared by all cards, and does not go into reserved buffers there. Nobody
        // comes here on it but tests of the books.)
        if !crate::panels::on_wine() {
            return;
        }
        let first = from.max(begin);
        if first < to {
            let of_heap = heap.map_or(0, |_| ((first - from) / GRANULE) as u32);
            let row = Row { to: ((first - begin) / GRANULE) as u32, from: of_heap, tiles: ((to - first) / GRANULE) as u32 };
            self.mapper.map(buffer, heap, &[row]);
        }
    }

    /// A buffer that has no memory yet.
    fn reserved(&self, bytes: u64) -> Result<ID3D12Resource, String> {
        let mut resource: Option<ID3D12Resource> = None;
        let desc = buffer_desc(bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        // SAFETY: a plain creation.
        unsafe { self.device.CreateReservedResource(&desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource) }.map_err(err("a reserved buffer"))?;
        resource.ok_or("no reserved buffer".into())
    }

    /// A block of which nothing is open yet. `lent`: it is no piece.
    pub(super) fn by_portions(&self, from: u64, to: u64, lent: bool) -> Result<Shown, String> {
        let resource = self.reserved(to - from)?;
        // SAFETY: a plain query.
        let va = unsafe { resource.GetGPUVirtualAddress() };
        let portions = portions_of(portion_size(lent), [from, to], from, to).map(|_| Portion::default()).collect();
        let flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        Ok(Shown { resource, va, from, to, at: 0, later: Default::default(), memory: Behind::Portions(portions), opened: None, lent, flags })
    }

    /// Makes one of the buffers that begin later than such a block does ([`Shown::later`]), with what is open of it.
    pub(super) fn begins_later(&self, s: &Shown, which: usize) -> Option<()> {
        // (Under the lock, as all that opens some of it.)
        let b = self.lock();
        let cell = &s.later[which];
        if cell.get().is_none() {
            let begin = s.from + (which as u64 + 1) * GRANULE;
            let made = self.reserved(s.to - begin).ok()?;
            let block = self.shown.iter().position(|of| of.get().is_some_and(|of| std::ptr::eq(of, s)))?;
            for (i, from, to) in s.portions_in(s.from, s.to) {
                if let Some(opened) = b.open.get(&(block, i)) {
                    self.lay(&made, begin, opened.heap.as_ref(), from, to);
                }
            }
            let _ = cell.set(made);
        }
        Some(())
    }

    /// A view that outlasts the lists shows these bytes from now on: what of them is the title's own memory stays open until [`Self::unpin`] gets what this
    /// returns (0: nothing is).
    pub(crate) fn pin(&self, address: u64, len: u64) -> u64 {
        if !Self::holds(address, len) {
            return 0;
        }
        let Some(n) = self.block_at(address) else { return 0 };
        let Some((s, portions)) = self.shown[n].get().and_then(|s| Some((s, s.portions()?))) else { return 0 };
        let end = (address + len.max(1)).min(s.to);
        let (mut first, mut count) = (None, 0u64);
        for (i, ..) in s.portions_in(address, end) {
            portions[i].views.fetch_add(1, SeqCst);
            first.get_or_insert(i as u64);
            count += 1;
        }
        if !s.has(self.frame.load(SeqCst), address, end - address) {
            // (Whatever goes wrong is told of there, and tried again: [`Self::close_unused`].)
            let _ = self.open_portions(&mut self.lock(), n, address, end);
        }
        // (A block is no longer than 2^41 bytes, and there are 2^14 of them.)
        1 << 63 | (n as u64) << 48 | first.unwrap_or(0) << 24 | count
    }

    /// The view is gone. (Lists under way may still read it: its portions are used up to now.)
    pub(crate) fn unpin(&self, pin: u64) {
        let Some(portions) = self.shown[(pin >> 48 & 0x7fff) as usize].get().and_then(Shown::portions) else { return };
        let (first, count, now) = ((pin >> 24 & 0xff_ffff) as usize, (pin & 0xff_ffff) as usize, self.frame.load(SeqCst));
        for p in &portions[first..first + count] {
            p.used.fetch_max(now, SeqCst);
            p.views.fetch_sub(1, SeqCst);
        }
    }

    /// Whether something that does not ask anew each time needs a portion: a buffer that both use, or one of the card's that lies there with others.
    fn is_needed(&self, b: &Backing, n: usize, from: u64, to: u64) -> bool {
        (from / GRANULE..to.div_ceil(GRANULE)).any(|g| {
            let at = self.shown_at(g);
            usize::from(at & BLOCK) == n + 1 && (at & (LOOSE | NAMED) == 0 || b.held.contains_key(&g))
        })
    }

    /// Closes what nobody has used for a while: what is open costs with every list that goes out, so a game would be the slower the longer it runs. To be
    /// called at a frame's end, when the card is known to be through with the lists of the frames before the last few ([`super::super::ends`]).
    pub(crate) fn close_unused(&self) {
        let now = self.frame.load(SeqCst);
        if now % LOOKED_AT != 0 || !pieces::closes() {
            return;
        }
        let mut b = self.lock();
        if self.counts.portions_refused.load(Relaxed) != 0 {
            // (A view that lasts does not ask again for what could not be opened when it was written.)
            for (n, s) in self.shown.iter().enumerate().map_while(|(n, s)| Some((n, s.get()?))) {
                for (i, p) in s.portions().unwrap_or_default().iter().enumerate() {
                    if p.views.load(SeqCst) != 0 && !p.open.load(SeqCst) {
                        let (from, to) = s.portion_at(i);
                        let _ = self.open_portions(&mut b, n, from, to);
                    }
                }
            }
        }
        let mut going = Vec::new();
        for &(n, i) in b.open.keys() {
            let Some((s, portions)) = self.shown[n].get().and_then(|s| Some((s, s.portions()?))) else { continue };
            let p = &portions[i];
            let unused = || p.views.load(SeqCst) == 0 && p.used.load(SeqCst) + (UNUSED << p.closed.load(Relaxed).min(DOUBLED)) <= now;
            let (from, to) = s.portion_at(i);
            if !unused() || self.is_needed(&b, n, from, to) {
                continue;
            }
            // (Whoever asks from here on finds it closed and waits for the lock. Whoever asked just before has left word.)
            p.open.store(false, SeqCst);
            if !unused() {
                p.open.store(true, SeqCst);
                continue;
            }
            p.closed.fetch_add(1, Relaxed);
            self.lay_all(s, None, from, to);
            self.counts.shown.fetch_sub(to - from, Relaxed);
            going.push((n, i));
            if going.len() == AT_ONCE {
                break;
            }
        }
        if !going.is_empty() {
            self.counts.portions_closed.fetch_add(going.len() as u64, Relaxed);
            let after = self.mapper.sent();
            let heaps: Vec<_> = going.iter().filter_map(|at| b.open.remove(at)).collect();
            b.closed.extend(heaps.into_iter().map(|heap| (after, heap)));
        }
    }

    /// Heaps over portions that were closed, to which nothing leads any more. (To be let go outside the lock.)
    pub(super) fn closed(&self, b: &mut Backing) -> Vec<Opened> {
        if b.closed.is_empty() {
            return Vec::new();
        }
        let done = self.mapper.done();
        let count = b.closed.iter().take_while(|(sent, _)| *sent <= done).count();
        b.closed.drain(..count).map(|(_, heap)| heap).collect()
    }

    /// What is open although it is not all there any more, or not to be written: that driver refuses every list then. (For the log, when the card is lost.)
    pub(crate) fn not_there(&self) -> Vec<String> {
        // (Whoever has the lock may be waiting for the card, which does nothing any more.)
        let Ok(b) = self.backing.try_lock() else { return Vec::new() };
        let mut wrong = Vec::new();
        for &(n, i) in b.open.keys() {
            let Some((from, to)) = self.shown[n].get().map(|s| s.portion_at(i)) else { continue };
            let mut at = from;
            while at < to {
                let mut m = MEMORY_BASIC_INFORMATION::default();
                // SAFETY: a plain query into our own structure.
                if unsafe { VirtualQuery(Some(at as *const _), &mut m, size_of_val(&m)) } == 0 {
                    break;
                }
                if m.State != MEM_COMMIT || m.Protect & PAGE_READWRITE == PAGE_PROTECTION_FLAGS(0) {
                    wrong.push(format!("{at:#x} in {from:#x} to {to:#x}: state {:#x}, protection {:#x}", m.State.0, m.Protect.0));
                }
                at = m.BaseAddress as u64 + m.RegionSize as u64;
            }
        }
        wrong
    }

    /// What is open and for whom, for the log's line: nothing where no portion ever was.
    pub(super) fn open_for(&self, b: &Backing) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        if n(&c.portions_opened) + n(&c.portions_refused) == 0 {
            return String::new();
        }
        let now = self.frame.load(Relaxed);
        // Views that last, buffers, what was used lately, the rest; and how much of all that somebody asked for by the granule.
        let mut bytes = [0u64; 5];
        for &(n, i) in b.open.keys() {
            let Some((s, portions)) = self.shown[n].get().and_then(|s| Some((s, s.portions()?))) else { continue };
            let (from, to) = s.portion_at(i);
            let which = match &portions[i] {
                p if p.views.load(Relaxed) != 0 => 0,
                _ if self.is_needed(b, n, from, to) => 1,
                p if p.used.load(Relaxed) + LOOKED_AT > now => 2,
                _ => 3,
            };
            bytes[which] += to - from;
            bytes[4] += (from / GRANULE..to.div_ceil(GRANULE)).filter(|&g| usize::from(self.shown_at(g) & BLOCK) == n + 1).count() as u64 * GRANULE;
        }
        let [views, buffers, lately, rest, asked] = bytes.map(|n| n >> 20);
        format!(
            "; portions of the title's memory: {} opened, {} closed again, {} refused; open are {views} MiB for views that last, {buffers} for buffers, {lately} used \
             just now, {rest} not; {asked} MiB of them were asked for",
            n(&c.portions_opened),
            n(&c.portions_closed),
            n(&c.portions_refused)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::Wants;
    use super::*;
    use crate::panels::on_wine;
    use crate::render::testgpu::Gpu;
    use crate::system::memory;

    #[test]
    fn whole_portions_of_a_block_are_opened_and_nothing_beside_it() {
        // A block that begins and ends inside a portion.
        let (from, to) = (PORTION + GRANULE, 4 * PORTION + GRANULE);
        let of = |at, end| portions_of(PORTION, [from, to], at, end).collect::<Vec<_>>();
        assert_eq!(of(2 * PORTION + 5, 2 * PORTION + 6), [(1, 2 * PORTION, 3 * PORTION)]);
        assert_eq!(of(3 * PORTION - 1, 3 * PORTION + 1), [(1, 2 * PORTION, 3 * PORTION), (2, 3 * PORTION, 4 * PORTION)]);
        assert_eq!(of(2 * PORTION, 3 * PORTION), [(1, 2 * PORTION, 3 * PORTION)]);
        assert_eq!(of(from, from + 1), [(0, from, 2 * PORTION)]);
        assert_eq!(of(to - 1, to + PORTION), [(3, 4 * PORTION, to)]);
        // All of it, without a gap.
        let all = of(from, to);
        assert_eq!((all.len(), all[0].1, all[3].2), (4, from, to));
        assert!(all.windows(2).all(|w| w[0].2 == w[1].1 && w[0].0 + 1 == w[1].0));
    }

    /// A block that is opened by portions, whatever card and system the tests run on. (The books are the same everywhere. The card finds something there only
    /// under Wine: see [`Space::lay`].)
    fn in_portions(space: &Space, from: u64, to: u64, lent: bool) -> u64 {
        let shown = space.by_portions(from, to, lent).expect("a reserved buffer");
        let va = shown.va;
        let n = space.counts.shows.fetch_add(1, Relaxed) as usize;
        assert!(space.shown[n].set(shown).is_ok());
        va
    }

    fn is_open(space: &Space, block: usize, i: u64) -> bool {
        space.shown[block].get().and_then(Shown::portions).expect("portions")[i as usize].open.load(SeqCst)
    }

    fn frames(space: &Space, n: u64) {
        for _ in 0..n {
            space.frame();
            space.close_unused();
        }
    }

    #[test]
    fn what_nobody_uses_is_closed_and_comes_back_where_it_was() {
        let Some(gpu) = Gpu::get() else { return };
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let from = pieces::new(8 << 20, 2 << 20).expect("a piece") as u64;
        let space = Space::new(&gpu.device).expect("the space");
        let va = in_portions(&space, from, from + (8 << 20), false);
        let show = |address, len| space.show(address, len, Wants::Always("a test"));
        let (frames, open, at) = (|n| frames(&space, n), |i| is_open(&space, 0, i), |i: u64| from + i * PORTION);
        let first = |what: [u64; 4]| what.map(open);
        // Portion 0: used for a while. 1: a view lasts that shows it. 2: a buffer that both use. 3: its address is given away without a length.
        let bytes: Vec<u8> = (0..4 * PORTION).map(|n| (n * 7 % 251) as u8).collect();
        // SAFETY: a piece of this test's.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), from as *mut u8, bytes.len()) };
        assert!((0..4).all(|i| show(at(i) + 100, 5000) == Ok(true) && open(i)) && !open(4));
        assert_eq!(space.show(at(2) + 2 * GRANULE, 300, Wants::Buffer), Ok(true));
        let pin = space.pin(at(1) + 100, 5000);
        // What the card finds there, under Wine; `want`: by the place in the piece. (Noughts where it is closed.)
        let reads = |i: u64, want: &dyn Fn(usize) -> u8| {
            if !on_wine() {
                return;
            }
            let same = |skip: u64, got: Vec<u8>| got.iter().enumerate().all(|(n, &b)| b == want((i * PORTION + skip) as usize + n));
            let (buffer, place) = space.place(at(i) + 100).expect("a buffer");
            space.mapper.settle();
            assert!(same(100, gpu.read_buffer(buffer, place, 5000)), "portion {i}");
            // (Not on a multiple of 12: from a buffer that begins later than the block. The first portion is not in those from its beginning.)
            if i != 0 {
                let (buffer, place, _) = space.on_twelve(at(i) + 8, 4000).expect("a place for three floats");
                space.mapper.settle();
                assert!(same(8, gpu.read_buffer(buffer, place, 4000)), "portion {i}, by three floats");
            }
        };
        let as_written = |n: usize| bytes[n];
        (0..4).for_each(|i| reads(i, &as_written));
        // What is used stays, however long.
        for _ in 0..UNUSED {
            frames(2);
            assert!(space.backed(at(0) + 100, 5000));
        }
        assert_eq!(first([0, 1, 2, 3]), [true, true, true, false]);
        frames(UNUSED + LOOKED_AT);
        assert_eq!((first([0, 1, 2, 3]), space.counts.shown.load(Relaxed)), ([false, true, true, false], 2 * PORTION));
        // A closed one is still the title's memory, at the same address. In every buffer over it the card reads noughts.
        assert!(space.is_shown(at(0) + 100) && space.va(at(0)) == va);
        reads(3, &|_| 0);
        reads(1, &as_written);
        // It is back as soon as somebody asks, by each way to ask, with what the processor wrote meanwhile.
        // SAFETY: as above.
        unsafe { ((at(0) + 100) as *mut u8).write(!bytes[100]) };
        assert!(space.backed(at(0) + 100, 5000) && open(0) && space.va(at(0)) == va);
        reads(0, &|n| if n == 100 { !bytes[n] } else { bytes[n] });
        space.ahead(at(3) + 100);
        assert!(open(3));
        reads(3, &as_written);
        // Who was away once stays longer the next time.
        frames(UNUSED + LOOKED_AT);
        assert!(open(0) && open(3));
        frames(UNUSED);
        assert!(!open(0) && !open(3));
        assert_eq!((space.known_bytes(at(3) + 100, 64), open(3)), (Some((va + 3 * PORTION + 100, 0)), true));
        assert_eq!((show(at(0) + 100, 5000), open(0)), (Ok(true), true));
        frames(4 * UNUSED + LOOKED_AT);
        assert!(!open(0) && !open(3));
        let again = space.pin(at(0) + 100, 5000);
        assert!(open(0));
        // The view and the buffer are gone: so are the portions, after the same while.
        space.unpin(pin);
        space.no_longer(at(2) + 2 * GRANULE, 300);
        frames(UNUSED - LOOKED_AT);
        assert!(open(1));
        frames(2 * LOOKED_AT + 1);
        assert_eq!(first([0, 1, 2, 3]), [true, false, false, false]);
        space.unpin(again);
        // Nothing leads to the heaps any more: they go.
        space.mapper.settle();
        frames(2);
        let heaps = {
            let backing = space.lock();
            (backing.closed.len(), backing.open.len())
        };
        assert_eq!(heaps, (0, 1));
        assert!(space.line().contains("portions of the title's memory: "), "{}", space.line());
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// What is told once and holds until a number changes ([`Space::lasting`]) is not told of what may be closed.
    #[test]
    fn nobody_keeps_an_address_in_what_may_be_closed() {
        let Some(gpu) = Gpu::get() else { return };
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let from = pieces::new(4 << 20, 2 << 20).expect("a piece") as u64;
        let space = Space::new(&gpu.device).expect("the space");
        in_portions(&space, from, from + (4 << 20), false);
        assert_eq!((space.show(from, 100, Wants::Always("a test")), space.lasting(from, 100)), (Ok(true), None));
        // A buffer of the card's takes the place of some of it: the rest is the title's, and nobody waits for a lock he has himself.
        let at = |g: u64| from + g * GRANULE;
        assert_eq!(space.show(at(9), 64, Wants::Buffer), Ok(true));
        assert_eq!((space.hold(at(9) + 4096, 64), space.hold(at(20) + 8, 2 * GRANULE)), (Ok(false), Ok(false)));
        assert!(space.is_shown(at(9)) && space.backed(at(9) + 4096, 64) && !space.is_shown(at(20)) && space.backed(at(20) + 8, 2 * GRANULE));
        // (It lies there with others, so it stays open for it when they have gone.)
        space.no_longer(at(9), 64);
        frames(&space, 3 * UNUSED);
        assert_eq!([1, 0, 2].map(|i| is_open(&space, 0, i)), [true, false, false]);
        space.let_go(at(9) + 4096, 64);
        frames(&space, 3 * UNUSED);
        assert!(!is_open(&space, 0, 1));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn what_a_view_could_not_open_is_tried_again() {
        let Some(gpu) = Gpu::get() else { return };
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let from = pieces::new(4 << 20, 2 << 20).expect("a piece") as u64;
        let space = Space::new(&gpu.device).expect("the space");
        in_portions(&space, from, from + (4 << 20), false);
        assert_eq!(space.show(from, 100, Wants::Always("a test")), Ok(true));
        frames(&space, 3 * UNUSED);
        assert!(!is_open(&space, 0, 0));
        // As if the card had refused it just now: the view is counted, and nothing is open.
        space.shown[0].get().and_then(Shown::portions).unwrap()[0].again.store(space.frames() + RETRY, Relaxed);
        space.counts.portions_refused.fetch_add(1, Relaxed);
        assert!(!space.backed(from, 100));
        let pin = space.pin(from, 100);
        assert!(pin != 0 && !is_open(&space, 0, 0));
        frames(&space, 2 * LOOKED_AT);
        assert!(is_open(&space, 0, 0));
        // (Who only reads more bytes than are announced opens those too, and nothing where no block is.)
        space.also(from + 100, PORTION);
        space.also(from + (64 << 20), 16);
        assert!(is_open(&space, 0, 1) && !is_open(&space, 0, 2));
        space.unpin(pin);
    }

    #[test]
    fn a_copy_asks_for_each_granule() {
        let Some(gpu) = Gpu::get() else { return };
        pieces::open_with(&gpu.device).expect("a device that opens memory");
        let from = pieces::new(8 << 20, 0).expect("a piece") as u64;
        let space = Space::new(&gpu.device).expect("the space");
        in_portions(&space, from, from + (8 << 20), false);
        assert_eq!(space.show(from, 100, Wants::Always("a test")), Ok(true));
        let (at, len) = (from + 50, 3 * GRANULE);
        // By its address all of it is there, and by the granule only the first.
        assert_eq!((space.backed(at, len), space.each_backed(at, len), space.run(at, len)), (true, false, GRANULE - 50));
        assert_eq!(space.show(at, len, Wants::Always("a test")), Ok(true));
        assert_eq!((space.each_backed(at, len), space.run(at, len)), (true, len));
    }

    #[test]
    fn what_is_lent_goes_back_when_it_is_closed() {
        let Some(gpu) = Gpu::get() else { return };
        let at = memory::range(8 << 20, 2 << 20, false).expect("a range");
        let (from, all) = (at as u64, 2usize << 20);
        assert!(memory::commit(at, all));
        let space = Space::new(&gpu.device).expect("the space");
        in_portions(&space, from, from + (2 << 20), true);
        let there = |at: usize| Space::committed(at as u64, at as u64 + 1).is_ok();
        let back = || pieces::not_lent(at, all, memory::give_back);
        assert_eq!(space.show(from, 1 << 20, Wants::Buffer), Ok(true));
        // The first half is open and stays, the other goes at once.
        back();
        assert!(there(at) && there(at + (1 << 20) - 1) && !there(at + (1 << 20)) && space.not_there().is_empty());
        // Nobody uses it any more: it is closed, and then it goes as well.
        space.no_longer(from, 1 << 20);
        frames(&space, 3 * UNUSED);
        space.mapper.settle();
        frames(&space, LOOKED_AT);
        let none = {
            let backing = space.lock();
            backing.open.is_empty() && backing.closed.is_empty()
        };
        assert!(none);
        // (A driver may hold the pages for a moment longer than the heap over them is there.)
        let gone = (0..200).any(|n| {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(n > 0) * 10));
            back();
            !there(at) && !there(at + (1 << 20) - 1)
        });
        assert!(gone, "it stayed");
        // What is not there is not opened, and what came back is.
        assert!(space.show(from, 100, Wants::Buffer).is_err() && space.not_there().is_empty());
        assert!(memory::commit(at, all));
        frames(&space, 2 * RETRY);
        assert_eq!(space.show(from, 100, Wants::Buffer), Ok(true));
        if on_wine() {
            space.mapper.settle();
            let (buffer, place) = space.place(from).expect("a buffer");
            assert_eq!(gpu.read_buffer(buffer, place, 64), vec![0; 64]);
        }
    }

    /// Pages that came at different times, and one with nothing beside it: a granule is a portion of its own there.
    #[test]
    fn memory_that_came_page_by_page_is_opened_page_by_page() {
        let Some(gpu) = Gpu::get() else { return };
        let at = memory::range(8 << 20, 2 << 20, false).expect("a range");
        let page = GRANULE as usize;
        let fill = |first: usize, pages: usize, with: u8| {
            assert!(memory::commit(at + first * page, pages * page));
            // SAFETY: memory of this test's.
            unsafe { std::ptr::write_bytes((at + first * page) as *mut u8, with, pages * page) };
        };
        fill(0, 3, 1);
        fill(6, 4, 2);
        fill(3, 3, 3);
        fill(12, 1, 5);
        let space = Space::new(&gpu.device).expect("the space");
        in_portions(&space, at as u64, at as u64 + 16 * GRANULE, true);
        assert_eq!(space.show(at as u64, 10 * GRANULE, Wants::Buffer), Ok(true));
        assert_eq!(space.show(at as u64 + 12 * GRANULE, 100, Wants::Buffer), Ok(true));
        assert!((0..16).all(|i| is_open(&space, 0, i) == (i < 10 || i == 12)) && space.not_there().is_empty());
        if on_wine() {
            space.mapper.settle();
            for (n, with) in [(0, 1), (2, 1), (3, 3), (6, 2), (9, 2), (12, 5)] {
                let (buffer, place) = space.place(at as u64 + n * GRANULE).expect("a buffer");
                assert_eq!(gpu.read_buffer(buffer, place, 64), vec![with; 64], "page {n}");
            }
        }
    }
}
