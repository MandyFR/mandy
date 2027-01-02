//! The queue that puts memory behind the card's addresses ([`Mapper`]).
//!
//! `UpdateTileMappings` is work of a queue, done some 0.1 ms after it was asked for. Nobody waits for it here: the processor writes through a
//! heap's own address, and what the card does at the new place stands in lists that are submitted later. So whoever submits lists lets their
//! queue wait on the card for what was mapped until then ([`Mapper::before`]), which as a rule is done long before.
//!
//! To ask the queue takes 20 to 40 microseconds, for one tile or for a hundred, and to be told when it is done as long again. When a street comes into sight
//! a thousand buffers do, all at once. So what is asked for is only written down ([`Mapper::map`]), and goes to the queue in one go: a moment later, by a
//! thread that does nothing else ([`Mapper::work`]). Whoever submits lists does not stand still for that thread: a queue may wait for a value of the fence
//! that nobody has asked for yet. So it only wakes the thread. (It did it itself before that, or stood behind the thread's calls. 7 of 100 long
//! frames on players' PCs had more than 5 ms in handing lists over, which was that and the driver's own call.)
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
use windows::core::Interface;

use super::asked as asks;
use super::carry::Carrier;
use super::mirror::Mirror;
use super::queues::Queue;
use super::stood::soon;
use crate::d3d::err;
use crate::engine::order::above_the_rest;

/// Tiles in a row: where they lie in the buffer, which of the heap's they are, and how many.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Row {
    pub(super) to: u32,
    pub(super) from: u32,
    pub(super) tiles: u32,
}

/// So long others may come with the first, before the thread goes to the queue with them, unless lists are submitted ([`Pending::wanted`]).
const GATHER: Duration = Duration::from_micros(200);

/// A row as it was asked for.
struct Asked {
    buffer: ID3D12Resource,
    heap: Option<ID3D12Heap>,
    row: Row,
}

/// What the queue has not been told yet.
struct Pending {
    rows: Vec<Asked>,
    /// The fence is given this behind them.
    value: u64,
    /// The thread that goes to the queue sleeps until somebody wakes it.
    asleep: bool,
    /// The card waits for them: the thread goes at once.
    wanted: bool,
}

/// See the module.
pub(crate) struct Mapper {
    queue: Queue,
    fence: ID3D12Fence,
    pending: Mutex<Pending>,
    /// There is something for the thread.
    some: Condvar,
    /// (One batch after the other, and the fence's values go up.)
    telling: Mutex<()>,
    /// Somebody is in [`Mapper::work`].
    works: AtomicBool,
    /// The last value the queue was asked for.
    told: AtomicU64,
    calls: AtomicU64,
    asked: AtomicU64,
    waits: AtomicU64,
    /// The last value a queue was told to wait for, and how far the card was at the last look: for the report on a lost one, whose fences say that all is done.
    waited: AtomicU64,
    seen: AtomicU64,
    /// Who copies what the processor writes for the card, where it cannot write there itself.
    carrier: Option<Carrier>,
    /// A tile of noughts for places nothing is at, on a Mac: D3DMetal leaves them as they were when it is told that nothing is there, so they went on
    /// showing memory that others have by then, or nobody. (The way WinMac does it for its own windows. What is written there is not lost, though: it
    /// is seen in all such places.)
    noughts: Option<ID3D12Heap>,
}

// SAFETY: D3D12 queues and fences are free-threaded.
unsafe impl Send for Mapper {}
// SAFETY: as above.
unsafe impl Sync for Mapper {}

/// The calls that give the final mappings, grouped by buffer and heap. Each call uses the
/// request that owns its first surviving tile. Later requests win at overlapping destinations.
fn calls(rows: &[(usize, usize, Row)]) -> Vec<(usize, Vec<Row>)> {
    if rows.is_empty() {
        return Vec::new();
    }
    if let &[(_, heap, mut row)] = rows {
        if row.tiles == 0 {
            return Vec::new();
        }
        if heap == 0 {
            row.from = 0;
        }
        return vec![(0, vec![row])];
    }

    // Keep the simple tile sort when it needs at most as many entries as range endpoints.
    let tiles: u64 = rows.iter().map(|r| u64::from(r.2.tiles)).sum();
    if tiles <= 2 * rows.len() as u64 {
        return short_rows(rows, tiles as usize);
    }

    let mut spans = Vec::with_capacity(rows.len());
    for (n, &(_, _, row)) in rows.iter().enumerate() {
        if row.tiles != 0 {
            spans.push((n, row));
        }
    }
    spans.sort_unstable_by_key(|&(n, r)| (rows[n].0, r.to));
    // Sorted starts make adjacent pairs enough to detect any overlap on a buffer.
    if spans.windows(2).any(|w| {
        let ((n, r), (m, s)) = (w[0], w[1]);
        rows[n].0 == rows[m].0 && s.to - r.to < r.tiles
    }) {
        spans = visible_ranges(rows, &spans);
    }

    // A stable sort keeps destinations in order within each call.
    let key = |&(n, _): &(usize, Row)| (rows[n].0, rows[n].1);
    spans.sort_by_key(key);
    spans.chunk_by(|a, b| key(a) == key(b)).map(|some| {
        let n = some[0].0;
        let nothing = rows[n].1 == 0;
        let mut whole: Vec<Row> = Vec::new();
        for &(_, mut r) in some {
            if nothing {
                r.from = 0;
            }
            if let Some(last) = whole.last_mut()
                && last.to.checked_add(last.tiles) == Some(r.to)
                && (nothing || last.from.checked_add(last.tiles) == Some(r.from))
                && let Some(tiles) = last.tiles.checked_add(r.tiles)
            {
                last.tiles = tiles;
            } else {
                whole.push(r);
            }
        }
        (n, whole)
    }).collect()
}

/// Sweep in destination order. Between row starts and ends, the latest active request wins.
/// Use wide exclusive ends so the last tile can be u32::MAX.
fn visible_ranges(rows: &[(usize, usize, Row)], spans: &[(usize, Row)]) -> Vec<(usize, Row)> {
    let mut result = Vec::with_capacity(spans.len());
    // Request indices also give the priority. The heap drains before the next buffer.
    let mut active = BinaryHeap::new();
    for mut starts in spans.chunk_by(|a, b| rows[a.0].0 == rows[b.0].0) {
        let mut at = 0;
        while !starts.is_empty() || !active.is_empty() {
            if active.is_empty() {
                at = u64::from(starts[0].1.to);
            }
            while let Some(&(n, r)) = starts.first() && u64::from(r.to) == at {
                active.push(n);
                starts = &starts[1..];
            }
            let &n = active.peek().expect("a covering row");
            let (_, heap, r) = rows[n];
            let end = u64::from(r.to) + u64::from(r.tiles);
            if end <= at {
                // A newer row may have hidden this one's end.
                active.pop();
                continue;
            }
            let next = starts.first().map_or(end, |s| end.min(u64::from(s.1.to)));
            let from = if heap == 0 { 0 } else { r.from + (at - u64::from(r.to)) as u32 };
            result.push((n, Row { to: at as u32, from, tiles: (next - at) as u32 }));
            at = next;
            if at == end {
                active.pop();
            }
        }
    }
    result
}

/// For short rows keep the last request per destination without tracking active ranges.
fn short_rows(rows: &[(usize, usize, Row)], count: usize) -> Vec<(usize, Vec<Row>)> {
    let mut tiles = Vec::with_capacity(count);
    for (n, &(buffer, heap, r)) in rows.iter().enumerate() {
        let from = if heap == 0 { 0 } else { r.from };
        tiles.extend((0..r.tiles).map(|i| (buffer, r.to + i, Reverse(n), from + i)));
    }
    tiles.sort_unstable();
    tiles.dedup_by_key(|t| (t.0, t.1));
    let heap = |t: &(usize, u32, Reverse<usize>, u32)| rows[t.2.0].1;
    // (Places stay in their order.)
    tiles.sort_by_key(|t| (t.0, heap(t)));
    let of_a_call = tiles.chunk_by(|a, b| a.0 == b.0 && heap(a) == heap(b));
    let whole = |some: &[(usize, u32, Reverse<usize>, u32)]| {
        let nothing = heap(&some[0]) == 0;
        let in_a_row = some.chunk_by(|a, b| a.1 + 1 == b.1 && (nothing || a.3.checked_add(1) == Some(b.3)));
        (some[0].2.0, in_a_row.map(|r| Row { to: r[0].1, from: if nothing { 0 } else { r[0].3 }, tiles: r.len() as u32 }).collect())
    };
    of_a_call.map(whole).collect()
}

/// Keep every slice alive until the queue has consumed it. Small groups fit on the stack.
/// Unmapping takes one NULL range covering all regions, with no heap offsets.
fn with_mapping(
    rows: &[Row],
    mapped: bool,
    send: impl FnOnce(&[D3D12_TILED_RESOURCE_COORDINATE], &[D3D12_TILE_REGION_SIZE], Option<&[u32]>, &[u32]),
) {
    let start = |r: &Row| D3D12_TILED_RESOURCE_COORDINATE { X: r.to, ..Default::default() };
    let size = |r: &Row| D3D12_TILE_REGION_SIZE { NumTiles: r.tiles, ..Default::default() };
    const SMALL: usize = 8;
    let n = rows.len();
    if n <= SMALL {
        let mut starts = [D3D12_TILED_RESOURCE_COORDINATE::default(); SMALL];
        let mut sizes = [D3D12_TILE_REGION_SIZE::default(); SMALL];
        let mut from = [0; SMALL];
        let mut tiles = [0; SMALL];
        for (i, r) in rows.iter().enumerate() {
            starts[i] = start(r);
            sizes[i] = size(r);
            from[i] = r.from;
            tiles[i] = r.tiles;
        }
        if mapped {
            send(&starts[..n], &sizes[..n], Some(&from[..n]), &tiles[..n]);
        } else {
            send(&starts[..n], &sizes[..n], None, &[tiles[..n].iter().sum()]);
        }
        return;
    }
    let starts: Vec<_> = rows.iter().map(start).collect();
    let sizes: Vec<_> = rows.iter().map(size).collect();
    if mapped {
        let (from, tiles): (Vec<_>, Vec<_>) = rows.iter().map(|r| (r.from, r.tiles)).unzip();
        send(&starts, &sizes, Some(&from), &tiles);
    } else {
        send(&starts, &sizes, None, &[rows.iter().map(|r| r.tiles).sum()]);
    }
}

impl Mapper {
    pub(crate) fn new(device: &ID3D12Device) -> Result<Arc<Mapper>, String> {
        Mapper::made(device, None)
    }

    /// One that has what the processor writes copied to the card, too ([`Self::carry`]).
    pub(super) fn with_copies(device: &ID3D12Device) -> Result<Arc<Mapper>, String> {
        Mapper::made(device, Some(Carrier::new(device)?))
    }

    fn made(device: &ID3D12Device, carrier: Option<Carrier>) -> Result<Arc<Mapper>, String> {
        // SAFETY: plain creations.
        let (queue, fence) = unsafe {
            let queue = Queue::of_kind(device, D3D12_COMMAND_LIST_TYPE_COPY).map_err(err("the mapping queue"))?;
            (queue, device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("the mapping fence"))?)
        };
        let mut noughts: Option<ID3D12Heap> = None;
        if crate::panels::on_mac() {
            // (Zeroed, as heaps are unless one asks otherwise.)
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: D3D12_TILED_RESOURCE_TILE_SIZE_IN_BYTES.into(),
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                ..Default::default()
            };
            // SAFETY: a plain creation.
            unsafe { device.CreateHeap(&desc, &mut noughts) }.map_err(err("a tile of noughts"))?;
            noughts.iter().for_each(|heap| super::ours::counted(super::ours::Kind::Heaps, heap, desc.SizeInBytes));
        }
        let made = Arc::new(Mapper {
            queue,
            fence,
            pending: Mutex::new(Pending { rows: Vec::new(), value: 1, asleep: false, wanted: false }),
            some: Condvar::new(),
            telling: Mutex::new(()),
            works: AtomicBool::new(false),
            told: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            asked: AtomicU64::new(0),
            waits: AtomicU64::new(0),
            waited: AtomicU64::new(0),
            seen: AtomicU64::new(0),
            carrier,
            noughts,
        });
        #[cfg(test)]
        tests::ALL.lock().unwrap_or_else(|e| e.into_inner()).push((Interface::as_raw(device) as usize, Arc::downgrade(&made)));
        Ok(made)
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Shows tiles of a heap in a reserved buffer, for lists that are submitted from now on. Without a heap nothing is there: it reads as noughts, and what
    /// is written there is lost.
    pub(super) fn map(&self, buffer: &ID3D12Resource, heap: Option<&ID3D12Heap>, rows: &[Row]) {
        if rows.is_empty() {
            return;
        }
        let mut p = self.pending();
        p.rows.extend(rows.iter().map(|&row| Asked { buffer: buffer.clone(), heap: heap.cloned(), row }));
        let asleep = std::mem::take(&mut p.asleep);
        drop(p);
        self.asked.fetch_add(rows.len() as u64, Relaxed);
        if asleep {
            self.some.notify_one();
        }
    }

    /// Everything mapped so far is so once the fence has come to this value ([`Self::done`]).
    pub(super) fn sent(&self) -> u64 {
        let p = self.pending();
        p.value - u64::from(p.rows.is_empty())
    }

    /// Tells the queue of what it does not know yet.
    pub(super) fn tell(&self) -> Result<(), String> {
        let _one = self.telling.lock().unwrap_or_else(|e| e.into_inner());
        let (asked, value) = {
            let mut p = self.pending();
            if p.rows.is_empty() {
                return Ok(());
            }
            p.value += 1;
            p.wanted = false;
            (std::mem::take(&mut p.rows), p.value - 1)
        };
        let heap = |a: &Asked| a.heap.as_ref().map_or(0, |h| h.as_raw() as usize);
        let rows: Vec<_> = asked.iter().map(|a| (a.buffer.as_raw() as usize, heap(a), a.row)).collect();
        const TILE: u64 = 64 << 10;
        let bytes = rows.iter().map(|(.., row)| u64::from(row.tiles) * TILE).sum();
        let call = asks::begins(asks::What::Mapped, "addresses", bytes);
        for (n, rows) in calls(&rows) {
            self.call(&asked[n].buffer, asked[n].heap.as_ref(), &rows);
        }
        // SAFETY: our queue and fence.
        let done = unsafe { crate::d3d::signal(&self.queue, &self.fence, value) }.map_err(err("the mapping's signal"));
        self.told.store(value, Release);
        drop(call);
        asks::follows(asks::What::Mapped, "addresses", bytes, &self.fence, value);
        done
    }

    /// What is asked for from now on is done behind what these fences say, and behind all that was asked for before. For one who sees to it that no queue is
    /// given anything meanwhile ([`super::recorder::Lists::between`]): a list that is given in between could wait for this queue, and this queue for that list.
    pub(super) fn goes_behind(&self, fences: &[(ID3D12Fence, u64)]) -> Result<(), String> {
        self.tell()?;
        for (fence, value) in fences {
            // SAFETY: fences of the same device; a plain query.
            unsafe {
                if fence.GetCompletedValue() < *value {
                    self.queue.Wait(fence, *value).map_err(err("a wait for the lists before a mapping"))?;
                }
            }
        }
        Ok(())
    }

    fn call(&self, buffer: &ID3D12Resource, heap: Option<&ID3D12Heap>, rows: &[Row]) {
        with_mapping(rows, heap.is_some() || self.noughts.is_some(), |starts, sizes, from, tiles| {
            let nothing = D3D12_TILE_RANGE_FLAG_NULL;
            // (With the tile of noughts each row shows that one all along: the rows of nothing are from tile 0.)
            let one = vec![D3D12_TILE_RANGE_FLAG_REUSE_SINGLE_TILE; if heap.is_none() && self.noughts.is_some() { rows.len() } else { 0 }];
            let flags = if from.is_none() { Some(&raw const nothing) } else { (!one.is_empty()).then_some(one.as_ptr()) };
            // SAFETY: tiles inside the caller's buffer and heap. The slices live through the call.
            unsafe {
                self.queue.UpdateTileMappings(
                    buffer,
                    starts.len() as u32,
                    Some(starts.as_ptr()),
                    Some(sizes.as_ptr()),
                    heap.or(self.noughts.as_ref()),
                    tiles.len() as u32,
                    flags,
                    from.map(<[u32]>::as_ptr),
                    Some(tiles.as_ptr()),
                    D3D12_TILE_MAPPING_FLAG_NONE,
                );
            }
        });
        self.calls.fetch_add(1, Relaxed);
    }

    /// Goes to the queue with what is asked for, a moment after the first, until the process ends. (Where nobody is in here that happens when lists are
    /// submitted.)
    pub(crate) fn work(&self) {
        /// (Whoever submits lists does it again if the thread ends after all.)
        struct Works<'a>(&'a AtomicBool);
        impl Drop for Works<'_> {
            fn drop(&mut self) {
                self.0.store(false, Release);
            }
        }
        // SAFETY: this thread. (The card stands still for what it does, and that is short: it goes before the engine's threads, which spin.)
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), above_the_rest()) };
        self.works.store(true, Release);
        let _works = Works(&self.works);
        loop {
            let mut p = self.pending();
            while p.rows.is_empty() {
                p.asleep = true;
                p = self.some.wait(p).unwrap_or_else(|e| e.into_inner());
            }
            p.asleep = false;
            drop(self.some.wait_timeout_while(p, GATHER, |p| !p.wanted).unwrap_or_else(|e| e.into_inner()));
            if let Err(why) = self.tell() {
                // (The device is gone. Whoever submits lists says so.)
                tracing::warn!(why, "PC renderer: no memory is put behind the card's addresses");
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }

    /// How far the card is. (One that is gone says it is through with everything.)
    pub(super) fn done(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.fence.GetCompletedValue() }
    }

    /// Waits until everything asked for so far is done: before a buffer or a heap of it goes.
    pub(super) fn settle(&self) {
        let _ = self.tell();
        let n = self.told.load(Acquire);
        if self.done() < n {
            // SAFETY: our fence; without an event the call returns when it has come so far.
            let _ = unsafe { self.fence.SetEventOnCompletion(n, Default::default()) };
        }
        if let Some(c) = &self.carrier {
            c.settle();
        }
    }

    /// The same for good: all heaps behind the buffers go.
    pub(super) fn end(&self) {
        if let Some(c) = &self.carrier {
            c.end();
        }
        self.settle();
    }

    /// The fence's value behind all that was asked for before, which is on its way to the queue.
    fn hurried(&self) -> Result<u64, String> {
        if !self.works.load(Acquire) {
            self.tell()?;
            return Ok(self.told.load(Acquire));
        }
        let mut p = self.pending();
        if p.rows.is_empty() {
            return Ok(p.value - 1);
        }
        // (Awake it may be in its moment, or on its way with those before.)
        let first = !std::mem::replace(&mut p.wanted, true);
        p.asleep = false;
        let n = p.value;
        drop(p);
        if first {
            self.some.notify_one();
        }
        Ok(n)
    }

    /// Lists sent to `queue` from now on find all memory that was asked for before, and in it what the processor wrote.
    pub(crate) fn before(&self, queue: &ID3D12CommandQueue) -> Result<(), String> {
        if let Some(c) = &self.carrier {
            c.before(queue, |own| self.mapped(own))?;
        }
        self.mapped(queue)
    }

    /// The bytes at `from` are copied to byte `at` of `to`, which is title address `address`: lists that are submitted from now on find them there.
    ///
    /// # Safety
    /// `from` is readable for `len` bytes, and `to` has memory behind as many from `at` on, or was asked for it.
    pub(super) unsafe fn carry(&self, to: &ID3D12Resource, at: u64, address: u64, from: *const u8, len: u64) -> Result<(), String> {
        let c = self.carrier.as_ref().ok_or("nobody copies what the processor writes")?;
        // SAFETY: the caller's.
        if unsafe { c.put(to, at, address, from, len) }? {
            c.send(|own| self.mapped(own))?;
        }
        Ok(())
    }

    /// What is marked there goes to the card with the next lists. (Nowhere without copies.)
    pub(super) fn mirrors(&self, mirrors: Vec<Mirror>) {
        if let Some(c) = &self.carrier {
            c.mirrors(mirrors);
        }
    }

    /// The engine's processor says a word: `true` if it gets its value from the card, behind what is on its way there.
    pub(super) fn says(&self, word: &ID3D12Fence, value: u64) -> bool {
        // (If that fails the device is gone, and the next call says it.)
        self.carrier.as_ref().is_some_and(|c| c.say(word, value, |own| self.mapped(own)).unwrap_or(false))
    }

    /// Sends all that the processor wrote before. [`Self::is_there`] says of the number whether the card has it. (Without copies it always has.)
    pub(super) fn copies_sent(&self) -> u64 {
        // (If that fails the device is gone, and the next call says it.)
        self.carrier.as_ref().map_or(0, |c| c.sent(|own| self.mapped(own)).unwrap_or(0))
    }

    /// The queue such copies go on.
    #[cfg(test)]
    pub(super) fn copies_queue(&self) -> Option<&Queue> {
        self.carrier.as_ref().map(|c| c.queue())
    }

    pub(super) fn is_there(&self, n: u64) -> bool {
        self.carrier.as_ref().is_none_or(|c| c.is_there(n))
    }

    /// Sends such copies a moment after they were asked for, until the process ends. (At once back where there are none.)
    pub(crate) fn work_copies(&self) {
        if let Some(c) = &self.carrier {
            c.work(|own| self.mapped(own));
        }
    }

    /// Lets `queue` wait for the memory alone.
    fn mapped(&self, queue: &ID3D12CommandQueue) -> Result<(), String> {
        let n = self.hurried()?;
        if self.done() >= n {
            return Ok(());
        }
        self.waits.fetch_add(1, Relaxed);
        self.waited.fetch_max(n, Relaxed);
        // SAFETY: a queue of the same device; the signal for the value is on ours already, or the thread that puts it there is on its way. (A device that
        // is gone lets nobody wait.)
        unsafe { queue.Wait(&self.fence, n) }.map_err(err("a wait for mappings"))
    }

    /// Sees how far the card is now, for [`Self::before_the_loss`]. `false`: it is gone, and what was seen before counts.
    pub(super) fn look(&self) -> bool {
        let done = self.done();
        // (All ones: it is gone.)
        let there = done != u64::MAX;
        if there {
            self.seen.fetch_max(done, Relaxed);
        }
        there
    }

    /// For the report on a lost card: how far this was at the last look, and whether a queue was told to wait for more.
    pub(super) fn before_the_loss(&self) -> String {
        let (there, waited) = (self.seen.load(Relaxed), self.waited.load(Relaxed));
        match waited > there {
            true => format!("there after {there} times, and a queue was told to wait until it is after {waited} (that may have come since)"),
            false => format!("there after {there} times, and no queue waited for more"),
        }
    }

    /// Whether lists may stand for want of what is asked for here, for a game that stands still. (Nobody is waited for.)
    pub(super) fn how_far(&self) -> String {
        let far = |what: &str, asked: u64, there: u64| match there >= asked {
            true => format!("{what}: all it was asked for is there"),
            false => format!("{what}: asked for {asked} times, there after {there} of them: lists given since then wait for it"),
        };
        // (A queue may wait for what our thread has not handed over yet ([`Self::hurried`]): so it is what was asked for that counts, not what was handed over.)
        let (there, handed_over) = (self.done(), self.told.load(Acquire));
        let what = "memory behind addresses";
        let mapped = match soon(&self.pending).map(|p| p.value - u64::from(p.rows.is_empty())) {
            None => format!("{what}: how often it was asked for is not said, another thread has the books; it is there after {there} times"),
            Some(asked) if there < asked && handed_over < asked => format!("{}; our own thread has handed over {handed_over} of them", far(what, asked, there)),
            Some(asked) => far(what, asked, there),
        };
        self.carrier.as_ref().map_or_else(|| mapped.clone(), |c| {
            let [asked, there] = c.how_far();
            format!("{mapped}; {}", far("copies of what the processor wrote", asked, there))
        })
    }

    pub(crate) fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!("mappings: {} rows in {} calls behind {} signals; a queue waited for them {} times", n(&self.asked), n(&self.calls), n(&self.told), n(&self.waits))
            + &self.carrier.as_ref().map_or(String::new(), |c| format!("; {}", c.line()))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Weak;

    use super::super::space::buffer_desc;
    use super::super::testgpu::Gpu;
    use super::*;

    /// Every mapper there is, with its device.
    pub(super) static ALL: Mutex<Vec<(usize, Weak<Mapper>)>> = Mutex::new(Vec::new());

    /// The tests' lists run on queues of their own. Those wait for the mappers of their device, as the renderer's do for theirs.
    pub(in super::super) fn before(device: &ID3D12Device, queue: &ID3D12CommandQueue) {
        let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|(_, m)| m.strong_count() > 0);
        for m in all.iter().filter(|(d, _)| *d == device.as_raw() as usize).filter_map(|(_, m)| m.upgrade()) {
            m.before(queue).expect("a wait");
        }
    }

    /// Lists wait for the memory behind the addresses they use. Whether that is what holds them up is told, also while a thread stands with the books.
    #[test]
    fn what_the_card_has_not_mapped_yet_is_said() {
        let Some(gpu) = Gpu::get() else { return };
        let m = Mapper::new(&gpu.device).unwrap();
        assert_eq!(m.how_far(), "memory behind addresses: all it was asked for is there");
        let gate = stands(&m, &gpu.device, 7);
        // A queue may wait for what our own thread has not given the card yet: it stands in the driver, say.
        m.told.store(6, Release);
        let ours = "memory behind addresses: asked for 7 times, there after 0 of them: lists given since then wait for it; our own thread has handed over 6 of them";
        let said = [m.how_far()];
        m.told.store(7, Release);
        let card = "memory behind addresses: asked for 7 times, there after 0 of them: lists given since then wait for it";
        let said = [said[0].clone(), m.how_far()];
        let books = m.pending();
        let not_said = std::thread::scope(|s| s.spawn(|| m.how_far()).join().unwrap());
        drop(books);
        // SAFETY: ours.
        unsafe { gate.Signal(1) }.unwrap();
        m.settle();
        assert_eq!(said, [ours, card]);
        assert_eq!(not_said, "memory behind addresses: how often it was asked for is not said, another thread has the books; it is there after 0 times");
        assert_eq!(m.how_far(), "memory behind addresses: all it was asked for is there");
    }

    /// From here on `m` has asked for memory `times` times, and the card has none of it until the fence says 1.
    pub(in super::super) fn stands(m: &Mapper, device: &ID3D12Device, times: u64) -> ID3D12Fence {
        // SAFETY: a fence and a queue of one device; the queue waits until the processor says so.
        let gate = unsafe {
            let gate: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            m.queue.Wait(&gate, 1).unwrap();
            m.queue.Signal(&m.fence, times).unwrap();
            gate
        };
        m.pending().value = times + 1;
        m.told.store(times, Release);
        gate
    }

    /// For a card that is lost it is said as it was at the last look, with what a queue was told to wait for. One that waited for what came is no more said to wait.
    #[test]
    fn what_a_queue_waited_for_is_known_from_the_last_look() {
        // (Alone: the lists of a test beside it wait for every mapper of their device, [`before`], and that would be told here.)
        let Some(gpu) = Gpu::alone() else { return };
        let m = Mapper::new(&gpu.device).unwrap();
        m.look();
        m.before(&gpu.queue).unwrap();
        let none = m.before_the_loss();
        let gate = stands(&m, &gpu.device, 7);
        m.look();
        // (Asked for, and no list went since.)
        let asked = m.before_the_loss();
        m.before(&gpu.queue).unwrap();
        m.look();
        let waits = m.before_the_loss();
        // SAFETY: ours.
        unsafe { gate.Signal(1) }.unwrap();
        m.settle();
        let not_looked = m.before_the_loss();
        m.look();
        assert_eq!([none, asked], ["there after 0 times, and no queue waited for more"; 2]);
        assert_eq!([waits, not_looked], ["there after 0 times, and a queue was told to wait until it is after 7 (that may have come since)"; 2]);
        assert_eq!(m.before_the_loss(), "there after 7 times, and no queue waited for more");
    }

    /// What is on its way behind addresses is among all that Windows was asked for, until the card has it.
    #[test]
    fn memory_on_its_way_behind_addresses_is_noted_as_asked_for() {
        let Some(gpu) = Gpu::get() else { return };
        let m = Mapper::new(&gpu.device).unwrap();
        let field = super::super::field::Field::new(&gpu.device, &m, 64 << 20, false, false).expect("a field");
        // SAFETY: a fence and a queue of one device; the queue waits until the processor says so.
        let gate = unsafe {
            let gate: ID3D12Fence = gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            m.queue.Wait(&gate, 1).unwrap();
            gate
        };
        let piece = field.take(3 << 20);
        let told = m.tell();
        let on_its_way = asks::tests::open_behind(&m.fence);
        // SAFETY: ours.
        unsafe { gate.Signal(1) }.unwrap();
        m.settle();
        assert!(piece.is_ok() && told.is_ok());
        // (One go, or two: a test beside this one that submits has every mapper of the card say what it has, [`ALL`], maybe between the two blocks.)
        assert!(matches!(on_its_way, (1 | 2, 0x40_0000)), "two blocks of 2 MiB: {on_its_way:?}");
        assert_eq!(asks::tests::open_behind(&m.fence), (0, 0));
    }

    #[test]
    fn many_rows_become_few_calls() {
        let row = |to, from, tiles| Row { to, from, tiles };
        // Two buffers, three heaps. Neighbours become one row, however they were asked for.
        let asked = [(1, 7, row(5, 30, 1)), (1, 8, row(9, 0, 1)), (2, 7, row(5, 1, 1)), (1, 7, row(4, 29, 1)), (1, 7, row(6, 31, 2)), (1, 7, row(20, 3, 1))];
        assert_eq!(calls(&asked), [(3, vec![row(4, 29, 4), row(20, 3, 1)]), (1, vec![row(9, 0, 1)]), (2, vec![row(5, 1, 1)])]);
        // The last word on a place counts, also where it is in the middle of a row, and that nothing is there.
        let asked = [(1, 7, row(10, 0, 8)), (1, 0, row(12, 0, 3)), (1, 9, row(13, 5, 1)), (1, 0, row(17, 0, 1)), (1, 0, row(18, 0, 1))];
        let told = [(1, vec![row(12, 0, 1), row(14, 0, 1), row(17, 0, 2)]), (0, vec![row(10, 0, 2), row(15, 5, 2)]), (2, vec![row(13, 5, 1)])];
        assert_eq!(calls(&asked), told);
        assert!(calls(&[]).is_empty());
    }

    #[test]
    fn mapping_ranges_keep_the_last_writer_and_resume_at_the_right_offset() {
        let row = |to, from, tiles| Row { to, from, tiles };
        let asked = [
            (1, 2, row(4, 10, 16)),
            (1, 3, row(7, 60, 6)),
            (1, 4, row(7, 80, 2)),
            (1, 0, row(10, 0, 5)),
            (1, 2, row(17, 23, 1)),
            (2, 2, row(4, 40, 2)),
            (1, 3, row(10, 9, 0)),
        ];
        // The unmap hides the end of heap 3. Heap 2 resumes at offset 21.
        // Rewriting tile 17 with its previous mapping must not split the final row.
        assert_eq!(calls(&asked), [
            (3, vec![row(10, 0, 5)]),
            (0, vec![row(4, 10, 3), row(15, 21, 5)]),
            (1, vec![row(9, 62, 1)]),
            (2, vec![row(7, 80, 2)]),
            (5, vec![row(4, 40, 2)]),
        ]);
    }

    #[test]
    fn mapping_ranges_split_only_at_changes_and_keep_the_last_tile() {
        let row = |to, from, tiles| Row { to, from, tiles };
        let at = u32::MAX - 65535;
        let asked = [(1, 4, row(at, 0, 65536)), (1, 0, row(at + 1, 0, 65534))];
        let sorted = [(0, asked[0].2), (1, asked[1].2)];
        assert_eq!(visible_ranges(&asked, &sorted), [
            (0, row(at, 0, 1)),
            (1, row(at + 1, 0, 65534)),
            (0, row(u32::MAX, 65535, 1)),
        ]);
        assert_eq!(calls(&asked), [(1, vec![row(at + 1, 0, 65534)]), (0, vec![row(at, 0, 1), row(u32::MAX, 65535, 1)])]);
        assert_eq!(calls(&[(1, 0, row(4, 71, 32))]), [(0, vec![row(4, 0, 32)])]);
        assert!(calls(&[(1, 3, row(4, 0, 0))]).is_empty());
    }

    #[test]
    fn mapping_ranges_group_single_tiles_and_disjoint_rows_in_destination_order() {
        let row = |to, from, tiles| Row { to, from, tiles };
        let single = [
            (1, 2, row(9, 8, 1)),
            (1, 0, row(8, 0, 1)),
            (1, 2, row(8, 7, 1)),
            (2, 0, row(8, 11, 1)),
        ];
        assert_eq!(calls(&single), [(2, vec![row(8, 7, 2)]), (3, vec![row(8, 0, 1)])]);
        let disjoint = [
            (1, 0, row(5, 1, 7)),
            (1, 3, row(21, 13, 5)),
            (1, 0, row(2, 4, 3)),
            (1, 3, row(12, 4, 9)),
        ];
        assert_eq!(calls(&disjoint), [(2, vec![row(2, 0, 10)]), (3, vec![row(12, 4, 14)])]);
    }

    #[test]
    fn mapping_ranges_keep_the_same_winner_across_the_short_row_cutoff() {
        let row = |to, from, tiles| Row { to, from, tiles };
        // Three, four or five tiles in two requests. An unmap always wins the first two.
        for tiles in 1..=3 {
            let asked = [(1, 2, row(2, 8, tiles)), (1, 0, row(2, u32::MAX, 2))];
            let mut expected = vec![(1, vec![row(2, 0, 2)])];
            if tiles == 3 {
                expected.push((0, vec![row(4, 10, 1)]));
            }
            assert_eq!(calls(&asked), expected);
        }
    }

    #[test]
    fn mapping_arguments_keep_every_region_but_only_one_null_range() {
        let rows: Vec<_> = (0..17).map(|i| Row { to: 11 + 5 * i, from: 64 - 3 * i, tiles: 1 + i % 3 }).collect();
        for n in [1, 2, 7, 8, 9, 17] {
            for mapped in [false, true] {
                let mut sent = 0;
                let rows = &rows[..n];
                with_mapping(rows, mapped, |starts, sizes, from, tiles| {
                    sent += 1;
                    assert_eq!((starts.len(), sizes.len()), (n, n));
                    for (i, r) in rows.iter().enumerate() {
                        assert_eq!(starts[i], D3D12_TILED_RESOURCE_COORDINATE { X: r.to, ..Default::default() });
                        assert_eq!(sizes[i], D3D12_TILE_REGION_SIZE { NumTiles: r.tiles, ..Default::default() });
                    }
                    if mapped {
                        assert_eq!(from.unwrap(), rows.iter().map(|r| r.from).collect::<Vec<_>>());
                        assert_eq!(tiles, rows.iter().map(|r| r.tiles).collect::<Vec<_>>());
                    } else {
                        assert!(from.is_none());
                        assert_eq!(tiles, [rows.iter().map(|r| r.tiles).sum::<u32>()]);
                    }
                });
                assert_eq!(sent, 1);
            }
        }
    }

    #[test]
    fn many_rows_at_once_lie_where_they_should_and_go_again() {
        const TILE: u64 = 65536;
        let Some(gpu) = Gpu::get() else { return };
        let m = Mapper::new(&gpu.device).expect("a mapper");
        // SAFETY: plain creations.
        let (buffer, heap) = unsafe {
            let mut buffer: Option<ID3D12Resource> = None;
            gpu.device.CreateReservedResource(&buffer_desc(64 * TILE, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_COMMON, None, &mut buffer).unwrap();
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: 16 * TILE,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            gpu.device.CreateHeap(&desc, &mut heap).unwrap();
            (buffer.unwrap(), heap.unwrap())
        };
        assert_eq!((m.sent(), m.done()), (0, 0), "nothing was mapped so far");
        // Overwrite the second tile of a longer run. Aliases at 62 and 63 check that
        // tile 42 resumes at heap offset 2 and tile 41 uses the newer offset 7.
        let row = |to, from, tiles| Row { to, from, tiles };
        m.map(&buffer, Some(&heap), &[row(40, 0, 6), row(41, 7, 1), row(2, 8, 2), row(62, 2, 1), row(63, 7, 1)]);
        let n = m.sent();
        assert_eq!((n, m.done(), m.told.load(Relaxed)), (1, 0, 0), "it is only written down");
        for (tile, byte) in [(40u64, 1u8), (41, 2), (42, 3), (2, 4), (3, 5)] {
            gpu.write_buffer(&buffer, tile * TILE + 100, &[byte; 4]);
        }
        assert!(m.done() >= n && m.sent() == n, "lists have run since");
        let seen = |tile: u64| gpu.read_buffer(&buffer, tile * TILE + 100, 4)[0];
        assert_eq!([40, 41, 42, 2, 3, 62, 63, 0].map(seen), [1, 2, 3, 4, 5, 3, 2, 0]);
        m.map(&buffer, None, &[row(41, 0, 2), row(2, 0, 1)]);
        assert!(m.sent() > n);
        assert_eq!([40, 41, 42, 2, 3, 62, 63].map(seen), [1, 0, 0, 0, 5, 3, 2]);
        // In one go what counts is what was asked for last: 41 shows the fourth tile and 40 nothing. And `settle` goes to the queue itself.
        m.map(&buffer, Some(&heap), &[row(41, 1, 1), row(40, 1, 1)]);
        m.map(&buffer, None, &[row(40, 0, 2)]);
        m.map(&buffer, Some(&heap), &[row(41, 9, 1)]);
        let (n, before) = (m.sent(), m.calls.load(Relaxed));
        m.settle();
        assert_eq!((m.done(), m.sent(), m.calls.load(Relaxed) - before), (n, n, 2));
        assert_eq!([40, 41, 3].map(seen), [0, 5, 5]);
        // A thread that does nothing else takes it there soon.
        let worker = m.clone();
        std::thread::spawn(move || worker.work());
        for tile in 0..20 {
            m.map(&buffer, Some(&heap), &[row(10, tile % 4, 1)]);
            let (n, since) = (m.sent(), std::time::Instant::now());
            while m.done() < n {
                assert!(since.elapsed() < Duration::from_secs(5), "nobody went");
                std::thread::yield_now();
            }
        }
        // While it goes, lists are submitted without standing behind it, and find what they should. (All of it, whether it was told already or not.)
        assert!(m.works.load(Relaxed));
        for turn in 0..50u32 {
            let telling = m.telling.lock().unwrap();
            m.map(&buffer, Some(&heap), &[row(10, turn % 4, 1)]);
            let n = m.sent();
            m.before(&gpu.queue).expect("a wait");
            assert!(m.sent() == n && m.done() < n, "nobody could go to the queue");
            drop(telling);
            gpu.write_buffer(&buffer, 10 * TILE + 200, &[turn as u8 + 1; 4]);
            assert!(m.done() >= n);
            m.map(&buffer, Some(&heap), &[row(11, turn % 4, 1)]);
            assert_eq!(gpu.read_buffer(&buffer, 11 * TILE + 200, 4)[0], turn as u8 + 1);
        }
        println!("{}", m.line());
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }
}
