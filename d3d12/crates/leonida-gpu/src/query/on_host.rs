//! The host half of `LEONIDA_OCCLUSION`: segments of host occlusion queries
//! on a host list, and the writes that turn their counts into the title's
//! tallies once the list has run.
//!
//! A host list keeps one [`Segments`]. Every change of the set of live title
//! queries (a Begin, an End, a cut) closes the segment running and, while
//! any title query is live, opens the next one in a fresh host slot. A title
//! query remembers the slots of the segments it was live for; when it ends
//! (or the list is cut under it), the list is given writes, done once it has
//! run: its tally zeroed if it began on this list, then each slot's count
//! added. Slots come from blocks of [`BLOCK`] (a host query heap and a
//! mapped read-back buffer), made when needed and kept over resets; the
//! close resolves the slots used into the read-back buffers.

use super::{PLAUSIBLE, Tallies, stats, tallies_of};
use crate::host::HostList;
use crate::object::This;
use crate::queue::Written;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Graphics::Direct3D12 as d3d;

/// Host slots in a block.
const BLOCK: u32 = 256;
/// Title queries live at once on a list beyond which a Begin is not counted.
const LIVE_MOST: usize = 64;

/// A title query live on a host list.
pub(crate) struct Live {
    tallies: Arc<Tallies>,
    index: u32,
    /// Slots of the segments it was live for, not yet turned into writes.
    pending: Vec<u32>,
    /// Its tally still has to be zeroed (it began on this list).
    zero_first: bool,
    /// Title draws while it was live, and of them those the host recorded.
    draws: u32,
    recorded: u32,
    /// A segment could not be opened for it.
    starved: bool,
}

impl Live {
    fn is(&self, tallies: &Arc<Tallies>, index: u32) -> bool {
        Arc::ptr_eq(&self.tallies, tallies) && self.index == index
    }
}

struct Block {
    heap: d3d::ID3D12QueryHeap,
    results: d3d::ID3D12Resource,
    mapped: *const u64,
}

// SAFETY: D3D12 objects are free-threaded; the mapping is read only after
// the lists that resolve into it have run.
unsafe impl Send for Block {}

/// A host list's segments (`crate::host::HostList::queries`).
#[derive(Default)]
pub(crate) struct Segments {
    inner: std::sync::Mutex<Inner>,
    /// Any title query live: draws are counted for them ([`drawn`]).
    any_live: AtomicBool,
}

#[derive(Default)]
struct Inner {
    blocks: Vec<Block>,
    /// Slots handed out since the reset.
    next: u32,
    running: Option<u32>,
    live: Vec<Live>,
    /// Tallies the list's writes name, kept until its reset.
    kept: Vec<Arc<Tallies>>,
}

impl Segments {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The list's writes name `tallies`: kept until its reset.
    pub(crate) fn keep(&self, tallies: Arc<Tallies>) {
        self.lock().keep(&tallies);
    }
}

impl Inner {
    fn keep(&mut self, tallies: &Arc<Tallies>) {
        if !self.kept.iter().any(|k| Arc::ptr_eq(k, tallies)) {
            self.kept.push(tallies.clone());
        }
    }

    fn slot_address(&self, slot: u32) -> usize {
        // SAFETY: within the block's mapping of BLOCK qwords.
        unsafe { self.blocks[(slot / BLOCK) as usize].mapped.add((slot % BLOCK) as usize) as usize }
    }

    /// Closes the running segment, then lets `change` alter the live set,
    /// then opens a segment if a query is live.
    fn around(&mut self, list: &HostList, change: impl FnOnce(&mut Inner)) {
        if let Some(slot) = self.running.take() {
            let block = &self.blocks[(slot / BLOCK) as usize];
            // SAFETY: an open list; the slot was begun on it.
            unsafe { list.list.EndQuery(&block.heap, d3d::D3D12_QUERY_TYPE_OCCLUSION, slot % BLOCK) };
            for q in &mut self.live {
                q.pending.push(slot);
            }
        }
        change(self);
        if self.live.is_empty() {
            return;
        }
        let slot = self.next;
        if slot / BLOCK >= self.blocks.len() as u32 {
            let Some(block) = new_block() else {
                self.live.iter_mut().for_each(|q| q.starved = true);
                return;
            };
            self.blocks.push(block);
        }
        self.next += 1;
        stats::add(stats::SEGMENTS, 1);
        let block = &self.blocks[(slot / BLOCK) as usize];
        // SAFETY: an open list; no other host occlusion query runs on it.
        unsafe { list.list.BeginQuery(&block.heap, d3d::D3D12_QUERY_TYPE_OCCLUSION, slot % BLOCK) };
        self.running = Some(slot);
    }

    /// Gives `list` the writes of what `q` counted so far.
    fn write_counts(&self, list: &HostList, q: &mut Live) {
        let tally = q.tallies.at(q.index) as *mut u8;
        if q.zero_first {
            q.zero_first = false;
            list.defer_write(tally, Written::OwnSet(0), 8);
        }
        for slot in q.pending.drain(..) {
            list.defer_write(tally, Written::OwnAdd(self.slot_address(slot)), 8);
        }
    }
}

/// The tally of `index` keeps the plausible value, for `why`.
fn plausible(list: &HostList, tallies: &Tallies, index: u32, why: usize) {
    stats::add(why, 1);
    list.defer_write(tallies.at(index) as *mut u8, Written::OwnSet(PLAUSIBLE), 8);
}

/// A block of host slots, or `None` (said once) if the host makes none.
fn new_block() -> Option<Block> {
    let device = &crate::host::host()?.device;
    let made = (|| -> windows::core::Result<Block> {
        let mut heap: Option<d3d::ID3D12QueryHeap> = None;
        let mut results: Option<d3d::ID3D12Resource> = None;
        let mut mapped = std::ptr::null_mut();
        // SAFETY: plain object creation with valid descriptions; the
        // read-back buffer stays mapped for the process.
        unsafe {
            device.CreateQueryHeap(
                &d3d::D3D12_QUERY_HEAP_DESC { Type: d3d::D3D12_QUERY_HEAP_TYPE_OCCLUSION, Count: BLOCK, NodeMask: 0 },
                &mut heap,
            )?;
            device.CreateCommittedResource(
                &d3d::D3D12_HEAP_PROPERTIES { Type: d3d::D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                d3d::D3D12_HEAP_FLAG_NONE,
                &d3d::D3D12_RESOURCE_DESC {
                    Dimension: d3d::D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: u64::from(BLOCK) * 8,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: d3d::D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                },
                d3d::D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut results,
            )?;
            let results = results.ok_or_else(windows::core::Error::empty)?;
            results.Map(0, None, Some(&mut mapped))?;
            crate::host::name(&results, || "occlusion segment counts".into());
            Ok(Block { heap: heap.ok_or_else(windows::core::Error::empty)?, results, mapped: mapped.cast() })
        }
    })();
    match made {
        Ok(block) => Some(block),
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(error = %e, "OCCLUSION: no host query heap; the title's queries keep the plausible value"));
            None
        }
    }
}

/// The title's `BeginQuery` of an occlusion query on host list `list`.
pub(crate) fn begin(list: &HostList, heap: This, index: u32) {
    let Some((tallies, count)) = tallies_of(heap) else { return };
    if index >= count {
        stats::add(stats::OUTSIDE_HEAP, 1);
        return;
    }
    stats::add(stats::BEGUN, 1);
    let segments = list.queries();
    let mut inner = segments.lock();
    inner.keep(tallies);
    inner.around(list, |inner| {
        // Begun again while live: it starts over.
        inner.live.retain(|q| !q.is(tallies, index));
        if inner.live.len() >= LIVE_MOST {
            plausible(list, tallies, index, stats::TOO_MANY);
            return;
        }
        inner.live.push(Live {
            tallies: tallies.clone(),
            index,
            pending: Vec::new(),
            zero_first: true,
            draws: 0,
            recorded: 0,
            starved: false,
        });
    });
    segments.any_live.store(!inner.live.is_empty(), Ordering::Relaxed);
}

/// The title's `EndQuery` of an occlusion query on host list `list`.
pub(crate) fn end(list: &HostList, heap: This, index: u32) {
    let Some((tallies, count)) = tallies_of(heap) else { return };
    if index >= count {
        stats::add(stats::OUTSIDE_HEAP, 1);
        return;
    }
    let segments = list.queries();
    let mut inner = segments.lock();
    inner.keep(tallies);
    let Some(at) = inner.live.iter().position(|q| q.is(tallies, index)) else {
        plausible(list, tallies, index, stats::NOT_BEGUN_HERE);
        return;
    };
    let mut ended = None;
    inner.around(list, |inner| ended = Some(inner.live.remove(at)));
    if let Some(mut q) = ended {
        inner.write_counts(list, &mut q);
        if q.starved {
            plausible(list, &q.tallies, q.index, stats::NO_SLOT);
        } else if q.draws > 0 && q.recorded == 0 {
            plausible(list, &q.tallies, q.index, stats::NO_DRAW_RECORDED);
        }
    }
    segments.any_live.store(!inner.live.is_empty(), Ordering::Relaxed);
}

/// A title draw on `list`, `recorded` on the host or not.
pub(crate) fn drawn(list: &HostList, recorded: bool) {
    let segments = list.queries();
    if !segments.any_live.load(Ordering::Relaxed) {
        return;
    }
    for q in &mut segments.lock().live {
        q.draws += 1;
        q.recorded += u32::from(recorded);
    }
}

/// `list` is closed at a cut (`crate::list`): what its live queries counted
/// so far is written, and they go on in the next part ([`carry_in`]).
pub(crate) fn carry_out(list: &HostList) -> Vec<Live> {
    let segments = list.queries();
    let mut inner = segments.lock();
    if inner.live.is_empty() {
        return Vec::new();
    }
    let mut carried = Vec::new();
    inner.around(list, |inner| carried = std::mem::take(&mut inner.live));
    for q in &mut carried {
        inner.write_counts(list, q);
    }
    segments.any_live.store(false, Ordering::Relaxed);
    stats::add(stats::CARRIED, carried.len() as u64);
    carried
}

/// The queries `carried` from the part before go on in `list`.
pub(crate) fn carry_in(list: &HostList, carried: Vec<Live>) {
    if carried.is_empty() {
        return;
    }
    let segments = list.queries();
    let mut inner = segments.lock();
    for q in &carried {
        inner.keep(&q.tallies);
    }
    inner.around(list, |inner| inner.live = carried);
    segments.any_live.store(true, Ordering::Relaxed);
}

/// Before `list` closes: the running segment ends, live queries keep the
/// plausible value, and the slots used are resolved into the read-back
/// buffers.
pub(crate) fn close(list: &HostList) {
    let segments = list.queries();
    let mut inner = segments.lock();
    if inner.next == 0 && inner.live.is_empty() {
        return;
    }
    let mut still = Vec::new();
    inner.around(list, |inner| still = std::mem::take(&mut inner.live));
    for q in still {
        plausible(list, &q.tallies, q.index, stats::LIVE_AT_CLOSE);
    }
    segments.any_live.store(false, Ordering::Relaxed);
    let used = inner.next;
    for (i, block) in inner.blocks.iter().enumerate() {
        let first = i as u32 * BLOCK;
        if first >= used {
            break;
        }
        // SAFETY: an open list; our heap and buffer, slots begun and ended on it.
        unsafe {
            list.list.ResolveQueryData(
                &block.heap,
                d3d::D3D12_QUERY_TYPE_OCCLUSION,
                0,
                (used - first).min(BLOCK),
                &block.results,
                0,
            )
        };
    }
}

/// `list` is reset: its slots are free again, the tallies it kept let go.
pub(crate) fn reset(list: &HostList) {
    let segments = list.queries();
    let mut inner = segments.lock();
    inner.next = 0;
    inner.running = None;
    inner.live.clear();
    inner.kept.clear();
    segments.any_live.store(false, Ordering::Relaxed);
}
