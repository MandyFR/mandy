//! Buffers close up on a card with little memory (`docs/PC_RENDER.md`, "Buffers close up").
//!
//! Any granule fits any hole, so the holes in the heaps are used up while buffers grow. But when a street is behind the player its buffers go, others lie
//! between them, and a heap of 4 MiB stays for a few granules: 371 MiB of 2076 had nothing in them on a card of 8 GB at 2560x1440, and no heap was empty.
//! So what is left in the emptiest heaps moves into the holes of the others, and those heaps go back to the card.
//!
//! An address stays what it is. Views, lists and the engine name a place in a window ([`super`]), and what changes is the tile behind it: nobody has to be
//! told. What could go wrong is that somebody reads or writes a granule while it has two places, and so:
//!
//! * **Only what the processor alone writes moves.** [`Space::card_writes`] hears of all that the card writes: views for shaders to write, what lists copy to,
//!   answers to queries. What was named so stays where it is as long as somebody holds it, and so does its heap.
//! * **The bytes are there before anything leads to them.** A queue of its own copies them, without anybody waiting. A granule the processor wrote since
//!   ([`Part::written`]) stays where it is. Nobody is in [`Space::write`] or [`Space::read`] in the moment the processor's place changes (`Space::writing`).
//! * **No list sees its place change.** That is done in a moment when none of the queues is given anything ([`Lists::between`]): the queue that maps waits for all
//!   that the card was given before, graphics and compute, and whatever it is given later waits for the mapping, as for any other.
//! * **The old place keeps its bytes** until that is done and [`FRAMES`] frames are over. Then nothing leads to the heap any more, and it goes as one that ran
//!   empty does.
//!
//! A turn moves [`MOST`] granules and comes four times a second, so it makes no long frame: the card stands still for one mapping.
use std::cmp::Reverse;
use std::time::Duration;

use super::super::queues::Queue;
use super::super::recorder::Lists;
use super::*;

/// By itself on a card with at most 10 GiB, and not under Wine, where tiles go another way; `1`: on any card. Either way only while the card's memory is short.
const SWITCH: &str = "LEONIDA_NATIVE_RENDER_CLOSE_UP";
/// So many holes stay, in granules: for the next buffers, which are not to wait for a heap. (Some 280 buffers come at once when a street comes into sight.)
const STAYS: usize = (64 << 20) / GRANULE as usize;
/// The most granules one turn moves, and heaps it empties.
const MOST: usize = (8 << 20) / GRANULE as usize;
const HEAPS: usize = 8;
/// So many heaps a turn looks into at the most, under the lock everybody waits at.
const LOOKS: usize = 16;
/// A heap with something in it that cannot move is left alone for so many frames.
const LEFT_ALONE: u64 = 1200;
/// How long a turn tries to find such a moment between two lists.
const TRIES: Duration = Duration::from_millis(100);

/// Whether they do. `said`: what the switch says; `small`: a card they do it on by themselves.
pub(super) fn wanted(said: Option<&str>, small: bool) -> bool {
    match said.map(str::trim) {
        Some("0" | "off") => false,
        Some("1" | "on") => true,
        _ => small,
    }
}

/// A granule that moves: where from, where to, and how often it was written when its bytes were looked for.
struct One {
    granule: u64,
    from: (u32, u32),
    to: (u32, u32),
    written: u32,
}

/// What one turn moves: the heaps that are to go, and all that lies in them.
pub(super) struct Turn {
    heaps: Vec<u32>,
    all: Vec<One>,
    /// The frame in which the places changed, and how far the queue that maps is then ([`Mapper::sent`]).
    changed: Option<(u64, u64)>,
}

/// Since the start.
#[derive(Default)]
pub(super) struct Counts {
    heaps: AtomicU64,
    moved: AtomicU64,
    /// Granules that were written, or went, while their bytes were copied.
    stayed: AtomicU64,
    /// Turns that found no moment between two lists.
    vain: AtomicU64,
    /// Heaps that were looked into and had something in them that cannot move.
    left: AtomicU64,
}

/// Who copies.
pub(super) struct Copier {
    queue: Queue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    value: u64,
}

// SAFETY: one thread at a time has it, by the lock it is behind ([`Space::copier`]).
unsafe impl Send for Copier {}

impl Copier {
    fn new(device: &ID3D12Device) -> Result<Copier, String> {
        let kind = D3D12_COMMAND_LIST_TYPE_COPY;
        let queue = Queue::of_kind(device, kind).map_err(err("a queue that moves buffers"))?;
        // SAFETY: plain creations; the list is closed as nobody records into it yet.
        unsafe {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).map_err(err("memory for a list that moves buffers"))?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &allocator, None).map_err(err("a list that moves buffers"))?;
            ours::recording(&allocator, &list);
            list.Close().map_err(err("a list that moves buffers"))?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("a fence for it"))?;
            Ok(Copier { queue, allocator, list, fence, value: 0 })
        }
    }

    /// Copies, and waits until the card is through with it.
    fn copy(&mut self, all: &[(ID3D12Resource, u64, ID3D12Resource, u64)]) -> Result<(), String> {
        self.value += 1;
        // SAFETY: a list of ours the card is through with; granules inside two heaps' buffers, which the caller holds.
        unsafe {
            self.allocator.Reset().map_err(err("memory for a list that moves buffers"))?;
            self.list.Reset(&self.allocator, None).map_err(err("a list that moves buffers"))?;
            for (to, to_at, from, from_at) in all {
                self.list.CopyBufferRegion(to, *to_at, from, *from_at, GRANULE);
            }
            self.list.Close().map_err(err("a list that moves buffers"))?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast().map_err(err("a list that moves buffers"))?)]);
            crate::d3d::signal(&self.queue, &self.fence, self.value).map_err(err("the signal behind it"))?;
            self.fence.SetEventOnCompletion(self.value, Default::default()).map_err(err("a wait for it"))
        }
    }
}

impl Space {
    /// The card writes these bytes, now or whenever it likes: what lies in their 64 KiB does not move ([`self`]) for as long as somebody holds it. Said before
    /// a list that does it is submitted.
    #[inline]
    pub(crate) fn card_writes(&self, address: u64, len: u64) {
        if len == 0 || !Self::holds(address, len) {
            return;
        }
        let now = self.frames() as u32 | 1 << 31;
        for g in address / GRANULE..=(address + len - 1) / GRANULE {
            let it = &self.part_of(g / PER).card_writes[(g % PER) as usize];
            if it.load(Relaxed) != now {
                it.store(now, Release);
            }
        }
    }

    /// Nobody holds the granule any more, since that frame: what comes there next is another's. (But the engine writes a buffer's views before it says that it
    /// made it, and what was said since then may be of the next.)
    pub(super) fn card_wrote(&self, g: u64, since: u64) {
        let Some(it) = self.part(g / PER).map(|p| &p.card_writes[(g % PER) as usize]) else { return };
        let said = it.load(Acquire);
        if said != 0 && said < (since as u32 | 1 << 31) {
            // (Said again in this moment: it stays.)
            let _ = it.compare_exchange(said, 0, Release, Relaxed);
        }
    }

    /// Turns, one after the other, as long as there is something to move and the card is short of memory: until the process ends.
    pub(crate) fn work_close_up(&self, lists: &dyn Lists) {
        const EVERY: Duration = Duration::from_millis(250);
        let said = std::env::var(SWITCH).ok();
        loop {
            std::thread::sleep(EVERY);
            if !wanted(said.as_deref(), card::small() && !crate::panels::on_wine()) || !card::no_stock() {
                continue;
            }
            if let Err(why) = self.close_up(lists) {
                // (As a rule the device is gone, and whoever submits lists says so.)
                tracing::warn!(why, "PC renderer: buffers do not close up any more");
                return;
            }
        }
    }

    /// One turn.
    fn close_up(&self, lists: &dyn Lists) -> Result<(), String> {
        let Some(mut turn) = self.picks() else { return Ok(()) };
        let done = self.copies_of(&turn).and_then(|()| {
            let began = Instant::now();
            loop {
                let mut done = Ok(false);
                lists.between(&mut |behind| done = self.changes(&mut turn, behind));
                if done? {
                    return Ok(());
                }
                if began.elapsed() >= TRIES {
                    self.closes.vain.fetch_add(1, Relaxed);
                    return Ok(());
                }
                std::thread::sleep(Duration::from_micros(300));
            }
        });
        if done.is_err() && turn.changed.is_some() {
            // (Halfway: nobody gets the old places or the new ones.)
            return done;
        }
        while !self.is_over(&turn) {
            std::thread::sleep(Duration::from_millis(4));
        }
        self.ends(turn);
        done
    }

    /// Whose memory a tile is: the granule.
    fn whose(&self, b: &Backing, tile: (u32, u32)) -> Option<u64> {
        let shows = b.heaps[tile.0 as usize].shows.get(tile.1 as usize)?;
        // (Every granule with memory is shown in its own window; those that begin earlier and second addresses come besides.)
        let mut own = shows.iter().filter(|&p| p.1 == 0 && b.shown.get(p) == Some(&tile)).map(|p| u64::from(p.0) * PER + u64::from(p.2));
        own.find(|g| b.places.get(g) == Some(&tile))
    }

    /// Nobody but the processor writes the granule, in [`Space::write`].
    fn is_still(&self, b: &Backing, g: u64) -> bool {
        !b.meant.contains_key(&g) && self.shown_at(g) == 0 && self.part(g / PER).is_some_and(|p| p.card_writes[(g % PER) as usize].load(Acquire) == 0)
    }

    /// Somebody holds it, and it has all its bytes. (Else it goes in a moment, or gets others.)
    fn is_whole(b: &Backing, g: u64) -> bool {
        b.held.contains_key(&g) && !b.copied.contains(&g)
    }

    fn times_written(&self, g: u64) -> u32 {
        self.part(g / PER).map_or(0, |p| p.written[(g % PER) as usize].load(Acquire))
    }

    /// All that lies in a heap, if all of it may move. Or whether that is so for long.
    fn all_still(&self, b: &Backing, n: u32) -> Result<Vec<One>, bool> {
        let heap = &b.heaps[n as usize];
        let mut all = Vec::with_capacity(heap.used as usize);
        for tile in (0..heap.shows.len() as u32).map(|t| (n, t)).filter(|tile| !b.free.contains(tile)) {
            let granule = self.whose(b, tile).filter(|&g| self.is_still(b, g)).ok_or(true)?;
            if !Self::is_whole(b, granule) {
                return Err(false);
            }
            all.push(One { granule, from: tile, to: tile, written: self.times_written(granule) });
        }
        if all.len() == heap.used as usize { Ok(all) } else { Err(true) }
    }

    /// The emptiest heaps whose buffers may all move, and holes for those in the fullest of the others. Nobody gets either until [`Self::ends`].
    fn picks(&self) -> Option<Turn> {
        let now = self.frames();
        let mut guard = self.lock();
        let b = &mut *guard;
        // (A heap less is so many granules less: its own holes, and as many as lie in it.)
        let mut more = b.free.len().checked_sub(STAYS)?;
        let may = |t: &Tiles| t.used != 0 && t.queued == 0 && !t.closing && t.left_alone <= now && !t.shows.is_empty() && t.heap.as_ref().is_some_and(|h| !h.spill);
        let mut few: Vec<(u32, u32)> = b.heaps.iter().enumerate().filter(|(_, t)| may(t)).map(|(n, t)| (t.used, n as u32)).collect();
        few.sort_unstable();
        let (mut heaps, mut all): (Vec<u32>, Vec<One>) = (Vec::new(), Vec::new());
        for &(used, n) in few.iter().take(LOOKS) {
            let tiles = b.heaps[n as usize].shows.len();
            if more < tiles || heaps.len() == HEAPS || all.len() + used as usize > MOST || used as usize * 4 > tiles * 3 {
                break;
            }
            match self.all_still(b, n) {
                Ok(its) => {
                    all.extend(its);
                    heaps.push(n);
                    more -= tiles;
                }
                Err(true) => {
                    b.heaps[n as usize].left_alone = now + LEFT_ALONE;
                    self.closes.left.fetch_add(1, Relaxed);
                }
                Err(false) => {}
            }
        }
        if heaps.is_empty() {
            return None;
        }
        for &n in &heaps {
            b.heaps[n as usize].closing = true;
            let holes: Vec<_> = b.free.range((n, 0)..(n + 1, 0)).copied().collect();
            holes.iter().for_each(|hole| _ = b.free.remove(hole));
        }
        let mut holes: Vec<(Reverse<u32>, (u32, u32))> = b.free.iter().map(|&tile| (Reverse(b.heaps[tile.0 as usize].used), tile)).collect();
        holes.sort_unstable();
        for (one, (_, tile)) in all.iter_mut().zip(holes) {
            b.free.remove(&tile);
            b.heaps[tile.0 as usize].used += 1;
            one.to = tile;
        }
        Some(Turn { heaps, all, changed: None })
    }

    /// The bytes of what moves are in both places.
    fn copies_of(&self, turn: &Turn) -> Result<(), String> {
        // (What the processor wrote goes by copies, perhaps: those are there first. What is written from now on is seen by its count.)
        let sent = self.mapper.copies_sent();
        while !self.mapper.is_there(sent) {
            std::thread::sleep(Duration::from_micros(300));
        }
        let all: Vec<_> = {
            let b = self.lock();
            let of = |tile: (u32, u32)| (b.heaps[tile.0 as usize].there()._whole.clone(), u64::from(tile.1) * GRANULE);
            turn.all.iter().map(|one| (of(one.to), of(one.from))).map(|((to, to_at), (from, from_at))| (to, to_at, from, from_at)).collect()
        };
        let mut copier = self.copier.lock().unwrap_or_else(|e| e.into_inner());
        if copier.is_none() {
            *copier = Some(Copier::new(&self.device)?);
        }
        copier.as_mut().map_or(Ok(()), |c| c.copy(&all))
    }

    /// The moment: what was neither written nor let go of meanwhile lies in its new place from now on. `behind`: the fences that say when the card is through
    /// with all it was given before. `Ok(false)`: not now, as somebody is at work on the books or writes.
    fn changes(&self, turn: &mut Turn, behind: &[(ID3D12Fence, u64)]) -> Result<bool, String> {
        // (Nobody may stand still for this: the queues are held.)
        let Ok(_nobody_writes) = self.writing.try_write() else { return Ok(false) };
        let Ok(mut guard) = self.backing.try_lock() else { return Ok(false) };
        let b = &mut *guard;
        self.mapper.goes_behind(behind)?;
        let (mut runs, now) = (Vec::new(), self.frames());
        for one in &mut turn.all {
            let g = one.granule;
            if b.places.get(&g) != Some(&one.from) || !self.is_still(b, g) || !Self::is_whole(b, g) || self.times_written(g) != one.written {
                let heap = &mut b.heaps[one.to.0 as usize];
                heap.used -= 1;
                if heap.used == 0 {
                    let entry = heap.emptied(now, one.to.0);
                    b.empty.push_back(entry);
                }
                b.free.insert(one.to);
                one.to = one.from;
                self.closes.stayed.fetch_add(1, Relaxed);
                continue;
            }
            let places = b.heaps[one.from.0 as usize].shows[one.from.1 as usize].iter().filter(|&p| b.shown.get(p) == Some(&one.from));
            let mut places: Vec<Place> = places.copied().collect();
            places.sort_unstable();
            places.dedup();
            runs.extend(places.iter().map(|p| Run { window: p.0.into(), earlier: p.1.into(), to: p.2, heap: one.to.0, from: one.to.1, tiles: 1 }));
            b.places.insert(g, one.to);
            b.heaps[one.from.0 as usize].used -= 1;
            let cpu = b.heaps[one.to.0 as usize].there().cpu;
            if cpu != 0 {
                // (Not as one that was written: its bytes are the same.)
                self.part_of(g / PER).granules[(g % PER) as usize].store(cpu + one.to.1 as usize * GRANULE as usize, Release);
            }
            self.closes.moved.fetch_add(1, Relaxed);
        }
        turn.changed = Some((now, u64::MAX));
        self.map(b, runs)?;
        turn.changed = Some((now, self.mapper.sent()));
        self.mapper.tell()?;
        Ok(true)
    }

    /// Nobody reads the old places any more.
    fn is_over(&self, turn: &Turn) -> bool {
        turn.changed.is_none_or(|(frame, sent)| self.mapper.done() >= sent && self.frames() > frame + FRAMES)
    }

    /// The heaps that are empty now go. In one where something stayed the rest is free again.
    fn ends(&self, turn: Turn) {
        let mut guard = self.lock();
        let b = &mut *guard;
        if turn.changed.is_none() {
            for one in turn.all.iter().filter(|one| one.to != one.from) {
                b.heaps[one.to.0 as usize].used -= 1;
                b.free.insert(one.to);
            }
        }
        for n in turn.heaps {
            b.heaps[n as usize].closing = false;
            if b.heaps[n as usize].used == 0 {
                if let Some(heap) = self.nothing_leads_to(b, n) {
                    b.gone.push_back((self.mapper.sent(), heap));
                    self.closes.heaps.fetch_add(1, Relaxed);
                }
                continue;
            }
            if turn.changed.is_some() {
                // (Somebody writes there now and then: not the next time at once.)
                b.heaps[n as usize].left_alone = self.frames() + LEFT_ALONE;
            }
            let (taken, holes): (Vec<_>, Vec<_>) = (0..b.heaps[n as usize].shows.len() as u32).map(|t| (n, t)).partition(|&tile| self.whose(b, tile).is_some());
            // (Else something lies there that is not known by its window: nobody else gets a place in this heap.)
            if taken.len() == b.heaps[n as usize].used as usize {
                b.free.extend(holes);
            }
        }
        drop(guard);
        self.called.notify_one();
    }

    /// For the log.
    pub(super) fn closed_up(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        let c = &self.closes;
        if n(&c.heaps) + n(&c.moved) + n(&c.left) + n(&c.vain) == 0 {
            return String::new();
        }
        format!(
            "; closed up: {} heaps went as {} MiB in them moved into holes of others ({} granules stayed, as they were written or went meanwhile; {} times a heap had something the card \
             writes in it; {} turns found no moment between two lists)",
            n(&c.heaps),
            (n(&c.moved) * GRANULE) >> 20,
            n(&c.stayed),
            n(&c.left),
            n(&c.vain)
        )
    }
}

#[cfg(test)]
#[path = "close_up_tests.rs"]
mod tests;
