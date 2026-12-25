//! The bytes of textures brought over the bus by a copy queue of their own
//! (`LEONIDA_TEX_BRING_OVER`).
//!
//! What the title fills on the processor goes up ahead of a submission's lists: the
//! texture objects' uploads (its video planes, whole at each frame of a video:
//! `crate::texevents`) and the streamed textures' levels (`crate::mips`). Their bytes
//! lie in upload memory, the PC's, and the graphics queue copied them from there into
//! the textures. A copy that crosses the bus moves some 13 GB a second on a card with
//! eight lanes, and nothing else runs on the queue meanwhile: a street with screens
//! cost it 0.65 ms a frame, a drive as much again for the levels.
//!
//! With the switch on the same bytes are first copied into a buffer in the card's
//! memory by a copy queue of this file's, while the graphics queue still has the work
//! before to do, and the graphics queue copies them into the textures from there. The
//! uploads are taken over where the submission takes them from their queue
//! ([`over`]): the same copies follow, in the same order and between the same
//! barriers, from another buffer that holds the same bytes. The graphics queue waits
//! for the bytes, as it waits for the layer's other copy queue: where it has nothing
//! else to do it is where it was.
//!
//! The buffer is a fixed size ([`STAGE`]); a range of it is free again once the
//! submission that read it has run (`crate::host::retire`), and an upload that finds no
//! room goes as before. So does one that is not in upload memory (a buffer in card
//! memory the processor maps has no bus to cross), and a send of a few bytes, whose
//! wait would cost more than it spares ([`LEAST`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

use crate::host::{fail, host, retire, retire_release};

/// The copies out of one upload: per subresource, the footprint of its bytes in the buffer.
pub(crate) type Copies = [(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)];

/// The bytes the card's buffer holds: more than a frame's videos and levels take; a
/// burst of levels past it goes as before.
const STAGE: u64 = 32 << 20;
/// The fewest bytes a submission's uploads are taken over for.
const LEAST: u64 = 256 << 10;
/// What a texture copy asks of a footprint's offset.
const PLACEMENT: u64 = 512;

/// `LEONIDA_TEX_BRING_OVER` (off unless asked for).
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_TEX_BRING_OVER"))
}

/// The free ranges of the card's buffer, `[from, to)`, in order, none touching another.
#[derive(Debug)]
struct Free(Vec<(u64, u64)>);

impl Free {
    fn take(&mut self, bytes: u64) -> Option<(u64, u64)> {
        let bytes = bytes.next_multiple_of(PLACEMENT);
        let at = self.0.iter().position(|&(from, to)| to - from >= bytes)?;
        let from = self.0[at].0;
        self.0[at].0 += bytes;
        if self.0[at].0 == self.0[at].1 {
            self.0.remove(at);
        }
        Some((from, from + bytes))
    }

    fn give(&mut self, (from, to): (u64, u64)) {
        let at = self.0.partition_point(|&(start, _)| start < from);
        self.0.insert(at, (from, to));
        if at + 1 < self.0.len() && self.0[at].1 == self.0[at + 1].0 {
            self.0[at].1 = self.0.remove(at + 1).1;
        }
        if at > 0 && self.0[at - 1].1 == self.0[at].0 {
            self.0[at - 1].1 = self.0.remove(at).1;
        }
    }
}

/// A list of the copy queue's and its allocator, and the fence's value behind its last run.
type Spare = (ID3D12CommandAllocator, ID3D12GraphicsCommandList, u64);

struct Stage {
    buffer: ID3D12Resource,
    free: Mutex<Free>,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    /// The lists that have run or are running, oldest first, and the last value signalled.
    spare: Mutex<(std::collections::VecDeque<Spare>, u64)>,
}
// SAFETY: D3D12 objects are free-threaded; a list is recorded under its lock.
unsafe impl Send for Stage {}
// SAFETY: as above.
unsafe impl Sync for Stage {}

impl Stage {
    fn new(device: &ID3D12Device) -> windows::core::Result<Stage> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: STAGE,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: descriptions and an out pointer of this function; plain creation calls.
        unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer)?;
            let buffer = buffer.ok_or_else(windows::core::Error::empty)?;
            crate::hostmem::committed(crate::hostmem::Pool::Upload, &heap, &buffer);
            Ok(Stage {
                buffer,
                free: Mutex::new(Free(vec![(0, STAGE)])),
                queue: device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })?,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                spare: Mutex::default(),
            })
        }
    }

    /// Sends `pieces` (from a buffer, at an offset, so many bytes, to an offset of the card's
    /// buffer) and signals the fence behind them: its value.
    fn send(&self, device: &ID3D12Device, pieces: &[(ID3D12Resource, u64, u64, u64)]) -> windows::core::Result<u64> {
        let mut spare = self.spare.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: plain calls on live objects; the list and its allocator have run (or are new), and the
        // buffers live until the copies have (the caller retires them).
        unsafe {
            let done = self.fence.GetCompletedValue();
            let (alloc, list) = match spare.0.pop_front_if(|s| s.2 <= done) {
                Some((alloc, list, _)) => {
                    alloc.Reset()?;
                    list.Reset(&alloc, None)?;
                    (alloc, list)
                }
                None => {
                    let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
                    let list = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &alloc, None)?;
                    (alloc, list)
                }
            };
            for (from, at, bytes, to) in pieces {
                list.CopyBufferRegion(&self.buffer, *to, from, *at, *bytes);
            }
            list.Close()?;
            // (pagein: not gated: the list names two kinds of buffers and no texture.)
            self.queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            spare.1 += 1;
            let value = spare.1;
            self.queue.Signal(&self.fence, value)?;
            spare.0.push_back((alloc, list, value));
            Ok(value)
        }
    }
}

/// The card's buffer and its queue, made at the first use; none where the host has no
/// memory for it (said once).
fn stage() -> Option<&'static Stage> {
    static THE: OnceLock<Option<Stage>> = OnceLock::new();
    THE.get_or_init(|| {
        let made = Stage::new(&host()?.device);
        match made {
            Ok(stage) => {
                tracing::info!(
                    mb = STAGE >> 20,
                    "textures' bytes: a copy queue brings them over the bus ahead of the graphics queue's copies (LEONIDA_TEX_BRING_OVER)"
                );
                Some(stage)
            }
            Err(e) => {
                tracing::warn!(%e, "textures' bytes: no buffer to bring them over into, the graphics queue copies them over the bus");
                None
            }
        }
    })
    .as_ref()
}

/// A range of the card's buffer in use: free again when this is dropped.
struct Held(&'static Stage, (u64, u64));

impl Drop for Held {
    fn drop(&mut self) {
        self.0.free.lock().unwrap_or_else(|e| e.into_inner()).give(self.1);
    }
}

/// The bytes `[from, to)` of its buffer that the copies `copies` read; none for no copy, or a
/// format whose rows are not known.
fn span(copies: &Copies) -> Option<(u64, u64)> {
    let mut all: Option<(u64, u64)> = None;
    for (_, placed) in copies {
        let f = &placed.Footprint;
        let (_, block) = crate::resource::element(f.Format.0 as u32)?;
        let rows = u64::from(f.Height).div_ceil(block) * u64::from(f.Depth);
        let (from, to) = (placed.Offset, placed.Offset + rows * u64::from(f.RowPitch));
        all = Some(all.map_or((from, to), |(a, b)| (a.min(from), b.max(to))));
    }
    all
}

/// The bytes of `buffer` if it is in upload memory.
fn uploads_in(buffer: &ID3D12Resource) -> Option<u64> {
    let mut heap = D3D12_HEAP_PROPERTIES::default();
    // SAFETY: plain queries of a live buffer.
    unsafe {
        buffer.GetHeapProperties(Some(&mut heap), None).ok()?;
        (heap.Type == D3D12_HEAP_TYPE_UPLOAD).then(|| buffer.GetDesc().Width)
    }
}

/// Since the last line of the log: bytes brought over, submissions they were for, and the bytes that
/// found no room.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static SAID_AT: AtomicU64 = AtomicU64::new(0);
const LINE_FRAMES: u64 = 1800;

fn say() {
    let (now, last) = (crate::queue::presented(), SAID_AT.load(Ordering::Relaxed));
    if now >= last + LINE_FRAMES && SAID_AT.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        let frames = (now - last) as f64;
        let [bytes, sends, refused] = COUNTS.each_ref().map(|n| n.swap(0, Ordering::Relaxed) as f64 / frames);
        tracing::info!(
            "textures' bytes brought over the bus by a copy queue (LEONIDA_TEX_BRING_OVER), per frame: {:.2} MB in {sends:.2} \
             sends; {:.2} MB found no room and went as before",
            bytes / 1e6,
            refused / 1e6,
        );
    }
}

/// Takes over the uploads a submission has just taken from their queue, each a buffer and the copies
/// out of it: where their bytes are in the PC's memory, a copy queue brings them into the card's
/// buffer, the graphics queue waits for that, and the copies read them there. The buffers they were
/// in are kept until the submission has run. On the submitting thread, ahead of the graphics queue's
/// list that makes the copies.
pub(crate) fn over<'a>(uploads: impl Iterator<Item = (&'a mut ID3D12Resource, &'a mut Copies)>) {
    if !on() {
        return;
    }
    let mut asked: Vec<_> = uploads
        .filter_map(|(buffer, copies)| {
            let (from, to) = span(copies)?;
            // (The last row's pitch may pass the buffer's end.)
            let to = to.min(uploads_in(buffer)?);
            (from < to).then_some((buffer, copies, from, to))
        })
        .collect();
    if asked.iter().map(|(.., from, to)| to - from).sum::<u64>() < LEAST {
        return;
    }
    let (Some(host), Some(stage)) = (host(), stage()) else { return };
    let mut pieces = Vec::with_capacity(asked.len());
    let mut held = Vec::with_capacity(asked.len());
    let mut taken = Vec::with_capacity(asked.len());
    {
        let mut free = stage.free.lock().unwrap_or_else(|e| e.into_inner());
        for (n, (buffer, _, from, to)) in asked.iter().enumerate() {
            let Some(range) = free.take(to - from) else {
                COUNTS[2].fetch_add(to - from, Ordering::Relaxed);
                continue;
            };
            pieces.push((ID3D12Resource::clone(buffer), *from, to - from, range.0));
            held.push(range);
            taken.push((n, range.0));
        }
    }
    // (From here on each range goes back with its `Held`, whatever happens.)
    let held: Vec<Held> = held.into_iter().map(|range| Held(stage, range)).collect();
    if pieces.is_empty() {
        return;
    }
    let bytes: u64 = pieces.iter().map(|p| p.2).sum();
    let sent = stage.send(&host.device, &pieces).and_then(|value| {
        let mut waits = Ok(());
        // (The graphics queue, under its lock, as the tiles' mappings get it: nothing is mapped.)
        // SAFETY: a live queue and fence, signalled behind the copies just sent.
        host.tiles_send(false, |queue| waits = unsafe { queue.Wait(&stage.fence, value) });
        waits
    });
    if let Err(e) = sent {
        fail(format_args!("the textures' bytes could not be brought over ({e})"));
    }
    for (place, (n, to)) in taken.into_iter().enumerate() {
        let (buffer, copies, from, _) = &mut asked[n];
        for (_, placed) in copies.iter_mut() {
            placed.Offset = placed.Offset - *from + to;
        }
        // Until this submission, which is counted started, has finished.
        let was = std::mem::replace(*buffer, stage.buffer.clone());
        retire_release(pieces[place].2 as usize, was);
    }
    retire(held);
    COUNTS[0].fetch_add(bytes, Ordering::Relaxed);
    COUNTS[1].fetch_add(1, Ordering::Relaxed);
    say();
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R8_UNORM};

    #[test]
    fn a_range_given_back_joins_its_neighbours() {
        let mut free = Free(vec![(0, 4096)]);
        let a = free.take(1).unwrap();
        let b = free.take(1000).unwrap();
        let c = free.take(512).unwrap();
        assert_eq!((a, b, c), ((0, 512), (512, 1536), (1536, 2048)));
        assert_eq!(free.0, [(2048, 4096)]);
        assert_eq!(free.take(4096), None);
        free.give(a);
        free.give(c);
        assert_eq!(free.0, [(0, 512), (1536, 4096)]);
        free.give(b);
        assert_eq!(free.0, [(0, 4096)]);
        assert_eq!(free.take(4096), Some((0, 4096)));
        assert!(free.0.is_empty());
    }

    fn placed(offset: u64, format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, height: u32, pitch: u32) -> (u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT) {
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: 64, Height: height, Depth: 1, RowPitch: pitch };
        (0, D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: offset, Footprint: footprint })
    }

    #[test]
    fn the_bytes_of_an_uploads_copies_are_all_their_rows() {
        assert_eq!(span(&[]), None);
        assert_eq!(span(&[placed(512, DXGI_FORMAT_R8_UNORM, 10, 256)]), Some((512, 512 + 2560)));
        // Blocks of four rows, and two levels of one upload in any order.
        let levels = [placed(8192, DXGI_FORMAT_BC7_UNORM, 6, 256), placed(1024, DXGI_FORMAT_BC7_UNORM, 64, 256)];
        assert_eq!(span(&levels), Some((1024, 8192 + 512)));
    }

    fn buffer(heap: D3D12_HEAP_TYPE, bytes: u64) -> ID3D12Resource {
        let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut made = None;
        // SAFETY: descriptions and an out pointer of this function.
        unsafe {
            host()
                .expect("a D3D12 device")
                .device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
                .expect("a buffer");
        }
        made.unwrap()
    }

    fn mapped(buffer: &ID3D12Resource, bytes: usize) -> &mut [u8] {
        let mut at = std::ptr::null_mut();
        // SAFETY: a live buffer of the test's in memory the processor maps, of at least `bytes` bytes, used by this
        // thread alone.
        unsafe {
            buffer.Map(0, None, Some(&mut at)).expect("mapped");
            std::slice::from_raw_parts_mut(at.cast(), bytes)
        }
    }

    /// The bytes of each of `uploads` as a list on the graphics queue finds them.
    fn as_the_card_reads(uploads: &[(ID3D12Resource, Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>)]) -> Vec<Vec<u8>> {
        let host = host().unwrap();
        let spans: Vec<(u64, u64)> = uploads.iter().map(|(_, copies)| span(copies).unwrap()).collect();
        let back = buffer(D3D12_HEAP_TYPE_READBACK, spans.iter().map(|(from, to)| to - from).sum());
        // SAFETY: plain calls on live objects; the list has run before the buffer is read.
        unsafe {
            let alloc: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
            let mut at = 0;
            for ((buffer, _), (from, to)) in uploads.iter().zip(&spans) {
                list.CopyBufferRegion(&back, at, buffer, *from, to - from);
                at += to - from;
            }
            list.Close().unwrap();
            let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            host.tiles_send(false, |queue| {
                queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                queue.Signal(&fence, 1).unwrap();
            });
            fence.SetEventOnCompletion(1, Default::default()).expect("the list to run");
        }
        let mut all = &*mapped(&back, spans.iter().map(|(from, to)| (to - from) as usize).sum());
        spans.iter().map(|(from, to)| all.split_off(..(to - from) as usize).unwrap().to_vec()).collect()
    }

    /// `LEONIDA_TEX_BRING_OVER`, on the card: what the graphics queue reads after the bytes were brought over is what
    /// the processor wrote, send after send, with room for all of them, for some and for none.
    #[test]
    #[ignore = "requires a D3D12 device and its own process"]
    fn the_graphics_queue_finds_the_bytes_the_processor_wrote() {
        // SAFETY: a process of its own, ahead of all that reads it.
        unsafe { std::env::set_var("LEONIDA_TEX_BRING_OVER", "1") };
        assert!(on(), "asked for ahead of the switch's first reading");
        const BYTES: u32 = 12 << 20;
        let mut word = 0x9e37_79b9u32;
        for round in 0..40u32 {
            // One, two or three sends of up to 12 MB: the third finds no room.
            let count = 1 + round % 3;
            let height = |n: u32| (BYTES >> 10) - 64 * n - round;
            let mut uploads: Vec<_> = (0..count)
                .map(|n| {
                    let from = buffer(D3D12_HEAP_TYPE_UPLOAD, u64::from(BYTES) + 4096);
                    for b in mapped(&from, BYTES as usize + 4096).chunks_exact_mut(4) {
                        word ^= word << 13;
                        word ^= word >> 17;
                        word ^= word << 5;
                        b.copy_from_slice(&word.to_le_bytes());
                    }
                    (from, vec![placed(4096, DXGI_FORMAT_R8_UNORM, height(n), 1024)])
                })
                .collect();
            let wrote: Vec<Vec<u8>> = uploads
                .iter()
                .map(|(from, copies)| {
                    let (a, b) = span(copies).unwrap();
                    mapped(from, b as usize)[a as usize..].to_vec()
                })
                .collect();
            let before: Vec<ID3D12Resource> = uploads.iter().map(|u| u.0.clone()).collect();
            over(uploads.iter_mut().map(|(buffer, copies)| (buffer, copies.as_mut_slice())));
            let moved = uploads.iter().zip(&before).filter(|(now, was)| now.0 != **was).count();
            assert!(round > 0 || moved == 1, "the first send is brought over");
            assert!(moved <= 2, "no more than there is room for");
            assert!(as_the_card_reads(&uploads) == wrote, "round {round}");
        }
        // A few bytes, and a buffer in the card's memory, are left alone.
        let mut few = (buffer(D3D12_HEAP_TYPE_UPLOAD, 65536), vec![placed(0, DXGI_FORMAT_R8_UNORM, 64, 1024)]);
        let mut card = (buffer(D3D12_HEAP_TYPE_DEFAULT, u64::from(BYTES)), vec![placed(0, DXGI_FORMAT_R8_UNORM, BYTES >> 10, 1024)]);
        for left in [&mut few, &mut card] {
            let was = left.0.clone();
            over(std::iter::once((&mut left.0, left.1.as_mut_slice())));
            assert!(left.0 == was && left.1[0].1.Offset == 0);
        }
    }
}
