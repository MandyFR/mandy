//! `LEONIDA_TITLE_REBAR=taken`: taken buffers of the title's write-combined
//! heap made in card memory the CPU maps, in the title's address window.
//!
//! A taken buffer (`crate::wcheap`) is the GPU's from its creation to its
//! release; the CPU writes it under a lock and never reads it. Its host copy
//! was a buffer of its own on the card, to which the whole buffer went up
//! from title memory at each write lock's close. Here its memory is a block
//! of one heap in the card's memory that the CPU maps (the steered mapping
//! of `crate::titlebar`), and its host copy is a buffer placed over the same
//! bytes: nothing goes up.
//!
//! - [`Blocks`]: the region's allocator, 64 KiB blocks (a placed buffer
//!   starts on a 64 KiB line). A freed block rests until the card is done
//!   with work recorded before the free ([`rested`]).
//! - [`Region`]: the region's range, its blocks and its counts;
//!   [`Region::allocate`] routes a creation by its predicted kind,
//!   [`Region::give_back`] a release by its address. The title's allocator
//!   never sees a region address: each block carries a small allocation of
//!   the title's own (its token), which is what the title frees.
//! - [`allocate`], [`give_back`], [`stray_free`], [`place`]: the same on the
//!   process's region, and nothing where there is none. A block's rest is
//!   told by the host's submissions and the frame ([`Clock`]).
//! - [`start`]: where the region is made, once, before the title runs;
//!   [`install`]: what makes a mapping the process's region.
//!
//! **Not routed yet.** How the title's release path gives a buffer's memory
//! back is being measured (the release-path lines of
//! `LEONIDA_TITLE_REBAR_CENSUS`), and the creation and the release are wired
//! to the region only once that is decided. Until then [`start`] says so in
//! one line and makes no region: `taken` and `taken-all` parse and change
//! nothing. With no region the process-wide entry points answer as for a
//! start without the switch, and the region's own code runs in tests only.
//!
//! The region's memory is written here (a block is zeroed when it is handed
//! out) and never read by this file: a read of it crosses the bus. The
//! layer's other readers of title memory are not held off here. A taken
//! buffer's own paths do not read it once its copy is in the region (no
//! upload at a lock's close, `crate::shadow`); the diagnostics' readers
//! leave a card region alone (`crate::regions::meets_card_region`); and any
//! other read of title memory that meets a card region is counted by the
//! census of a diagnostics build (`crate::titlecensus`, "card region per
//! frame: layer reads"), which sees it only once the region's range is
//! registered ([`install`]). A release build has no such count.
//!
//! With the switch unset (and, until the routing is wired, with it set) no
//! region exists: [`place`] is one load of an empty cell at the making of a
//! copy of memory the GPU owns, and nothing else here runs.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::titlebar::{Call, Classes, Lands, Mapped, NoMap, Route, Want};

/// A block's line and size unit: a placed buffer's alignment.
pub const GRANULE: usize = 64 << 10;

/// When a block was freed: the last submission started then, and the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub started: u64,
    pub frame: u64,
}

/// Whether a block freed at `stamp` may be handed out again: every
/// submission started before the free has finished, and two frames have
/// begun since (lists recorded before the free and submitted after it).
pub fn rested(stamp: Stamp, finished: u64, frame: u64) -> bool {
    finished >= stamp.started && frame >= stamp.frame + 2
}

/// What the region holds now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Figures {
    pub live: usize,
    pub live_bytes: usize,
    pub asked_bytes: usize,
    pub free_bytes: usize,
    pub largest_free: usize,
    pub resting_bytes: usize,
}

struct Live {
    len: usize,
    asked: usize,
    token: u64,
}

/// The blocks of a region of `len` bytes, by offset.
pub struct Blocks {
    free: BTreeMap<usize, usize>,
    live: BTreeMap<usize, Live>,
    resting: Vec<(usize, usize, Stamp)>,
}

impl Blocks {
    pub fn new(len: usize) -> Blocks {
        let len = len / GRANULE * GRANULE;
        Blocks {
            free: if len > 0 { BTreeMap::from([(0, len)]) } else { BTreeMap::new() },
            live: BTreeMap::new(),
            resting: Vec::new(),
        }
    }

    /// `[at, at + len)` is free again, joined to the free ranges it touches.
    fn put_free(&mut self, mut at: usize, mut len: usize) {
        if let Some((&before, &before_len)) = self.free.range(..at).next_back()
            && before + before_len == at
        {
            self.free.remove(&before);
            (at, len) = (before, before_len + len);
        }
        if let Some(after_len) = self.free.remove(&(at + len)) {
            len += after_len;
        }
        self.free.insert(at, len);
    }

    /// Room for `asked` bytes, taken out of the free ranges: the lowest
    /// range that holds its granules, as (offset, bytes). Blocks that have
    /// `rested` go back to the free ranges first. `None`: no bytes asked, or
    /// no range holds it. What is taken is no block yet: [`Blocks::hand`]
    /// makes it one, [`Blocks::put_free`] gives it back as it was.
    fn take(&mut self, asked: usize, rested: impl Fn(Stamp) -> bool) -> Option<(usize, usize)> {
        let (back, still): (Vec<_>, Vec<_>) = std::mem::take(&mut self.resting).into_iter().partition(|r| rested(r.2));
        self.resting = still;
        for (at, len, _) in back {
            self.put_free(at, len);
        }
        if asked == 0 {
            return None;
        }
        let len = asked.checked_next_multiple_of(GRANULE)?;
        let (&at, &range) = self.free.iter().find(|&(_, &range)| range >= len)?;
        self.free.remove(&at);
        if range > len {
            self.free.insert(at + len, range - len);
        }
        Some((at, len))
    }

    /// The room [`Blocks::take`] gave is a live block for `asked` bytes carrying `token`.
    fn hand(&mut self, (at, len): (usize, usize), asked: usize, token: u64) {
        self.live.insert(at, Live { len, asked, token });
    }

    /// A block for `asked` bytes carrying `token`: the lowest free range that
    /// holds its granules. Blocks that have `rested` go back to the free
    /// ranges first. `None`: no bytes asked, or no range holds it.
    pub fn alloc(&mut self, asked: usize, token: u64, rested: impl Fn(Stamp) -> bool) -> Option<usize> {
        let room = self.take(asked, rested)?;
        self.hand(room, asked, token);
        Some(room.0)
    }

    /// The block at `at` is freed at `stamp`: its token. `None`: no live block starts there.
    pub fn free(&mut self, at: usize, stamp: Stamp) -> Option<u64> {
        let block = self.live.remove(&at)?;
        self.resting.push((at, block.len, stamp));
        Some(block.token)
    }

    /// The live block that starts at `at`: its bytes and its token.
    pub fn block(&self, at: usize) -> Option<(usize, u64)> {
        self.live.get(&at).map(|b| (b.len, b.token))
    }

    pub fn figures(&self) -> Figures {
        Figures {
            live: self.live.len(),
            live_bytes: self.live.values().map(|b| b.len).sum(),
            asked_bytes: self.live.values().map(|b| b.asked).sum(),
            free_bytes: self.free.values().sum(),
            largest_free: self.free.values().copied().max().unwrap_or(0),
            resting_bytes: self.resting.iter().map(|r| r.1).sum(),
        }
    }
}

/// The bytes of the title's own allocation a block carries.
pub const TOKEN: u64 = 16;

/// Since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub routed: u64,
    pub routed_bytes: u64,
    pub released: u64,
    /// Creations left to the title's heap: no block fits; no token.
    pub full: u64,
    pub no_token: u64,
    /// Region addresses that reached a free with no live block there.
    pub stray: u64,
}

/// A card region: `[base, base + len)` of mapped card memory.
pub struct Region {
    base: usize,
    len: usize,
    route: Route,
    blocks: Mutex<Blocks>,
    counts: [AtomicU64; 6],
}

impl Region {
    pub fn new(base: usize, len: usize, route: Route) -> Region {
        Region { base, len, route, blocks: Mutex::new(Blocks::new(len)), counts: [const { AtomicU64::new(0) }; 6] }
    }

    fn blocks(&self) -> std::sync::MutexGuard<'_, Blocks> {
        self.blocks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `at` lies in the region.
    pub fn holds(&self, at: usize) -> bool {
        at >= self.base && at - self.base < self.len
    }

    /// A block for a creation of `kind` allocating `size` bytes, if the
    /// route takes the kind: its address, zeroed, with a token of
    /// [`TOKEN`] bytes from `title_alloc`. `None`: the title's allocator
    /// makes it (a kind not routed, no bytes, no room, or no token; the last
    /// two counted). The room is found first and the token asked after, with
    /// the blocks' lock let go: a creation the region has no room for costs
    /// the title's allocator nothing, and room whose token was refused goes
    /// straight back to the free ranges (it was never handed out, so it has
    /// nothing to rest from).
    pub fn allocate(
        &self,
        kind: Option<crate::wcheap::Kind>,
        size: usize,
        rested: &dyn Fn(Stamp) -> bool,
        title_alloc: &dyn Fn(u64) -> u64,
    ) -> Option<usize> {
        if size == 0 || !kind.is_some_and(|kind| self.route.routes(kind)) {
            return None;
        }
        let Some((at, len)) = self.blocks().take(size, rested) else {
            self.counts[3].fetch_add(1, Relaxed);
            return None;
        };
        let token = title_alloc(TOKEN);
        if token == 0 {
            self.blocks().put_free(at, len);
            self.counts[4].fetch_add(1, Relaxed);
            return None;
        }
        self.blocks().hand((at, len), size, token);
        // SAFETY: a block of the region's mapping, `len` bytes, no one else's
        // (taken under the lock and not yet given to the caller; rested since
        // its last owner). Written, not read.
        unsafe { std::ptr::write_bytes((self.base + at) as *mut u8, 0, len) };
        // The zeros are on the bus before the title or the card has the block.
        crate::cardwrite::fence();
        self.counts[0].fetch_add(1, Relaxed);
        self.counts[1].fetch_add(size as u64, Relaxed);
        Some(self.base + at)
    }

    /// What the title's free is handed in place of `memory`: itself if it is
    /// not the region's; the token of the live block that starts there,
    /// freed here at `stamp`; `None` for a region address with no live block
    /// (counted): never the title's to free.
    pub fn give_back(&self, memory: usize, stamp: Stamp) -> Option<u64> {
        if !self.holds(memory) {
            return Some(memory as u64);
        }
        let token = self.blocks().free(memory - self.base, stamp);
        self.counts[if token.is_some() { 2 } else { 5 }].fetch_add(1, Relaxed);
        token
    }

    /// Whether `at`, reaching the title's own free, is a region address
    /// (counted): it must not go on to the title's allocator.
    pub fn stray_free(&self, at: usize) -> bool {
        let stray = self.holds(at);
        if stray {
            self.counts[5].fetch_add(1, Relaxed);
        }
        stray
    }

    /// The live block that starts at the address `at`: its offset in the
    /// region and its bytes. An address outside the region is answered
    /// without the blocks' lock.
    pub fn block(&self, at: usize) -> Option<(usize, usize)> {
        if !self.holds(at) {
            return None;
        }
        let offset = at - self.base;
        self.blocks().block(offset).map(|(len, _)| (offset, len))
    }

    /// Where in the region's heap a buffer of `size` bytes over the memory
    /// at `start` is placed: the offset of the live block that starts there,
    /// if it holds `size` bytes.
    pub fn place(&self, start: usize, size: usize) -> Option<u64> {
        let (offset, len) = self.block(start)?;
        (len >= size).then_some(offset as u64)
    }

    pub fn figures(&self) -> Figures {
        self.blocks().figures()
    }

    pub fn counts(&self) -> Counts {
        let c: [u64; 6] = std::array::from_fn(|i| self.counts[i].load(Relaxed));
        Counts { routed: c[0], routed_bytes: c[1], released: c[2], full: c[3], no_token: c[4], stray: c[5] }
    }
}

/// A region with what keeps its mapping alive: the two are installed as one
/// ([`install`]), so a region is never there without its mapping.
pub(crate) struct Here<M> {
    region: Region,
    mapped: M,
}

/// The region's mapping: kept for the run.
struct Card(Mapped);
// SAFETY: D3D12 heaps and resources are free-threaded; the mapping's address
// is plain data, and nothing here reads through it or writes through it but
// `Region::allocate`, which zeroes a block no one else has: taken under the
// blocks' lock, written with the lock let go, before its address is given
// to anyone.
unsafe impl Send for Card {}
// SAFETY: as above.
unsafe impl Sync for Card {}

/// The process's region and its mapping, once made.
static HERE: OnceLock<Here<Card>> = OnceLock::new();

/// Routed creations that found no region (the switch says `taken`; the region was not made).
static NO_REGION: AtomicU64 = AtomicU64::new(0);

/// `mapped`, a mapping of card memory at `base`, becomes the region of
/// `cell` for `route` ([`Route::region_bytes`] bytes), and `told` is called
/// once with it, its address and its bytes. False, with `mapped` let go and
/// nothing told: `cell` has a region already. The cell is set first and the
/// range told after: no range is ever told whose mapping is not kept.
pub(crate) fn install<M>(
    cell: &OnceLock<Here<M>>,
    mapped: M,
    base: usize,
    route: Route,
    told: &dyn Fn(&M, usize, usize),
) -> bool {
    let size = route.region_bytes();
    if cell.set(Here { region: Region::new(base, size, route), mapped }).is_err() {
        return false;
    }
    if let Some(here) = cell.get() {
        told(&here.mapped, base, size);
    }
    true
}

fn region() -> Option<&'static Region> {
    HERE.get().map(|here| &here.region)
}

/// Whether the region is made.
pub fn ready() -> bool {
    region().is_some()
}

/// What a block's rest is told by: the last submission started, the last
/// finished, and the frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    pub started: u64,
    pub finished: u64,
    pub frame: u64,
}

fn clock() -> Clock {
    Clock { started: crate::host::started(), finished: crate::host::finished(), frame: crate::frame::current() }
}

/// [`Region::allocate`] on `region`, a block having rested by `clock`
/// ([`rested`]). With no region, a creation `taken` (what the switch asks)
/// routes is counted in `no_region`. `None`: the title's allocator makes it.
pub(crate) fn allocate_in(
    region: Option<&Region>,
    taken: Option<Route>,
    no_region: &AtomicU64,
    clock: &dyn Fn() -> Clock,
    kind: Option<crate::wcheap::Kind>,
    size: usize,
    title_alloc: &dyn Fn(u64) -> u64,
) -> Option<usize> {
    let Some(region) = region else {
        if size > 0
            && let (Some(route), Some(kind)) = (taken, kind)
            && route.routes(kind)
        {
            no_region.fetch_add(1, Relaxed);
        }
        return None;
    };
    let rested = |stamp| {
        let now = clock();
        rested(stamp, now.finished, now.frame)
    };
    region.allocate(kind, size, &rested, title_alloc)
}

/// [`Region::give_back`] on `region`, the release stamped by `clock`;
/// `memory` itself with no region.
pub(crate) fn give_back_in(region: Option<&Region>, clock: &dyn Fn() -> Clock, memory: usize) -> Option<u64> {
    match region {
        Some(region) => {
            let now = clock();
            region.give_back(memory, Stamp { started: now.started, frame: now.frame })
        }
        None => Some(memory as u64),
    }
}

/// [`Region::place`] on the region of `here`, with what keeps its mapping.
pub(crate) fn place_in<M>(here: Option<&Here<M>>, start: usize, size: usize) -> Option<(&M, u64)> {
    let here = here?;
    Some((&here.mapped, here.region.place(start, size)?))
}

/// [`Region::allocate`] on the process's region. `None`: the title's allocator makes it.
pub fn allocate(kind: Option<crate::wcheap::Kind>, size: usize, title_alloc: &dyn Fn(u64) -> u64) -> Option<usize> {
    allocate_in(region(), crate::titlebar::classes().taken, &NO_REGION, &clock, kind, size, title_alloc)
}

/// [`Region::give_back`] on the process's region; `memory` itself with none.
pub fn give_back(memory: usize) -> Option<u64> {
    give_back_in(region(), &clock, memory)
}

/// [`Region::stray_free`] on the process's region.
pub fn stray_free(at: usize) -> bool {
    region().is_some_and(|region| region.stray_free(at))
}

/// Where the host copy of the taken buffer at `start` (`size` bytes on
/// 64 KiB) is placed, if its memory is a live block of the region that holds
/// it ([`Region::place`]): the region's heap and the block's offset in it.
pub(crate) fn place(start: usize, size: usize) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Heap, u64)> {
    let (card, offset) = place_in(HERE.get(), start, size)?;
    Some((card.0.heap().clone(), offset))
}

/// The line of the region's making: its address and bytes, or why there is none.
pub(crate) fn start_line(made: Result<(usize, usize), String>) -> String {
    match made {
        Ok((at, len)) => format!(
            "taken: region of {} MiB at {at:#x}: taken buffers routed there are card memory the CPU maps",
            len >> 20
        ),
        Err(why) => format!("taken: no region ({why}): taken buffers stay in the title's heap"),
    }
}

/// What [`start`] says while the creation and the release are not wired to
/// the region.
pub(crate) const WAITS: &str = "the title rebar region waits for the release-path census; nothing is routed";

/// The region's mapping wanted: `size` bytes in the title's window, as the
/// probe's (`crate::titlebar::probe_want`), but on a 64 KiB line. The region
/// is no page of the title's heap: its blocks are on 64 KiB lines of it,
/// which is all a placed buffer asks. A mapping always starts on such a
/// line, so the first landing in the window is usable and no second, tight
/// steering is made: a driver can give a small heap made just after one was
/// released the same addresses again (seen at 64 MiB on one card), and the
/// second try would then land where the first did.
pub(crate) fn region_want(classes: Classes, size: usize) -> Want {
    Want { align: GRANULE, ..crate::titlebar::probe_want(classes, size) }
}

/// The region's mapping for `want`, made with `map` and steered as the
/// probe's (the walk first unless `no-walk`), and where it landed; or why
/// there is none. Either way the window is plugged from the lowest landing
/// (`crate::titlebar::plug_after`): a landing leaves the process's searches
/// starting there. A mapping the card's memory in use does not show is
/// released, and its addresses plugged too.
pub(crate) fn mapped_with<M: Lands>(
    classes: Classes,
    want: &Want,
    say: &mut dyn FnMut(String),
    local: &dyn Fn() -> Option<u64>,
    map: &dyn Fn(&mut dyn FnMut(Call, bool)) -> Result<M, NoMap>,
) -> Result<(M, usize), String> {
    use crate::titlebar::{off_card, plug_after, steer, taken};
    let mut steered = steer(want, classes.around, !classes.no_walk, say, local, map);
    plug_after(&steered.landed, &steered.released, want, say);
    let Some(mut t) = steered.usable.take() else {
        return Err("no usable landing in the title's address window".to_owned());
    };
    let off = matches!(t.local, [Some(before), Some(after)] if off_card(before, after, want.size as u64));
    let base = t.landed;
    match t.mapped.take() {
        Some(mapped) if !off => Ok((mapped, base)),
        mapped => {
            let made = taken(&t, want);
            // Released before its addresses are plugged.
            drop(mapped);
            drop(t);
            if let Some(made) = made {
                plug_after(&steered.landed, &[made], want, say);
            }
            Err(if off {
                "the card's memory in use did not grow by the heap: likely in the PC's memory".to_owned()
            } else {
                "no mapping".to_owned()
            })
        }
    }
}

/// The region's mapping on the host for `route`, past the host's gates
/// (`crate::titlebar::gates`), and where it landed; or why there is none.
/// It creates the host device. The heap is kept for the run and holds what
/// every frame draws from: it is kept in the card's memory as the heaps of
/// the copies written in place are (`crate::ownedslab`), and named.
// (Reached by `start_made` and by the device test: see the module's "Not routed yet".)
#[allow(dead_code)]
pub(crate) fn made(route: Route, classes: Classes, say: &mut dyn FnMut(String)) -> Result<(Mapped, usize), String> {
    let size = route.region_bytes();
    let host = crate::titlebar::gates(size as u64)?;
    let want = region_want(classes, size);
    let local = || host.video_memory().map(|[_, used, ..]| used);
    let map = |each: &mut dyn FnMut(Call, bool)| host.title_mapped_heap(size as u64, each);
    let (mapped, base) = mapped_with(classes, &want, say, &local, &map)?;
    crate::residency::set_heap(&host.device, mapped.heap(), crate::residency::Priority::Elevated);
    crate::host::name(mapped.heap(), || "the title's card region: taken buffers' memory".to_owned());
    Ok((mapped, base))
}

/// What [`install`] tells of the process's region: its heap is counted with
/// the copies' (the taken buffers' copies are placed in it), and its range
/// is a card region of the write-combined heap (`crate::regions`), from
/// which on a buffer can be taken in it and the diagnostics leave it unread.
// (Reached by `start_made` only: see the module's "Not routed yet".)
#[allow(dead_code)]
fn kept(card: &Card, base: usize, size: usize) {
    crate::hostmem::heap(crate::hostmem::Pool::Copies, card.0.heap());
    crate::regions::card_region(base, size);
}

/// The region made for `route` and installed as the process's, with its
/// line: what [`start`] does once the creation and the release are wired to
/// the region. Without a region everything stays in the title's heap, as
/// with the switch unset. Once only: with a region made already nothing is
/// made, steered or registered again.
// (Not called yet: see the module's "Not routed yet".)
#[allow(dead_code)]
pub(crate) fn start_made(route: Route, classes: Classes, say: &mut dyn FnMut(String)) {
    if ready() {
        return say(start_line(Err("a region is made already".to_owned())));
    }
    let (mapped, base) = match made(route, classes, say) {
        Ok(made) => made,
        Err(why) => return say(start_line(Err(why))),
    };
    say(start_line(if install(&HERE, Card(mapped), base, route, &kept) {
        Ok((base, route.region_bytes()))
    } else {
        Err("a region is made already".to_owned())
    }));
}

/// [`start`] for what the switch asks (`taken`), its line going to `say`:
/// nothing with no route asked; with one, the line that the region is not
/// made yet ([`WAITS`]). No region is made and no host device created.
pub(crate) fn start_with(taken: Option<Route>, say: &mut dyn FnMut(String)) {
    if taken.is_some() {
        say(WAITS.to_owned());
    }
}

/// `LEONIDA_TITLE_REBAR=taken` or `taken-all`, at the start, before the
/// title runs: where the card region is made (nothing unless the switch
/// says so). For now it says in one line that the region waits for the
/// release-path census, and makes none: every buffer stays in the title's
/// heap, as with the switch unset.
pub fn start() {
    start_with(crate::titlebar::classes().taken, &mut |text| {
        println!("title rebar    {text}");
        tracing::info!("title rebar: {text}");
    });
}

/// The region's figures in one line.
pub fn figures_line(len: usize, f: Figures, c: Counts) -> String {
    let mib = |bytes: usize| bytes as f64 / (1 << 20) as f64;
    format!(
        "title rebar region of {} MiB: {} buffers in {:.2} MiB of blocks ({:.2} MiB asked), {:.2} MiB free (largest \
         {:.2} MiB), {:.2} MiB resting; since the start {} routed ({:.2} MiB), {} released; left to the title's heap: {} \
         region full, {} no token; {} region addresses that reached a free with no live block (expected 0)",
        len >> 20,
        f.live,
        mib(f.live_bytes),
        mib(f.asked_bytes),
        mib(f.free_bytes),
        mib(f.largest_free),
        mib(f.resting_bytes),
        c.routed,
        mib(c.routed_bytes as usize),
        c.released,
        c.full,
        c.no_token,
        c.stray,
    )
}

/// The host copies of the region's buffers (`crate::shadow`): those placed
/// over their blocks and alive (count, bytes), the uploads not made for
/// them since the start (count, bytes), and the placements the host refused
/// since the start (each such copy is a buffer of its own, fed by uploads
/// that read the region).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Copies {
    pub live: [u64; 2],
    pub skips: [u64; 2],
    pub refused: u64,
}

/// [`figures_line`], with the routed creations that found no region and
/// the region's host copies.
pub fn report_line(len: usize, f: Figures, c: Counts, no_region: u64, copies: Copies) -> String {
    let mib = |bytes: u64| bytes as f64 / (1 << 20) as f64;
    format!(
        "{}; {no_region} routed creations found no region; {} copies placed over their blocks ({:.2} MiB); {} uploads \
         not made ({:.2} MiB); {} placements refused, their copies made apart and fed by uploads (expected 0)",
        figures_line(len, f, c),
        copies.live[0],
        mib(copies.live[1]),
        copies.skips[0],
        mib(copies.skips[1]),
        copies.refused,
    )
}

/// What [`report`] says where the switch asks `taken` for a route: the
/// region's line, or that there is none; nothing with the switch unset.
#[cfg(any(feature = "diagnostics", test))]
pub(crate) fn reported(
    taken: Option<Route>,
    region: Option<&Region>,
    no_region: u64,
    copies: Copies,
) -> Option<String> {
    taken?;
    Some(match region {
        Some(r) => report_line(r.len, r.figures(), r.counts(), no_region, copies),
        None => format!("title rebar region: none; {no_region} routed creations found no region"),
    })
}

/// The region's line, at INFO, where the switch says `taken` (with the
/// frame lines of a diagnostics build).
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let said =
        reported(crate::titlebar::classes().taken, region(), NO_REGION.load(Relaxed), crate::shadow::region_copies());
    if let Some(line) = said {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALWAYS: fn(Stamp) -> bool = |_| true;
    const NEVER: fn(Stamp) -> bool = |_| false;
    const STAMP: Stamp = Stamp { started: 7, frame: 100 };

    #[test]
    fn blocks_are_whole_granules_lowest_first() {
        let mut b = Blocks::new(8 * GRANULE);
        assert_eq!(b.alloc(1, 11, ALWAYS), Some(0));
        assert_eq!(b.alloc(GRANULE + 1, 12, ALWAYS), Some(GRANULE));
        assert_eq!(b.alloc(GRANULE, 13, ALWAYS), Some(3 * GRANULE));
        assert_eq!(b.block(GRANULE), Some((2 * GRANULE, 12)));
        assert_eq!(b.block(GRANULE + 16), None, "only a block's first address names it");
        let f = b.figures();
        assert_eq!(
            (f.live, f.live_bytes, f.asked_bytes, f.free_bytes),
            (3, 4 * GRANULE, 2 * GRANULE + 2, 4 * GRANULE)
        );
    }

    #[test]
    fn a_full_region_refuses_and_takes_nothing() {
        let mut b = Blocks::new(2 * GRANULE);
        assert_eq!(b.alloc(2 * GRANULE, 1, ALWAYS), Some(0));
        assert_eq!(b.alloc(1, 2, ALWAYS), None);
        assert_eq!(b.alloc(0, 3, ALWAYS), None, "nothing is made for no bytes");
        assert_eq!(b.figures().live, 1);
    }

    #[test]
    fn a_freed_block_rests_then_merges_with_its_neighbours() {
        let mut b = Blocks::new(4 * GRANULE);
        let [a, c, d] = [b.alloc(GRANULE, 1, ALWAYS), b.alloc(GRANULE, 2, ALWAYS), b.alloc(2 * GRANULE, 3, ALWAYS)]
            .map(Option::unwrap);
        assert_eq!(b.free(c, STAMP), Some(2));
        assert_eq!(b.free(c, STAMP), None, "freed once");
        assert_eq!(b.free(GRANULE / 2, STAMP), None, "no block starts there");
        // Resting: not handed out again yet.
        assert_eq!(b.alloc(GRANULE, 4, NEVER), None);
        assert_eq!(b.figures().resting_bytes, GRANULE);
        // Rested: handed out again.
        assert_eq!(b.alloc(GRANULE, 4, ALWAYS), Some(c));
        // All freed and rested: the four granules are one range again.
        assert_eq!(b.free(a, STAMP), Some(1));
        assert_eq!(b.free(c, STAMP), Some(4));
        assert_eq!(b.free(d, STAMP), Some(3));
        assert_eq!(b.alloc(4 * GRANULE, 5, ALWAYS), Some(0), "all four merged");
    }

    #[test]
    fn fragments_do_not_take_a_larger_block() {
        let mut b = Blocks::new(4 * GRANULE);
        let at: Vec<usize> = (0..4).map(|i| b.alloc(GRANULE, i, ALWAYS).unwrap()).collect();
        b.free(at[0], STAMP);
        b.free(at[2], STAMP);
        assert_eq!(b.alloc(2 * GRANULE, 9, ALWAYS), None);
        assert_eq!(b.figures().largest_free, GRANULE);
        assert_eq!(b.alloc(GRANULE, 9, ALWAYS), Some(at[0]));
    }

    #[test]
    fn a_freed_block_merges_with_the_free_range_above_it() {
        let mut b = Blocks::new(4 * GRANULE);
        let at: Vec<usize> = (0..3).map(|i| b.alloc(GRANULE, i, ALWAYS).unwrap()).collect();
        assert_eq!(at, [0, GRANULE, 2 * GRANULE]);
        // The last block, under the range never handed out: one range of two granules.
        assert_eq!(b.free(at[2], STAMP), Some(2));
        assert_eq!(b.alloc(2 * GRANULE, 3, ALWAYS), Some(2 * GRANULE), "joined to the free range above");
        // All freed from the top down: each joins the range above it.
        for (i, token) in [(2, 3), (1, 1), (0, 0)] {
            assert_eq!(b.free(at[i], STAMP), Some(token));
        }
        assert_eq!(b.alloc(0, 9, ALWAYS), None, "(the rested blocks go back)");
        let f = b.figures();
        assert_eq!((f.free_bytes, f.largest_free, f.resting_bytes), (4 * GRANULE, 4 * GRANULE, 0));
        assert_eq!(b.alloc(4 * GRANULE, 9, ALWAYS), Some(0), "one range again");
    }

    #[test]
    fn the_largest_free_range_is_the_largest() {
        let mut b = Blocks::new(8 * GRANULE);
        let at: Vec<usize> = (0..3).map(|i| b.alloc(GRANULE, i, ALWAYS).unwrap()).collect();
        b.free(at[0], STAMP);
        assert_eq!(b.alloc(0, 9, ALWAYS), None, "(the rested block goes back)");
        // One granule at the start, five at the end.
        let f = b.figures();
        assert_eq!((f.free_bytes, f.largest_free), (6 * GRANULE, 5 * GRANULE));
    }

    #[test]
    fn a_block_has_rested_when_the_card_is_done_and_two_frames_have_begun() {
        let s = Stamp { started: 7, frame: 100 };
        assert!(!rested(s, 6, 102), "a submission started before the free has not finished");
        assert!(!rested(s, 7, 101), "one frame only");
        assert!(rested(s, 7, 102));
    }

    use crate::wcheap::Kind;
    use std::cell::RefCell;

    /// A region over plain memory of ours, and the tokens the title's allocator handed out.
    struct Fixture {
        memory: Vec<u8>,
        region: Region,
        handed: RefCell<Vec<u64>>,
    }

    fn fixture(route: Route, granules: usize) -> Fixture {
        let mut memory = vec![0xAAu8; granules * GRANULE];
        let region = Region::new(memory.as_mut_ptr() as usize, memory.len(), route);
        Fixture { memory, region, handed: RefCell::default() }
    }

    impl Fixture {
        fn allocate(&self, kind: Kind, size: usize) -> Option<usize> {
            let title_alloc = |bytes: u64| {
                assert_eq!(bytes, TOKEN);
                let token = 0x5000 + self.handed.borrow().len() as u64 * 16;
                self.handed.borrow_mut().push(token);
                token
            };
            self.region.allocate(Some(kind), size, &|_| true, &title_alloc)
        }
    }

    #[test]
    fn a_routed_creation_gets_a_zeroed_block_and_a_token() {
        let f = fixture(Route::Rings, 4);
        let fences = crate::cardwrite::FENCES.get();
        let at = f.allocate(Kind::TakenRing, 100).expect("routed");
        assert_eq!(at, f.memory.as_ptr() as usize);
        assert!(f.region.holds(at) && f.region.holds(at + GRANULE) && !f.region.holds(at + 4 * GRANULE));
        assert!(f.memory[..GRANULE].iter().all(|&b| b == 0), "the block is zeroed");
        assert_eq!(f.memory[GRANULE], 0xAA, "and nothing past it");
        assert_eq!(crate::cardwrite::FENCES.get(), fences + 1, "the zeros are on the bus before the block is handed out");
        assert_eq!(*f.handed.borrow(), vec![0x5000]);
        assert_eq!(f.region.block(at), Some((0, GRANULE)), "its offset and bytes");
        let second = f.allocate(Kind::TakenRing, GRANULE).expect("routed");
        assert_eq!(f.region.block(second), Some((GRANULE, GRANULE)));
    }

    /// Each block handed out is zeroed, itself and nothing else: not the
    /// first block of the region in its place, and no byte of a block
    /// another buffer lives in. A block handed out again after its rest is
    /// zeroed again.
    #[test]
    fn every_block_handed_out_is_zeroed_and_no_other_block_is_touched() {
        let f = fixture(Route::Rings, 5);
        let base = f.memory.as_ptr() as usize;
        let bytes = |from: usize, to: usize| f.memory[from * GRANULE..to * GRANULE].to_vec();
        // The "title" fills a block it was handed.
        let fill = |at: usize, granules: usize, with: u8| {
            // SAFETY: a block of the fixture's memory, handed out to this test.
            unsafe { std::ptr::write_bytes(at as *mut u8, with, granules * GRANULE) }
        };
        let first = f.allocate(Kind::TakenRing, GRANULE).expect("routed");
        let second = f.allocate(Kind::TakenRing, 2 * GRANULE).expect("routed");
        assert_eq!((first, second), (base, base + GRANULE));
        assert!(bytes(1, 3).iter().all(|&b| b == 0), "the second block is zeroed");
        assert!(bytes(3, 5).iter().all(|&b| b == 0xAA), "and nothing past it");
        fill(first, 1, 0x11);
        fill(second, 2, 0x22);
        let third = f.allocate(Kind::TakenRing, GRANULE).expect("routed");
        assert_eq!(third, base + 3 * GRANULE);
        assert!(bytes(3, 4).iter().all(|&b| b == 0), "the third block is zeroed");
        assert!(bytes(0, 1).iter().all(|&b| b == 0x11), "the first block, alive, keeps its bytes");
        assert!(bytes(1, 3).iter().all(|&b| b == 0x22), "the second block, alive, keeps its bytes");
        fill(third, 1, 0x33);
        // The second block is released and, rested, handed out again: zeroed again.
        assert!(f.region.give_back(second, STAMP).is_some());
        let again = f.allocate(Kind::TakenRing, 2 * GRANULE).expect("routed");
        assert_eq!(again, second, "the rested block is handed out again");
        assert!(bytes(1, 3).iter().all(|&b| b == 0), "a block handed out again is zeroed");
        assert!(bytes(0, 1).iter().all(|&b| b == 0x11) && bytes(3, 4).iter().all(|&b| b == 0x33), "its neighbours keep their bytes");
        assert!(bytes(4, 5).iter().all(|&b| b == 0xAA), "and nothing past the blocks was written");
    }

    #[test]
    fn other_kinds_and_no_bytes_go_to_the_titles_allocator_untouched() {
        let f = fixture(Route::Rings, 4);
        for kind in [Kind::Taken, Kind::Object, Kind::Mirrored, Kind::ReadbackObject, Kind::Texture, Kind::Borrowed] {
            assert_eq!(f.allocate(kind, 4096), None, "{kind:?}");
        }
        assert_eq!(f.allocate(Kind::TakenRing, 0), None);
        assert_eq!(f.region.allocate(None, 4096, &|_| true, &|_| panic!("no token asked")), None);
        assert!(f.handed.borrow().is_empty());
        assert_eq!(f.region.counts(), Counts::default());
        assert!(f.memory.iter().all(|&b| b == 0xAA), "nothing written");
        assert!(fixture(Route::All, 4).allocate(Kind::Taken, 4096).is_some());
    }

    /// Room first, the token after: a creation the region has no room for
    /// costs the title's allocator nothing.
    #[test]
    fn a_full_region_falls_back_and_asks_no_token() {
        let f = fixture(Route::Rings, 2);
        assert!(f.allocate(Kind::TakenRing, 2 * GRANULE).is_some());
        assert_eq!(f.allocate(Kind::TakenRing, 1), None);
        assert_eq!(*f.handed.borrow(), vec![0x5000], "no token is asked for a block not made");
        let c = f.region.counts();
        assert_eq!((c.routed, c.routed_bytes, c.full, c.no_token), (1, 2 * GRANULE as u64, 1, 0));
    }

    /// A block taken for a creation that then gets no token was never
    /// handed out: it is free at once, with no rest.
    #[test]
    fn no_token_falls_back_and_the_block_is_free_at_once() {
        let f = fixture(Route::Rings, 2);
        assert_eq!(f.region.allocate(Some(Kind::TakenRing), 4096, &|_| true, &|_| 0), None);
        let c = f.region.counts();
        assert_eq!((c.no_token, c.full, c.routed), (1, 0, 0));
        let free = Figures { free_bytes: 2 * GRANULE, largest_free: 2 * GRANULE, ..Figures::default() };
        assert_eq!(f.region.figures(), free, "nothing alive, nothing resting, one free range");
        assert!(f.memory.iter().all(|&b| b == 0xAA), "nothing written");
        // (Nothing has rested: the block was not resting.)
        let whole = f.region.allocate(Some(Kind::TakenRing), 2 * GRANULE, &|_| false, &|_| 0x5000);
        assert_eq!(whole, Some(f.memory.as_ptr() as usize));
    }

    /// `place` and `block` are asked for every copy of memory the GPU owns
    /// once a region exists: an address outside the region is answered
    /// without the blocks' lock.
    #[test]
    fn an_address_outside_the_region_is_answered_without_the_blocks_lock() {
        let f = fixture(Route::Rings, 4);
        let at = f.allocate(Kind::TakenRing, 4096).expect("routed");
        let (region, past) = (&f.region, at + 4 * GRANULE);
        let held = region.blocks();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(move || {
                let _ = tx.send((region.place(past, 4096), region.block(past + GRANULE), region.place(0x1234_0000, 4096)));
            });
            let got = rx.recv_timeout(std::time::Duration::from_secs(3));
            drop(held);
            assert_eq!(got.ok(), Some((None, None, None)), "an answer while the lock is held");
        });
        assert_eq!(region.place(at, GRANULE), Some(0), "an address inside is looked up as before");
    }

    /// The clock the process's entry points are given: a block is stamped
    /// at its release with the last submission started and the frame, and
    /// handed out again once that submission has finished and two frames
    /// have begun.
    #[test]
    fn the_entry_points_stamp_a_release_and_rest_a_block_by_the_clock() {
        let f = fixture(Route::Rings, 1);
        let none = AtomicU64::new(0);
        let clock = std::cell::Cell::new(Clock { started: 7, finished: 3, frame: 100 });
        let allocate = || {
            let kind = Some(Kind::TakenRing);
            allocate_in(Some(&f.region), Some(Route::Rings), &none, &|| clock.get(), kind, 4096, &|_| 0x5000)
        };
        let at = allocate().expect("routed");
        assert_eq!(at, f.memory.as_ptr() as usize);
        assert_eq!(give_back_in(Some(&f.region), &|| clock.get(), at), Some(0x5000));
        // (An address that is not the region's: the title's own.)
        assert_eq!(give_back_in(Some(&f.region), &|| clock.get(), 0x1234_0000), Some(0x1234_0000));
        for (finished, frame, why) in [
            (6, 200, "the submission started before the release has not finished"),
            (7, 101, "one frame only"),
            (200, 7, "the frame is the frame, not the submission"),
        ] {
            clock.set(Clock { started: 300, finished, frame });
            assert_eq!(allocate(), None, "{why}");
        }
        assert_eq!(f.region.counts().full, 3);
        clock.set(Clock { started: 300, finished: 7, frame: 102 });
        assert_eq!(allocate(), Some(at), "rested: handed out again");
        assert_eq!(none.load(Relaxed), 0, "a region was there each time");
    }

    /// With the switch asking for a route and no region made, a creation the
    /// route takes is counted; nothing else is, and nothing is asked.
    #[test]
    fn a_routed_creation_that_finds_no_region_is_counted() {
        let none = AtomicU64::new(0);
        let ask = |taken: Option<Route>, kind: Option<Kind>, size: usize| {
            let made = allocate_in(None, taken, &none, &|| panic!("no clock asked"), kind, size, &|_| panic!("no token asked"));
            assert_eq!(made, None);
            none.load(Relaxed)
        };
        assert_eq!(ask(Some(Route::Rings), Some(Kind::TakenRing), 4096), 1);
        assert_eq!(ask(Some(Route::Rings), Some(Kind::Taken), 4096), 1, "a kind the route leaves");
        assert_eq!(ask(Some(Route::All), Some(Kind::Taken), 4096), 2);
        assert_eq!(ask(Some(Route::Rings), Some(Kind::TakenRing), 0), 2, "no bytes");
        assert_eq!(ask(Some(Route::Rings), None, 4096), 2, "no kind predicted");
        assert_eq!(ask(None, Some(Kind::TakenRing), 4096), 2, "the switch unset");
        assert_eq!(give_back_in(None, &|| panic!("no clock asked"), 0x1234_0000), Some(0x1234_0000));
    }

    /// What installing a region does: the cell holds the region over the
    /// mapping's range with the route's bytes, and the mapping; the range
    /// is told once, after the cell is set. A second region is refused:
    /// its mapping is let go and its range told to no one.
    #[test]
    fn a_region_is_installed_once_and_its_range_told_after() {
        struct Kept<'a>(u32, &'a std::cell::Cell<u32>);
        impl Drop for Kept<'_> {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }
        let dropped = std::cell::Cell::new(0);
        let cell: OnceLock<Here<Kept>> = OnceLock::new();
        let told = RefCell::new(Vec::new());
        let tell = |kept: &Kept, base: usize, size: usize| {
            told.borrow_mut().push((kept.0, base, size, cell.get().is_some()));
        };
        assert!(install(&cell, Kept(1, &dropped), 0xff_8000_0000, Route::Rings, &tell));
        assert_eq!(*told.borrow(), [(1, 0xff_8000_0000, 64 << 20, true)], "told with the cell set");
        let here = cell.get().expect("installed");
        assert_eq!((here.region.base, here.region.len, here.region.route), (0xff_8000_0000, 64 << 20, Route::Rings));
        assert_eq!((here.mapped.0, dropped.get()), (1, 0), "the mapping is kept");
        assert!(here.region.holds(0xff_8000_0000 + (64 << 20) - 1) && !here.region.holds(0xff_8000_0000 + (64 << 20)));
        // A second one.
        assert!(!install(&cell, Kept(2, &dropped), 0xfe_0000_0000, Route::All, &tell));
        assert_eq!(told.borrow().len(), 1, "the second range is told to no one");
        assert_eq!(dropped.get(), 1, "the second mapping is let go");
        let here = cell.get().expect("installed");
        assert_eq!((here.mapped.0, here.region.base, here.region.len), (1, 0xff_8000_0000, 64 << 20));
        let all: OnceLock<Here<Kept>> = OnceLock::new();
        assert!(install(&all, Kept(3, &dropped), 0xfe_0000_0000, Route::All, &|_, _, size| assert_eq!(size, 1 << 30)));
    }

    /// The place of a copy in an installed region: the mapping the cell
    /// keeps and the block's offset, for a copy the block holds.
    #[test]
    fn a_copy_is_placed_in_the_installed_region_only_if_its_block_holds_it() {
        let f = fixture(Route::Rings, 4);
        let lead = f.allocate(Kind::TakenRing, 100).expect("routed");
        let at = f.allocate(Kind::TakenRing, GRANULE + 1).expect("routed");
        let Fixture { memory: _memory, region, .. } = f;
        let here = Here { region, mapped: 'm' };
        assert_eq!(place_in(Some(&here), lead, GRANULE), Some((&'m', 0)));
        assert_eq!(place_in(Some(&here), at, 2 * GRANULE), Some((&'m', GRANULE as u64)));
        assert_eq!(place_in(Some(&here), lead, GRANULE + 1), None, "a copy larger than its block");
        assert_eq!(place_in(Some(&here), at, 3 * GRANULE), None, "a copy larger than its block");
        assert_eq!(place_in(Some(&here), at + 16, 4096), None, "not a block's first address");
        assert_eq!(place_in(None::<&Here<char>>, at, 4096), None, "no region");
    }

    /// The text of the item of this file that starts a line with `head`.
    fn item(code: &str, head: &str) -> String {
        let from = code.find(&format!("\n{head}")).unwrap_or_else(|| panic!("`{head}` starts a line")) + 1;
        let end = from + code[from..].find("\n}\n").expect("its end");
        code[from..end].to_owned()
    }

    /// This file before its tests, comment lines left out, line ends as `\n`.
    fn code() -> String {
        let source = include_str!("titleregion.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests").next().expect("the code before the tests");
        code.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
    }

    /// The process's entry points are the tested ones on the process's own
    /// region, counter and clock, and the clock is the host's submissions
    /// and the frame. (No test installs the process's region: what they do
    /// with one is tested on a region of the test's, above.)
    #[test]
    fn the_process_entry_points_are_the_tested_ones_on_the_process_region_and_the_real_clock() {
        let code = code();
        let has = |head: &str, lines: &[&str]| {
            let body = item(&code, head);
            for line in lines {
                assert_eq!(body.matches(line).count(), 1, "`{line}` once in:\n{body}");
            }
        };
        has("fn clock() -> Clock {", &[
            "Clock { started: crate::host::started(), finished: crate::host::finished(), frame: crate::frame::current() }",
        ]);
        has("fn region() -> Option<&'static Region> {", &["HERE.get().map(|here| &here.region)"]);
        has("pub fn ready() -> bool {", &["region().is_some()"]);
        has("pub fn allocate(", &[
            "allocate_in(region(), crate::titlebar::classes().taken, &NO_REGION, &clock, kind, size, title_alloc)",
        ]);
        has("pub fn give_back(", &["give_back_in(region(), &clock, memory)"]);
        has("pub fn stray_free(", &["region().is_some_and(|region| region.stray_free(at))"]);
        has("pub(crate) fn place(", &[
            "let (card, offset) = place_in(HERE.get(), start, size)?;",
            "Some((card.0.heap().clone(), offset))",
        ]);
    }

    /// The start makes no region while the routing waits: it is
    /// `start_with` on what the switch asks, and neither maker is reached
    /// from it. (That the app calls it is held in the app's own tests.)
    #[test]
    fn the_start_is_the_refusal_and_reaches_no_maker() {
        let start = item(&code(), "pub fn start() {");
        assert_eq!(start.matches("start_with(crate::titlebar::classes().taken, &mut |text| {").count(), 1, "{start}");
        assert!(!start.contains("made("), "{start}");
    }

    /// The making for the start: on the region's own line (64 KiB, not the
    /// probe's), the heap kept in the card's memory as the mapped copies'
    /// heaps are, and named; nothing made twice; and what is installed is
    /// the mapping in the process's cell, its heap counted with the copies'
    /// and its range a card region of the write-combined heap.
    #[test]
    fn the_making_wants_the_regions_line_and_installs_the_card_region() {
        let code = code();
        let at = |body: &str, what: &str| {
            assert_eq!(body.matches(what).count(), 1, "`{what}` once in:\n{body}");
            body.find(what).unwrap()
        };
        let made = item(&code, "pub(crate) fn made(");
        let want = at(&made, "let want = region_want(classes, size);");
        let mapped = at(&made, "let (mapped, base) = mapped_with(classes, &want, say, &local, &map)?;");
        let kept = at(&made, "crate::residency::set_heap(&host.device, mapped.heap(), crate::residency::Priority::Elevated);");
        let named = at(&made, "crate::host::name(mapped.heap(), ||");
        assert!(want < mapped && mapped < kept && kept < named, "{made}");
        assert!(!made.contains("probe_want"), "{made}");
        let start = item(&code, "pub(crate) fn start_made(");
        let once = at(&start, "if ready() {");
        let making = at(&start, "made(route, classes, say)");
        let installed = at(&start, "install(&HERE, Card(mapped), base, route, &kept)");
        assert!(once < making && making < installed, "{start}");
        let kept = item(&code, "fn kept(");
        at(&kept, "crate::hostmem::heap(crate::hostmem::Pool::Copies, card.0.heap());");
        at(&kept, "crate::regions::card_region(base, size);");
    }

    /// The region's line is said with the frame lines of a diagnostics
    /// build, with the process's own region and counts.
    #[test]
    fn the_regions_line_is_said_with_the_frame_lines() {
        let stats = include_str!("copystat.rs");
        assert_eq!(stats.matches("    crate::titleregion::report();").count(), 1);
        let report = item(&code(), "pub(crate) fn report() {");
        let said = "reported(crate::titlebar::classes().taken, region(), NO_REGION.load(Relaxed), crate::shadow::region_copies())";
        assert!(report.contains(said), "{report}");
    }

    #[test]
    fn a_release_is_routed_by_address_and_never_reaches_the_title_as_a_region_address() {
        let f = fixture(Route::Rings, 4);
        let at = f.allocate(Kind::TakenRing, 4096).expect("routed");
        let stamp = Stamp { started: 1, frame: 1 };
        // An address outside: the title's own, handed back as it is.
        assert_eq!(f.region.give_back(0x1234_0000, stamp), Some(0x1234_0000));
        // A live block: freed here, its token for the title.
        assert_eq!(f.region.give_back(at, stamp), Some(0x5000));
        assert_eq!(f.region.block(at), None);
        // The same address again, or one inside a block: nothing for the title.
        assert_eq!(f.region.give_back(at, stamp), None);
        assert_eq!(f.region.give_back(at + 16, stamp), None);
        let c = f.region.counts();
        assert_eq!((c.released, c.stray), (1, 2));
        // The safety net at the title's own free.
        assert!(f.region.stray_free(at + GRANULE) && !f.region.stray_free(0x1234_0000));
        assert_eq!(f.region.counts().stray, 3);
    }

    #[test]
    fn report_line_adds_what_never_found_a_region_and_the_uploads_not_made() {
        let f = fixture(Route::Rings, 4);
        let copies = Copies { live: [2, 3 << 20], skips: [9, 7_790_000], refused: 1 };
        let line = report_line(4 * GRANULE, f.region.figures(), f.region.counts(), 3, copies);
        assert!(line.starts_with("title rebar region of 0 MiB: 0 buffers in 0.00 MiB of blocks"), "{line}");
        assert!(
            line.ends_with(
                "(expected 0); 3 routed creations found no region; 2 copies placed over their blocks (3.00 MiB); 9 \
                 uploads not made (7.43 MiB); 1 placements refused, their copies made apart and fed by uploads (expected 0)"
            ),
            "{line}"
        );
        assert_eq!(
            reported(Some(Route::Rings), None, 3, Copies::default()).as_deref(),
            Some("title rebar region: none; 3 routed creations found no region")
        );
        assert_eq!(reported(Some(Route::Rings), Some(&f.region), 3, copies), Some(line));
        assert_eq!(reported(None, Some(&f.region), 3, copies), None, "nothing with the switch unset");
    }

    #[test]
    fn with_no_region_everything_is_the_titles() {
        // (No test of this binary installs the process's region.)
        assert!(!ready());
        assert_eq!(allocate(Some(Kind::TakenRing), 4096, &|_| panic!("no token asked")), None);
        assert_eq!(give_back(0x1234_0000), Some(0x1234_0000));
        assert!(!stray_free(0x1234_0000));
        assert!(place(0x1234_0000, GRANULE).is_none());
        assert_eq!(
            start_line(Err("the host has no GPU_UPLOAD heaps".to_owned())),
            "taken: no region (the host has no GPU_UPLOAD heaps): taken buffers stay in the title's heap"
        );
        assert_eq!(
            start_line(Ok((0xff_fc00_0000, 64 << 20))),
            "taken: region of 64 MiB at 0xfffc000000: taken buffers routed there are card memory the CPU maps"
        );
    }

    #[test]
    fn the_start_refuses_taken_until_the_release_path_is_decided() {
        let mut said = Vec::new();
        start_with(None, &mut |text| said.push(text));
        assert!(said.is_empty(), "nothing with the switch unset: {said:?}");
        for route in [Route::Rings, Route::All] {
            let mut said = Vec::new();
            start_with(Some(route), &mut |text| said.push(text));
            assert_eq!(said, ["the title rebar region waits for the release-path census; nothing is routed"]);
        }
        assert!(!ready(), "no region is made");
    }

    #[test]
    fn a_copy_is_placed_at_a_live_block_that_starts_there_and_holds_it() {
        let f = fixture(Route::Rings, 4);
        let first = f.allocate(Kind::TakenRing, 100).expect("routed");
        let second = f.allocate(Kind::TakenRing, GRANULE + 1).expect("routed");
        assert_eq!(f.region.place(first, GRANULE), Some(0));
        assert_eq!(f.region.place(second, 2 * GRANULE), Some(GRANULE as u64));
        assert_eq!(f.region.place(first, GRANULE + 1), None, "a copy larger than the block");
        assert_eq!(f.region.place(first + 16, 4096), None, "not a block's first address");
        assert_eq!(f.region.place(0x1234_0000, 4096), None, "not the region's");
        f.region.give_back(first, Stamp { started: 1, frame: 1 });
        assert_eq!(f.region.place(first, GRANULE), None, "a block freed");
    }

    #[test]
    fn the_regions_mapping_is_wanted_in_the_titles_window_on_a_64_kib_line() {
        use crate::titlebar::{DOWN_MOST, SLACK, Want, parse};
        let w = region_want(parse(Some("taken")), Route::Rings.region_bytes());
        let window = Want {
            size: 64 << 20,
            align: GRANULE,
            lowest: 1 << 32,
            end: 1 << 40,
            most: 64 << 20,
            slack: SLACK,
            hold_low: true,
            down_most: DOWN_MOST,
        };
        assert_eq!(w, window);
        assert_eq!(region_want(parse(Some("taken,slow")), 64 << 20), Want { down_most: usize::MAX, ..window });
        assert_eq!(region_want(parse(Some("taken-all")), Route::All.region_bytes()).size, 1 << 30);
    }

    #[test]
    fn the_regions_mapping_is_steered_once_plugged_and_given_with_where_it_landed() {
        use crate::titlebar::tests::{MIB, Res, one, res, state, under_the_start, unkeep};
        use crate::titlebar::{Lands as _, Want, live_holds, parse};
        use windows_sys::Win32::System::Memory::{MEM_FREE, MEM_RESERVE};
        let _one = one();
        let Some(w) = under_the_start() else { return };
        let w = Want { align: GRANULE, down_most: usize::MAX, ..w };
        let classes = parse(Some("taken,no-walk"));
        // On a 64 KiB line and off the 2 MiB lines: usable as it lands, with one mapping made.
        let at = w.end - 512 * MIB + GRANULE;
        let calls = std::cell::Cell::new(0);
        let mut said = Vec::new();
        let made = mapped_with(classes, &w, &mut |text| said.push(text), &|| None, &|each| {
            calls.set(calls.get() + 1);
            res(each, at, w.size)
        });
        let (mapped, base): (Res, usize) = made.expect("a mapping");
        assert_eq!((base, mapped.at(), calls.get()), (at, at, 1));
        assert!(said[0].starts_with("loose") && said[0].contains(": usable"), "{said:?}");
        // (How much is plugged depends on what else lies in the window.)
        assert!(said[1].starts_with("plugged "), "{said:?}");
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!((state(at), state(at + w.size), state(w.end - GRANULE)), (MEM_RESERVE, MEM_RESERVE, MEM_RESERVE));
        drop(mapped);
        unkeep();
        // A landing outside the window: no mapping is left, and the reason is given.
        let outside = w.end + (1 << 30);
        let mut said = Vec::new();
        let made = mapped_with(classes, &w, &mut |text| said.push(text), &|| None, &|each| res(each, outside, w.size));
        assert_eq!(made.err().as_deref(), Some("no usable landing in the title's address window"), "{said:?}");
        assert_eq!(state(outside), MEM_FREE);
        unkeep();
        // A heap the card's memory in use does not show: released, and its addresses plugged too.
        let mut said = Vec::new();
        let made =
            mapped_with(classes, &w, &mut |text| said.push(text), &|| Some(1000 << 20), &|each| res(each, at, w.size));
        assert_eq!(
            made.err().as_deref(),
            Some("the card's memory in use did not grow by the heap: likely in the PC's memory"),
            "{said:?}"
        );
        assert_eq!(said.iter().filter(|text| text.starts_with("plugged")).count(), 2, "{said:?}");
        assert_eq!(state(at), MEM_RESERVE, "the released mapping's addresses are plugged");
        unkeep();
        assert_eq!((state(at), live_holds()), (MEM_FREE, 0));
    }

    /// On the hardware adapter and on WARP, where each has GPU_UPLOAD heaps:
    /// a buffer placed at a block's offset of the mapped heap holds what
    /// the CPU wrote through the mapping (a copy on the card reads it
    /// back); what the card then writes into it stays on the card and is
    /// what another buffer over the same bytes holds; a CPU write after
    /// that is again what the card reads; and nothing outside the block
    /// moved. The mapping is written here and never read: what the card
    /// holds is read through copies on the card.
    #[test]
    #[ignore = "GPU: needs a D3D12 device with GPU_UPLOAD; run only when no game is running"]
    fn a_buffer_placed_in_the_region_is_the_mapped_bytes_on_the_card() {
        use crate::cardwrite::tests::{card_holds, card_writes, devices, gpu_upload, no_debug_layer_error};
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        const SIZE: u64 = 64 << 20;
        const OFFSET: u64 = 3 * GRANULE as u64;
        const LEN: u64 = GRANULE as u64;
        let pattern = |mul: usize, add: usize| -> Vec<u8> { (0..LEN as usize).map(|i| (i * mul + add) as u8).collect() };
        let mut ran = 0;
        // SAFETY: plain D3D12 calls on objects made here, each list waited for before its result is read.
        unsafe {
            for (backend, vendor, device) in devices() {
                if !gpu_upload(&device) {
                    println!("{backend} (vendor {vendor:#06x}): skipped, no GPU_UPLOAD heaps");
                    continue;
                }
                let mapped = crate::titlebar::mapped_heap(&device, SIZE, &mut |_, _| {}).expect("the mapped heap");
                let placed = |at: u64, len: u64, flags| {
                    let desc = D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: len,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        Flags: flags,
                        ..Default::default()
                    };
                    let mut buffer: Option<ID3D12Resource> = None;
                    device
                        .CreatePlacedResource(mapped.heap(), at, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer)
                        .expect("a buffer placed in the heap");
                    buffer.expect("the placed buffer")
                };
                // The block's buffer, as a taken buffer's copy is: one shaders may write.
                let block = placed(OFFSET, LEN, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
                // Another over the block and a granule on each side of it.
                let around = placed(OFFSET - LEN, 3 * LEN, D3D12_RESOURCE_FLAG_NONE);
                let write = |bytes: &[u8]| {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.data.add(OFFSET as usize), bytes.len());
                    crate::cardwrite::fence();
                };
                let sides = |what: &str| {
                    let seen = card_holds(&device, &around, 0, 3 * LEN);
                    let (before, rest) = seen.split_at(LEN as usize);
                    let (inside, after) = rest.split_at(LEN as usize);
                    assert!(before.iter().chain(after).all(|&b| b == 0), "{backend}: {what}: bytes outside the block moved");
                    inside.to_vec()
                };
                // The CPU writes the block through the region's mapping; a copy on the card reads it back.
                let cpu = pattern(7, 3);
                write(&cpu);
                assert!(card_holds(&device, &block, 0, LEN) == cpu, "{backend}: the card did not read what the CPU wrote");
                assert!(sides("after the CPU's write") == cpu, "{backend}: a second buffer over the block holds other bytes");
                // The card writes the block: seen through the other buffer over the same bytes.
                let card = pattern(13, 5);
                card_writes(&device, &block, 0, &card);
                assert!(sides("after the card's write") == card, "{backend}: the card's write is not in the heap's bytes");
                // The CPU writes it again: the card reads the new bytes.
                let again = pattern(3, 1);
                write(&again);
                assert!(card_holds(&device, &block, 0, LEN) == again, "{backend}: the card did not read the second write");
                assert!(sides("after the second write") == again, "{backend}");
                no_debug_layer_error(backend, &device);
                println!("{backend} (vendor {vendor:#06x}): a buffer placed in the mapped heap and the mapping are the same bytes");
                ran += 1;
            }
        }
        assert!(ran > 0, "no device with GPU_UPLOAD heaps");
    }

    /// The region's memory is written, never read: outside the tests this
    /// file touches it in one place, the zeroing of a block handed out, and
    /// a store fence follows before the block is given to anyone.
    #[test]
    fn the_regions_memory_is_only_written_here() {
        let code = code();
        assert_eq!(code.matches("unsafe {").count(), 1, "one unsafe block: the zeroing");
        let zeroed = code.find("unsafe { std::ptr::write_bytes((self.base + at) as *mut u8, 0, len) };").expect("the zeroing");
        let fenced = code.find("crate::cardwrite::fence();").expect("the fence");
        let given = code.find("Some(self.base + at)").expect("the block is given");
        assert!(zeroed < fenced && fenced < given);
        for read in ["*const u8", "from_raw_parts", "copy_nonoverlapping", ".read()", "read_volatile", "read_unaligned", ".data"] {
            assert!(!code.contains(read), "`{read}`: the region's mapping is not to be read or handed out");
        }
    }

    #[test]
    fn figures_line_gives_the_region_and_the_fallbacks() {
        let f = fixture(Route::Rings, 4);
        f.allocate(Kind::TakenRing, 100);
        assert_eq!(
            figures_line(4 * GRANULE, f.region.figures(), f.region.counts()),
            "title rebar region of 0 MiB: 1 buffers in 0.06 MiB of blocks (0.00 MiB asked), 0.19 MiB free (largest \
             0.19 MiB), 0.00 MiB resting; since the start 1 routed (0.00 MiB), 0 released; left to the title's heap: 0 \
             region full, 0 no token; 0 region addresses that reached a free with no live block (expected 0)"
        );
    }
}
