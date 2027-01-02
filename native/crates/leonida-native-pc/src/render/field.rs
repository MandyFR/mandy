//! A stretch of the card's addresses that is dealt out in pieces, with memory behind those that are used ([`Field`]): the structures rays
//! are traced through, and what is kept beside them.
//!
//! A buffer takes addresses only. Memory of the card comes behind it by the block, each with a heap of its own, when a piece lies there, and
//! goes again some seconds after the last piece did. So the span can be as long as anybody ever wants, and a program that reads past a piece
//! reads nothing or something else of the same buffer, but never an address that is nobody's. Pieces are dealt out from the front, where
//! there is memory already if they fit, so what is used stays together and the blocks behind it run empty.
//!
//! On a Radeon the memory goes only while the card is short of it ([`super::rays::far`], [`goes`]).
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::w;

use super::card;
use super::mapper::{Mapper, Row};
use super::space::buffer_desc;
use crate::d3d::err;

const TILE: u64 = 64 << 10;
/// What has memory or has none: a heap. (Small, as pieces scatter: one keeps all of its block. A heap only the card sees takes 0.2 ms.)
const BLOCK: u64 = 2 << 20;
const TILES: u32 = (BLOCK / TILE) as u32;
/// Pieces begin on multiples of this, as structures have to.
pub(super) const ALIGN: u64 = 256;
/// Frames after which no list uses what was given back any more.
pub(super) const FRAMES: u64 = 6;
/// Frames a block keeps its memory with nothing in it, if that is not too long ([`card::is_done_with`]). (Whoever drives through a town comes for it
/// again at once.)
const KEPT: u64 = 300;
/// The same in time, for a card so full that so many frames take a minute and more: that is when the memory is wanted back most.
const KEPT_FOR: Duration = Duration::from_secs(5);

/// See the module. Places are counted from its beginning.
pub(super) struct Field {
    device: ID3D12Device,
    mapper: Arc<Mapper>,
    resource: ID3D12Resource,
    pub(super) va: u64,
    span: u64,
    /// Memory comes and goes by the block. (Else there is some behind all of it, always.)
    by_block: bool,
    /// Radeon cards: a block without a piece keeps its memory as long as the card has room ([`goes`]).
    stays: bool,
    books: Mutex<Books>,
}

#[derive(Default)]
struct Block {
    heap: Option<ID3D12Heap>,
    /// How many pieces with memory lie in it, wholly or in part.
    pieces: u32,
}

/// What of a piece is given back.
#[derive(Clone, Copy, PartialEq)]
struct Of {
    addresses: bool,
    memory: bool,
}

struct Books {
    /// Addresses nobody has: where they begin and how many.
    free: BTreeMap<u64, u64>,
    /// Given back in which frame: where, how much, and what of it.
    leaving: VecDeque<(u64, u64, u64, Of)>,
    blocks: Box<[Block]>,
    /// Blocks whose last piece went, in which frame and when.
    empty: VecDeque<(u64, u32, Instant)>,
    /// Memory nothing leads to any more once the mapper has come so far.
    gone: VecDeque<(u64, ID3D12Heap)>,
    /// Bytes of addresses dealt out, and blocks with memory.
    taken: u64,
    backed: u64,
}

// SAFETY: D3D12 objects are free-threaded; the rest is a mutex.
unsafe impl Send for Field {}
// SAFETY: as above.
unsafe impl Sync for Field {}

impl Drop for Field {
    fn drop(&mut self) {
        self.mapper.settle();
    }
}

/// The blocks some bytes lie in.
fn blocks_of(at: u64, bytes: u64) -> std::ops::Range<usize> {
    (at / BLOCK) as usize..((at + bytes.max(1) - 1) / BLOCK) as usize + 1
}

/// Whether the memory of a block without a piece goes. `stays`: see [`Field::stays`]; `idle`: it has been so for long ([`idle`]). (Kept for good, the most
/// a drive ever needed stayed taken, and on a full card Windows moved as much of the rest out of it. Origin: NOTICE.md.)
fn goes(stays: bool, short: bool, idle: bool, done_with: impl FnOnce() -> bool) -> bool {
    if stays { short && idle } else { idle || done_with() }
}

/// Whether a block without a piece since frame `since`, `long` ago, has been so for long. (Never before the lists that used it are over.)
fn idle(since: u64, long: Duration, now: u64) -> bool {
    since + KEPT <= now || since + FRAMES <= now && long >= KEPT_FOR
}

impl Books {
    /// Addresses for a piece: the first place that is long enough and has memory already, else the first one.
    fn addresses(&mut self, bytes: u64) -> Option<u64> {
        let fits = |(_, len): &(&u64, &u64)| **len >= bytes;
        let ready = |(at, _): &(&u64, &u64)| self.blocks.get(blocks_of(**at, bytes)).is_some_and(|b| b.iter().all(|b| b.heap.is_some()));
        // (Some thousands at the most, and few are taken in a frame.)
        let found = self.free.iter().filter(fits).find(ready).or_else(|| self.free.iter().find(fits));
        let (&at, &len) = found?;
        self.free.remove(&at);
        if len > bytes {
            self.free.insert(at + bytes, len - bytes);
        }
        self.taken += bytes;
        Some(at)
    }

    fn join(&mut self, at: u64, bytes: u64) {
        self.taken -= bytes;
        let (mut at, mut len) = (at, bytes);
        if let Some((&before, &its)) = self.free.range(..at).next_back()
            && before + its == at
        {
            self.free.remove(&before);
            (at, len) = (before, its + len);
        }
        if let Some(its) = self.free.remove(&(at + len)) {
            len += its;
        }
        self.free.insert(at, len);
    }
}

impl Field {
    /// `span` bytes of addresses, of which the last tile is never dealt out. `structures`: rays are traced through what lies in it. Memory is
    /// put behind it through `mapper`, for which queues that run lists wait; `whole`: there is some behind all of it from the start.
    pub(super) fn new(device: &ID3D12Device, mapper: &Arc<Mapper>, span: u64, structures: bool, whole: bool) -> Result<Field, String> {
        #[cfg(test)]
        let span = crate::d3d::tests::longest(span);
        let desc = buffer_desc(span, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let state = if structures { D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE } else { D3D12_RESOURCE_STATE_COMMON };
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: plain creations and a query.
        unsafe {
            if whole {
                let properties = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                device.CreateCommittedResource(&properties, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut resource).map_err(err("a field and its memory"))?;
            } else {
                device.CreateReservedResource(&desc, state, None, &mut resource).map_err(err("a field's addresses"))?;
            }
            let resource = resource.ok_or("no addresses for a field")?;
            if whole {
                super::ours::counted(super::ours::Kind::Rays, &resource, span);
            }
            // (For whoever looks at a capture.)
            let _ = resource.SetName(if structures { w!("structures for rays") } else { w!("beside the structures") });
            let books = Books {
                free: BTreeMap::from([(0, span - TILE)]),
                leaving: VecDeque::new(),
                blocks: (0..span.div_ceil(BLOCK)).map(|_| Block::default()).collect(),
                empty: VecDeque::new(),
                gone: VecDeque::new(),
                taken: 0,
                backed: 0,
            };
            let stays = super::rays::far::stays_mapped();
            Ok(Field { device: device.clone(), mapper: mapper.clone(), va: resource.GetGPUVirtualAddress(), span, resource, by_block: !whole, stays, books: Mutex::new(books) })
        }
    }

    fn lock(&self) -> MutexGuard<'_, Books> {
        self.books.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn whole(bytes: u64) -> u64 {
        bytes.max(1).next_multiple_of(ALIGN)
    }

    /// A piece of the addresses, without memory. `None`: there is none that long.
    pub(super) fn take_bare(&self, bytes: u64) -> Option<u64> {
        self.lock().addresses(Self::whole(bytes))
    }

    /// A piece with memory behind it.
    pub(super) fn take(&self, bytes: u64) -> Result<u64, String> {
        let bytes = Self::whole(bytes);
        let mut b = self.lock();
        let at = b.addresses(bytes).ok_or("a field has no piece that long")?;
        self.put_memory(&mut b, at, bytes).inspect_err(|_| b.join(at, bytes))?;
        Ok(at)
    }

    /// Memory stands behind these bytes until it is given back ([`Self::leave_memory`], once for each time).
    pub(super) fn back(&self, at: u64, bytes: u64) -> Result<(), String> {
        self.put_memory(&mut self.lock(), at, bytes)
    }

    fn put_memory(&self, b: &mut Books, at: u64, bytes: u64) -> Result<(), String> {
        let blocks = blocks_of(at, bytes);
        if blocks.end > b.blocks.len() {
            return Err("past the end of a field".into());
        }
        if !self.by_block {
            return Ok(());
        }
        for n in blocks.clone() {
            if b.blocks[n].heap.is_some() {
                continue;
            }
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: BLOCK,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            let made = super::asked::begins(super::asked::What::Heap, "structures for rays", BLOCK);
            // SAFETY: a plain creation.
            unsafe { self.device.CreateHeap(&desc, &mut heap) }.map_err(err("a field's memory"))?;
            drop(made);
            let heap = heap.ok_or("no memory for a field")?;
            super::ours::counted(super::ours::Kind::Rays, &heap, BLOCK);
            // SAFETY: a live heap. (Named for the record of where the card was when it stopped.)
            let _ = unsafe { heap.SetName(w!("a block of a field")) };
            card::stays(&self.device, &heap, true);
            self.map(n, Some(&heap));
            b.blocks[n].heap = Some(heap);
            b.backed += 1;
        }
        blocks.for_each(|n| b.blocks[n].pieces += 1);
        Ok(())
    }

    /// Puts a heap behind a block, or nothing: then it reads as noughts, and what is written there is lost.
    fn map(&self, block: usize, heap: Option<&ID3D12Heap>) {
        self.mapper.map(&self.resource, heap, &[Row { to: block as u32 * TILES, from: 0, tiles: TILES }]);
    }

    /// Nobody asks for a piece any more; it is dealt out again when no list of this frame's (`now`) can use it.
    pub(super) fn leave(&self, at: u64, bytes: u64, now: u64) {
        self.lock().leaving.push_back((now, at, Self::whole(bytes), Of { addresses: true, memory: true }));
    }

    /// The same of a piece without memory ([`Self::take_bare`]).
    pub(super) fn leave_bare(&self, at: u64, bytes: u64, now: u64) {
        self.lock().leaving.push_back((now, at, Self::whole(bytes), Of { addresses: true, memory: false }));
    }

    /// The same of the memory alone ([`Self::back`]).
    pub(super) fn leave_memory(&self, at: u64, bytes: u64, now: u64) {
        self.lock().leaving.push_back((now, at, bytes, Of { addresses: false, memory: true }));
    }

    pub(super) fn frame(&self, now: u64) {
        let mut b = self.lock();
        while b.leaving.front().is_some_and(|(since, ..)| since + FRAMES <= now) {
            let (_, at, bytes, of) = b.leaving.pop_front().expect("just seen");
            if of.memory && self.by_block {
                for n in blocks_of(at, bytes) {
                    b.blocks[n].pieces -= 1;
                    if b.blocks[n].pieces == 0 {
                        if self.stays {
                            // (These may wait for hours: each block once.)
                            b.empty.retain(|e| e.1 as usize != n);
                        }
                        b.empty.push_back((now, n as u32, Instant::now()));
                    }
                }
            }
            if of.addresses {
                b.join(at, bytes);
            }
        }
        let mut freed = Vec::new();
        while b.empty.front().is_some_and(|&(since, _, at)| goes(self.stays, card::short(), idle(since, at.elapsed(), now), || card::is_done_with(at))) {
            let (since, n, _) = b.empty.pop_front().expect("just seen");
            // (Used again since: if it ran empty again, that is written down behind this one.)
            let again = b.empty.iter().any(|&(later, m, _)| m == n && later > since);
            if b.blocks[n as usize].pieces == 0
                && !again
                && let Some(heap) = b.blocks[n as usize].heap.take()
            {
                self.map(n as usize, None);
                b.backed -= 1;
                freed.push(heap);
            }
        }
        if !freed.is_empty() {
            let sent = self.mapper.sent();
            b.gone.extend(freed.into_iter().map(|h| (sent, h)));
        }
        while b.gone.front().is_some_and(|(sent, _)| *sent <= self.mapper.done()) {
            super::slow::freed(b.gone.pop_front());
        }
    }

    /// Bytes dealt out, and bytes of memory.
    pub(super) fn bytes(&self) -> (u64, u64) {
        let b = self.lock();
        (b.taken, if self.by_block { b.backed } else { b.blocks.len() as u64 } * BLOCK)
    }

    /// The buffer itself, for copies.
    pub(super) fn resource(&self) -> &ID3D12Resource {
        &self.resource
    }

    /// For the report on a card that stopped at an address: how far in it lies, if it lies in here, and whether memory is behind it: by these books and at this moment,
    /// not as the card had it when it stopped. (Nobody waits for long there.)
    pub(super) fn what_is(&self, va: u64) -> Option<(u64, &'static str)> {
        let at = va.wrapping_sub(self.va);
        let memory = |b: MutexGuard<'_, Books>| if !self.by_block || b.blocks[(at / BLOCK) as usize].heap.is_some() { "by our books memory is behind it now" } else { "by our books NO MEMORY IS BEHIND IT now" };
        (at < self.span).then(|| (at, super::stood::soon(&self.books).map_or("whether memory is behind it is not known", memory)))
    }

    /// Its addresses.
    pub(super) fn addresses(&self) -> std::ops::Range<u64> {
        self.va..self.va + self.span
    }

    /// Where the last piece that anybody has ends.
    pub(super) fn end(&self) -> u64 {
        self.lock().free.last_key_value().map_or(0, |(&at, _)| at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;

    #[test]
    fn memory_that_stays_goes_when_the_card_is_short_and_nobody_came_for_it_in_a_while() {
        for (short, idle, gone) in [(false, false, false), (false, true, false), (true, false, false), (true, true, true)] {
            assert_eq!(goes(true, short, idle, || true), gone, "{short} {idle}");
        }
        let long = |frames, seconds| idle(1000, Duration::from_secs(seconds), 1000 + frames);
        assert!(long(KEPT, 0) && long(20, 5) && !long(20, 4) && !long(FRAMES - 1, 60));
        assert!(goes(false, false, true, || false) && goes(false, false, false, || true) && !goes(false, false, false, || false));
    }

    #[test]
    fn pieces_have_memory_and_are_dealt_out_again_later() {
        let Some(gpu) = Gpu::get() else { return };
        let books = crate::render::ours::tests::own_books();
        let f = Field::new(&gpu.device, &Mapper::new(&gpu.device).unwrap(), 64 << 20, false, false).expect("a field");
        let a = f.take(100).unwrap();
        let b = f.take(TILE).unwrap();
        let c = f.take(BLOCK + 5).unwrap();
        assert_eq!((a, b, c), (0, 256, 256 + TILE), "one behind the other");
        assert_eq!(f.bytes(), (256 + TILE + BLOCK + 256, 2 * BLOCK));
        assert_eq!(books.of(crate::render::ours::Kind::Rays), [2, 2 * BLOCK, 0], "the log's line has the same");
        assert_eq!(f.end(), 256 + TILE + BLOCK + 256);
        // (What the report on a stopped card says of an address: also of one nobody has ever taken.)
        assert_eq!([0, 2 * BLOCK - 1, 2 * BLOCK, (64 << 20) - 1].map(|at| f.what_is(f.va + at).map(|(at, memory)| (at, !memory.contains("NO MEMORY")))), [
            Some((0, true)),
            Some((2 * BLOCK - 1, true)),
            Some((2 * BLOCK, false)),
            Some(((64 << 20) - 1, false))
        ]);
        assert_eq!([f.va - 1, f.va + (64 << 20), 0].map(|va| f.what_is(va)), [None; 3]);
        // (So big a piece begins in the first block and ends in the second.)
        gpu.write_buffer(f.resource(), c + BLOCK - 8, &[1, 2, 3, 4, 5, 6, 7, 8]);
        gpu.write_buffer(f.resource(), b, &[9; 4]);
        assert_eq!(gpu.read_buffer(f.resource(), c + BLOCK - 8, 8), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(gpu.read_buffer(f.resource(), b, 4), [9; 4]);
        // What is given back stays as it is for the lists of some frames, and joins its neighbours then.
        f.leave(b, TILE, 10);
        f.leave(a, 100, 10);
        f.frame(9 + FRAMES);
        assert_eq!(f.take(8).unwrap(), 512 + TILE + BLOCK);
        f.frame(10 + FRAMES);
        assert_eq!(f.take(256 + TILE).unwrap(), 0);
        // The last tile is nobody's, and what does not fit is refused.
        assert!(f.take(64 << 20).is_err());
        let rest = f.take_bare((31 << 20) - 3 * TILE).expect("addresses alone");
        assert_eq!(f.bytes().1, 2 * BLOCK, "no memory for them yet");
        f.back(rest + (20 << 20), 4096).unwrap();
        gpu.write_buffer(f.resource(), rest + (20 << 20), &[7; 16]);
        assert_eq!(gpu.read_buffer(f.resource(), rest + (20 << 20), 16), [7; 16]);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    /// On a Radeon it is there for the next piece, however long nobody had one.
    #[test]
    fn memory_never_goes_on_a_radeon() {
        let Some(gpu) = Gpu::get() else { return };
        card::TEST_RADEON.set(Some(card::Radeon::Later));
        let f = Field::new(&gpu.device, &Mapper::new(&gpu.device).unwrap(), 64 << 20, false, false);
        card::TEST_RADEON.set(None);
        let f = f.expect("a field");
        let at = f.take(3 * BLOCK).unwrap();
        gpu.write_buffer(f.resource(), at + BLOCK, &[5; 8]);
        f.leave(at, 3 * BLOCK, 1);
        f.frame(1 + FRAMES);
        f.frame(1 + FRAMES + 10 * KEPT);
        assert_eq!(f.bytes(), (0, 3 * BLOCK));
        assert_eq!(gpu.read_buffer(f.resource(), at + BLOCK, 8), [5; 8], "what was there is there still");
        assert_eq!((f.take(BLOCK).unwrap(), f.bytes().1), (at, 3 * BLOCK), "the next piece needs no more");
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    #[test]
    fn memory_goes_some_time_after_the_last_piece() {
        let Some(gpu) = Gpu::get() else { return };
        let f = Field::new(&gpu.device, &Mapper::new(&gpu.device).unwrap(), 64 << 20, false, false).expect("a field");
        let [low, high, last] = [BLOCK - 256, BLOCK, BLOCK / 2].map(|bytes| f.take(bytes).unwrap());
        assert_eq!((low, high, last, f.bytes().1), (0, BLOCK - 256, 2 * BLOCK - 256, 3 * BLOCK));
        gpu.write_buffer(f.resource(), high + 1024, &[5; 8]);
        f.leave(high, BLOCK, 100);
        f.frame(100 + FRAMES);
        // A smaller one fits in its place, where there is memory, so the first two blocks stay in use and the third does by the last piece.
        let small = f.take(4096).unwrap();
        assert_eq!(small, high);
        f.leave(last, BLOCK / 2, 101);
        f.frame(101 + FRAMES);
        f.frame(100 + FRAMES + KEPT);
        assert_eq!(f.bytes().1, 3 * BLOCK, "a moment too early");
        f.frame(101 + FRAMES + KEPT);
        assert_eq!(f.bytes(), (BLOCK - 256 + 4096, 2 * BLOCK));
        assert_eq!(gpu.read_buffer(f.resource(), 2 * BLOCK + 64, 4), [0; 4], "nothing is behind it");
        f.frame(102 + FRAMES + KEPT);
        assert!(f.lock().gone.is_empty(), "the heap is gone when the queue has come by");
        // What lies there next has memory again. A block that was used in between is not taken for empty since the first time.
        let again = f.take(2 * BLOCK).unwrap();
        gpu.write_buffer(f.resource(), again + BLOCK, &[6; 8]);
        assert_eq!(gpu.read_buffer(f.resource(), again + BLOCK, 8), [6; 8]);
        f.leave(again, 2 * BLOCK, 1000);
        f.frame(1000 + FRAMES);
        let third = f.take(2 * BLOCK).unwrap();
        assert_eq!(third, again);
        f.leave(third, 2 * BLOCK, 1200);
        f.frame(1200 + FRAMES);
        f.frame(1000 + FRAMES + KEPT);
        assert!(f.bytes().1 > 2 * BLOCK);
        f.frame(1200 + FRAMES + KEPT);
        assert_eq!(f.bytes(), (BLOCK - 256 + 4096, 2 * BLOCK));
        // Addresses alone, with memory for a part of them.
        let bare = f.take_bare(20 << 20).unwrap();
        f.back(bare + BLOCK, 100).unwrap();
        f.back(bare + BLOCK + 512, 100).unwrap();
        let with = f.bytes().1;
        f.leave_memory(bare + BLOCK, 100, 2000);
        f.frame(2000 + FRAMES);
        f.frame(2000 + FRAMES + KEPT);
        assert_eq!(f.bytes().1, with, "the other one is still there");
        f.leave_memory(bare + BLOCK + 512, 100, 2500);
        f.leave_bare(bare, 20 << 20, 2500);
        f.frame(2500 + FRAMES);
        f.frame(2500 + FRAMES + KEPT);
        assert_eq!(f.bytes(), (BLOCK - 256 + 4096, 2 * BLOCK));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }
}
