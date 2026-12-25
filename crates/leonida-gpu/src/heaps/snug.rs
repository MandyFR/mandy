//! A model of the card's heaps in a drive from a dense place to an empty one: what
//! stands empty in them by their size, and how many are made
//! (`LEONIDA_CARD_HEAPS_SNUG`). The placing is `super::take`'s and `super::put_back`'s:
//! a piece goes to the fullest heap with room, first fit in it; a heap left empty goes
//! back but for the spares.

use std::collections::BTreeMap;

use super::{FIXED_HEAP, Free, SNUG_HEAP, SNUG_SPARES, STEP, goes_beside};

const MB: u64 = 1 << 20;
/// Of a card of 8 GB (`crate::pieces::geometry_sizing`).
const GEOMETRY_CHUNK: u64 = crate::pieces::CHUNK_TIGHT;

struct Heaps {
    size: u64,
    spares: usize,
    by_number: BTreeMap<usize, Free>,
    next: usize,
    made: u32,
}

type At = (usize, u64);

impl Heaps {
    fn new(size: u64, spares: usize) -> Self {
        Heaps { size, spares, by_number: BTreeMap::new(), next: 0, made: 0 }
    }

    fn take(&mut self, len: u64) -> At {
        let fits = self.by_number.iter().filter_map(|(&i, f)| Some((f.bytes, i, f.fit(len)?))).min();
        if let Some((_, i, (at, n))) = fits {
            self.by_number.get_mut(&i).expect("a heap").take(at, n, len);
            return (i, at);
        }
        self.by_number.insert(self.next, Free::first_taken(self.size, len));
        (self.next, self.made) = (self.next + 1, self.made + 1);
        (self.next - 1, 0)
    }

    fn give(&mut self, (i, at): At, len: u64) {
        self.by_number.get_mut(&i).expect("a heap").give_back(at, len);
        let empty = self.by_number.values().filter(|f| f.empty(self.size)).count();
        if self.by_number[&i].empty(self.size) && goes_beside(empty - 1, self.spares) {
            self.by_number.remove(&i);
        }
    }

    fn holes(&self) -> u64 {
        self.by_number.values().map(|f| f.bytes).sum()
    }
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// What a kind of thing holds: its chunks' size, how many chunks one has (from, to), the
/// MB alive in the dense place and in the empty one, and how many come and go a second.
struct Kind {
    chunk: u64,
    chunks: [u64; 2],
    alive: [u64; 2],
    churn: u64,
}

/// Streamed geometry, as in runs on an 8 GB card (830 MB at the most, 600 at the end); the
/// positions of ray tracing, and the title's structures (100 to 149 MB in
/// chunks of 64 KiB, 5 to 15 of them mapped a frame).
const GEOMETRY: Kind = Kind { chunk: GEOMETRY_CHUNK, chunks: [1, 1], alive: [830, 600], churn: 16 };
const POSITIONS: Kind = Kind { chunk: MB, chunks: [1, 1], alive: [110, 50], churn: 6 };
const STRUCTURES: Kind = Kind { chunk: STEP, chunks: [1, 24], alive: [149, 100], churn: 24 };

/// 120 s in the dense place, 60 on the way and 120 in the empty one. `heap_of`: which
/// of `heaps` a kind's chunks take. The MB empty at the end, the most, and the heaps made
/// a minute at the end.
fn drive(kinds: &[&Kind], heaps: &mut [Heaps], heap_of: impl Fn(usize) -> usize) -> [u64; 3] {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut alive: Vec<Vec<Vec<At>>> = kinds.iter().map(|_| Vec::new()).collect();
    let mut bytes = vec![0u64; kinds.len()];
    let (mut most, mut made) = (0, 0);
    for second in 0..300u64 {
        for (k, kind) in kinds.iter().enumerate() {
            let there = |s: u64| {
                let [dense, bare] = kind.alive.map(|mb| mb * MB);
                dense - (dense - bare) * s.saturating_sub(120).min(60) / 60
            };
            let h = heap_of(k);
            for n in 0..kind.churn {
                if n == 0 || bytes[k] > there(second) {
                    while bytes[k] > there(second).saturating_sub(kind.chunk * kind.churn) && !alive[k].is_empty() {
                        let i = rng.below(alive[k].len() as u64) as usize;
                        for at in alive[k].swap_remove(i) {
                            heaps[h].give(at, kind.chunk);
                            bytes[k] -= kind.chunk;
                        }
                    }
                }
                while bytes[k] + kind.chunk * kind.chunks[1] <= there(second) {
                    let n = kind.chunks[0] + rng.below(kind.chunks[1] - kind.chunks[0] + 1);
                    alive[k].push((0..n).map(|_| heaps[h].take(kind.chunk)).collect());
                    bytes[k] += n * kind.chunk;
                }
            }
        }
        let holes = heaps.iter().map(Heaps::holes).sum::<u64>();
        most = most.max(holes);
        if second == 239 {
            made = heaps.iter().map(|h| h.made).sum::<u32>();
        }
    }
    let made = heaps.iter().map(|h| h.made).sum::<u32>() - made;
    [heaps.iter().map(Heaps::holes).sum::<u64>() / MB, most / MB, made.into()]
}

/// Heaps of two chunks beside heaps of four: less stands empty at the most, the spares
/// counted; at the end no more than the spares, which are more of them here (32 MB, where
/// one of four chunks was kept).
#[test]
fn heaps_of_two_chunks_of_geometry_stand_less_empty_than_of_four() {
    let four = drive(&[&GEOMETRY], &mut [Heaps::new(4 * GEOMETRY_CHUNK, 1)], |_| 0);
    let two = drive(&[&GEOMETRY], &mut [Heaps::new(FIXED_HEAP, SNUG_SPARES)], |_| 0);
    println!("MB empty at the end, at the most, heaps made a minute: of four chunks {four:?}, of two {two:?}");
    let spares = SNUG_SPARES as u64 * FIXED_HEAP / MB;
    assert!(two[1] < four[1] && two[0] <= spares, "{four:?} {two:?}, spares {spares}");
}

/// The positions and the title's structures in heaps of 1 MB leave less than half as much
/// empty at the most as in heaps of 4, and less at the end, the spares counted; the
/// positions alone in their own, no less than before.
#[test]
fn ray_tracings_small_chunks_in_heaps_of_their_size() {
    let kinds = [&POSITIONS, &STRUCTURES];
    let [end, most, _] = drive(&kinds, &mut [Heaps::new(FIXED_HEAP, 1)], |_| 0);
    let snug = drive(&kinds, &mut [Heaps::new(SNUG_HEAP, SNUG_SPARES)], |_| 0);
    assert!(snug[0] < end && snug[1] * 2 < most, "{end} {most} {snug:?}");
    let apart = drive(&kinds, &mut [Heaps::new(SNUG_HEAP, SNUG_SPARES), Heaps::new(FIXED_HEAP, 1)], |k| k);
    assert!(apart[0] >= end, "{end} {apart:?}");
}

/// What a heap of each size takes the driver to make and to let go, zeroed and not, and what
/// of the card it takes by the system's account (a small one could be rounded up).
#[test]
#[ignore = "requires a D3D12 device: times"]
fn the_drivers_time_for_a_heap_by_its_size() {
    use windows::Win32::Graphics::Direct3D12::*;
    let host = crate::host::host().expect("a D3D12 device");
    let card = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    for flags in [D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED] {
        for (size, n) in [(STEP, 64u32), (MB, 64), (2 * MB, 64), (4 * MB, 64), (16 * MB, 24), (32 * MB, 12)] {
            let desc =
                D3D12_HEAP_DESC { SizeInBytes: size, Properties: card, Alignment: 0, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS | flags };
            let used = || host.video_memory().map_or(0, |[_, used, ..]| used);
            let before = used();
            let mut us: Vec<u128> = Vec::new();
            let heaps: Vec<ID3D12Heap> = (0..n)
                .map(|_| {
                    let (mut heap, began) = (None, std::time::Instant::now());
                    // SAFETY: plain creation.
                    unsafe { host.device.CreateHeap(&desc, &mut heap) }.expect("a heap");
                    us.push(began.elapsed().as_micros());
                    heap.expect("a heap")
                })
                .collect();
            let each = used().saturating_sub(before) / u64::from(n);
            us.sort_unstable();
            let began = std::time::Instant::now();
            drop(heaps);
            let gone = began.elapsed().as_micros() / u128::from(n);
            println!(
                "{:>6} KB{}: made in {} us (median), {} at 90 %, {} the longest; let go in {gone}; {} KB of the card each",
                size >> 10,
                if flags == D3D12_HEAP_FLAG_NONE { "" } else { ", not zeroed" },
                us[us.len() / 2],
                us[us.len() * 9 / 10],
                us[us.len() - 1],
                each >> 10,
            );
        }
    }
}

/// What mapping 64 MB of a reserved buffer takes the caller, by the heaps its chunks lie in:
/// one call of `UpdateTileMappings` a heap (`crate::sparse`).
#[test]
#[ignore = "requires a D3D12 device: times"]
fn the_drivers_time_for_mappings_by_the_heaps_size() {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    let device = &crate::host::host().expect("a D3D12 device").device;
    let desc = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
    // SAFETY: plain creations.
    let (queue, fence): (ID3D12CommandQueue, ID3D12Fence) =
        unsafe { (device.CreateCommandQueue(&desc).expect("a queue"), device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence")) };
    let whole = 64 * MB;
    let buffer = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: whole,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe { device.CreateReservedResource(&buffer, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.expect("a reserved buffer");
    let buffer = made.expect("a reserved buffer");
    for (round, size) in [16 * MB, 4 * MB, MB, 16 * MB, 4 * MB, MB].into_iter().enumerate() {
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: size,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
        };
        let heaps: Vec<ID3D12Heap> = (0..whole / size)
            .map(|_| {
                let mut heap = None;
                // SAFETY: plain creation.
                unsafe { device.CreateHeap(&desc, &mut heap) }.expect("a heap");
                heap.expect("a heap")
            })
            .collect();
        let tiles = (size / STEP) as u32;
        let map = |heap: Option<&ID3D12Heap>, n: usize| {
            let at = D3D12_TILED_RESOURCE_COORDINATE { X: n as u32 * tiles, ..Default::default() };
            let region = D3D12_TILE_REGION_SIZE { NumTiles: tiles, ..Default::default() };
            let flag = if heap.is_some() { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_NULL };
            // SAFETY: a region of the buffer, and as many tiles of a heap that long.
            unsafe {
                queue.UpdateTileMappings(
                    &buffer,
                    1,
                    Some(&at),
                    Some(&region),
                    heap,
                    1,
                    Some(&flag),
                    Some(&0),
                    Some(&tiles),
                    D3D12_TILE_MAPPING_FLAG_NONE,
                );
            }
        };
        let began = std::time::Instant::now();
        heaps.iter().enumerate().for_each(|(n, heap)| map(Some(heap), n));
        let mapped = began.elapsed().as_micros();
        let began = std::time::Instant::now();
        (0..heaps.len()).for_each(|n| map(None, n));
        let unmapped = began.elapsed().as_micros();
        // The heaps outlive the queue's work on them.
        // SAFETY: plain calls; no event: the wait blocks.
        unsafe {
            queue.Signal(&fence, round as u64 + 1).expect("a signal");
            fence.SetEventOnCompletion(round as u64 + 1, Default::default()).expect("a wait");
        }
        println!("64 MB in {} heaps of {} MB: mapped in {mapped} us, to nothing in {unmapped}", heaps.len(), size / MB);
    }
}

/// On a small card, as in play, with the switch: two chunks of geometry share a heap, ray tracing's
/// small ones share those of 1 MB, and given back they leave the spares alone.
#[test]
#[ignore = "requires a D3D12 device of a small card"]
fn chunks_given_back_leave_the_spares() {
    use super::{Kind, card_heaps, tiles};
    use crate::hostmem::Pool;
    let host = crate::host::host().expect("a D3D12 device");
    if !crate::cardmem::small_host_card() {
        return eprintln!("not a small card: not tested");
    }
    if !crate::perf_flags::card_heaps_snug() || crate::pieces::chunk_size() != GEOMETRY_CHUNK {
        return eprintln!("without LEONIDA_CARD_HEAPS_SNUG=1, or with chunks of another size: not tested");
    }
    let take = |pool, len| tiles(&host.device, Kind::Card, pool, len).expect("a chunk");
    let now = || card_heaps().map(|[n, bytes, taken]| [n, bytes / STEP, taken / STEP]);
    let before = now();
    let geometry: Vec<_> = (0..20).map(|_| take(Pool::Geometry, GEOMETRY_CHUNK)).collect();
    let positions: Vec<_> = (0..5).map(|_| take(Pool::RayTracing, SNUG_HEAP)).collect();
    let structures: Vec<_> = (0..20).map(|_| take(Pool::RayTracing, STEP)).collect();
    let [any, fixed, four, small] = now();
    assert_eq!([any, four], [before[0], before[2]], "none in the heaps of any buffer or of four chunks");
    assert_eq!(fixed, [10, 10 * 64, 20 * 32]);
    assert_eq!(small, [7, 7 * 16, 5 * 16 + 20]);
    drop((geometry, positions, structures));
    let [_, fixed, _, small] = now();
    assert_eq!([fixed[2], small[2]], [0, 0]);
    assert_eq!([fixed[0], small[0]], [SNUG_SPARES as u64, 7]);
}
