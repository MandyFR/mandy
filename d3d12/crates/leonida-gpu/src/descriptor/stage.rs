//! What the title's texture events (`crate::texevents`) and the pieces of streamed buffers (`crate::pieces`) tell the
//! descriptor layer about title memory whose answer changed, and the hasher of the layer's per-list maps.
//!
//! The model keeps a table of staged views by address here and drops the entries a change or a departure meets. Ours
//! keeps no such table: a placed view's record names its shape and address by words and is made again by the next
//! texture pass of its slots ([`super::host::levels_changed`]). So [`changed`] and [`left`] tell that pass about a
//! single address (what the texture events say: the start of an object) and leave a longer range, which only buffer
//! views of pieces name, to the host copies' own lookup, which asks by address at every draw
//! (`docs/event-memory-gaps.md`).

use std::hash::Hasher;

use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

/// On lines of memory of its own (64 bytes each): what recording threads
/// write, kept off the lines of what every one of them reads at each view
/// it names (a write to a line sends it from the other processors' caches).
#[repr(align(64))]
struct Apart<T>(T);

impl<T> std::ops::Deref for Apart<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

#[allow(dead_code)] // the region's slots are handed out by the staged views (the next steps of the port)
struct Heap {
    /// Held for its slots.
    _heap: ID3D12DescriptorHeap,
    cpu: usize,
    step: usize,
    /// The heap's slot of staging slot 0 (the region's first slot in the
    /// shader-visible view heap), and how many staging slots there are.
    base: u32,
    slots: u32,
    /// Where the raw twins of the heap's slots start (`super::host::HostHeap`'s `raw`; 0: the heap has none): the
    /// twin of staging slot `s` is heap slot `base + s + raw`.
    raw: u32,
    /// Slots never handed out start here.
    next: Apart<AtomicU32>,
    /// The heap's table of strides, by which a slot's raw twin begins early (`super::host::write_shift`).
    shifts: Option<Arc<super::host::Shifts>>,
    /// Slots given back.
    free: Apart<Mutex<Vec<u32>>>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Heap {}
// SAFETY: as above.
unsafe impl Sync for Heap {}

impl Heap {
    /// Staging slots `base..base + slots` of the shader-visible view heap `heap` (its slot 0 at `cpu`, `step` bytes
    /// apart, its raw twins `raw` slots on), its table of strides `shifts`.
    fn new(
        heap: &ID3D12DescriptorHeap,
        cpu: usize,
        step: u32,
        base: u32,
        slots: u32,
        raw: u32,
        shifts: Option<Arc<super::host::Shifts>>,
    ) -> Self {
        Heap {
            _heap: heap.clone(),
            cpu: cpu + base as usize * step as usize,
            step: step as usize,
            base,
            slots,
            raw,
            next: Apart(AtomicU32::new(0)),
            shifts,
            free: Apart(Mutex::new(Vec::new())),
        }
    }
}

/// The region of the shader-visible view heap made first
/// (`super::host::HostHeap::new`).
static REGION: Apart<OnceLock<Heap>> = Apart(OnceLock::new());

/// Staging slots `base..base + slots` of the
/// shader-visible view heap `heap` (its slot 0 at `cpu`, `step` bytes
/// apart, the raw twin of its slot `i` at `i + raw` where `raw` is not 0) hold the staged views; its table of
/// strides is `shifts`. The first view heap made gives them; a later one is told
/// nothing.
pub(crate) fn use_region(
    heap: &ID3D12DescriptorHeap,
    cpu: usize,
    step: u32,
    base: u32,
    slots: u32,
    raw: u32,
    shifts: Option<Arc<super::host::Shifts>>,
) {
    let made = REGION.set(Heap::new(heap, cpu, step, base, slots, raw, shifts));
    if made.is_err() {
        tracing::warn!("staged views: a second shader-visible view heap, the lists of its tables name single slots, not staged views");
    }
}

/// Whether `heap` is the view heap that holds the staged views.
pub(crate) fn region_in(heap: &ID3D12DescriptorHeap) -> bool {
    REGION.get().is_some_and(|r| windows::core::Interface::as_raw(&r._heap) == windows::core::Interface::as_raw(heap))
}

fn heap() -> Option<&'static Heap> {
    REGION.get()
}

/// The staging slot heap slot `index` is, numbered from 0 (`crate::draw`'s
/// bits per slot); none outside the region.
pub(crate) fn numbered(index: u32) -> Option<usize> {
    let heap = heap()?;
    index.checked_sub(heap.base).filter(|&n| n < heap.slots).map(|n| n as usize)
}

/// Where staging slot `slot` is.
#[allow(dead_code)] // as `Heap`
fn cpu(heap: &Heap, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
    D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.cpu + slot as usize * heap.step }
}

/// Where the raw twin of staging slot `slot` is, if the heap has twins.
#[allow(dead_code)] // as `Heap`
fn twin(heap: &Heap, slot: u32) -> Option<D3D12_CPU_DESCRIPTOR_HANDLE> {
    (heap.raw != 0).then(|| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.cpu + (slot + heap.raw) as usize * heap.step })
}

/// The root SRV `t<SLOT_TABLES>` in the translator's root constant-buffer space (`leonida_shader::emit::ROOT_CBV_SPACE`):
/// a raw buffer of host view slots the host binds for a stage that reads a view table's descriptors, the lists of
/// the draw's tables (`crate::draw`, step 3 of the views' port).
///
/// The model numbers it 252, which is `SLOT_TABLE_STRIDES` here and is read by the translator already; changing that
/// would change the translator's output for everyone. These two are the first free numbers below our top block
/// (`SLOT_MESH_IN` 250 to `SLOT_STRIDES` 255; 242..=247 stay free): `docs/event-memory-gaps.md`. The translator's own
/// constants of them come with its change (`crates/leonida-shader/src/emit/shader.rs`), which takes these values.
#[allow(dead_code)] // read by the translator's change and the draw's binds, which come after this one
pub(crate) const SLOT_TABLES: u8 = 249;
/// The root SRV `t<SLOT_SHIFTS>` of a stage that reads a buffer through a descriptor from a table or the view heap: a
/// raw buffer of `SLOT_STRIDES_COUNT` dwords, dword `i` the bytes (0, 4, 8 or 12) by which the raw view at host view
/// heap slot `i` begins before the console's view it was made from. The model numbers it 253, which is our `SLOT_FAULTS`
/// (a root UAV; an SRV of the same number would not clash, so 248 is a choice, not forced).
#[allow(dead_code)] // as `SLOT_TABLES`
pub(crate) const SLOT_SHIFTS: u8 = 248;

/// The five words a view's record carries after its first three ([`super::Record::carried`]), made when the title makes
/// the view. Zero for now: the staged views (the next steps of the port) fill them.
pub(crate) fn carry(_view: &super::View, _i: u32, _generation: u32) -> [u32; 5] {
    [0; 5]
}

/// The host copy that answers for addresses in `[start, end)` may be another from now on, or the texture object
/// there is another: the slots that show a placed texture at `start` are made again at the next texture pass.
pub(crate) fn changed(start: u64, end: u64) {
    if end == start.wrapping_add(1) {
        super::host::levels_changed(start);
    }
}

/// What lay in `[start, end)` lies there no more (a registry's entries removed, a mip handle released, a piece
/// released): as [`changed`], the slots that show a placed texture at `start` are made again.
pub(crate) fn left(start: u64, end: u64) {
    changed(start, end.min(start.saturating_add(1)));
}

/// Hashes a record's two words; and the keys of the per-list maps (`crate::host::FastMap`): pointers, addresses and
/// small numbers, each word mixed once (no SipHash).
#[derive(Default)]
pub(crate) struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u64(&mut self, x: u64) {
        let h = (self.0 ^ x ^ (x >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 29);
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64);
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(u64::from(x));
    }
    fn write_u8(&mut self, x: u8) {
        self.write_u64(u64::from(x));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, BuildHasherDefault};

    #[test]
    fn the_two_slots_collide_with_no_root_view_of_the_translator() {
        use leonida_shader::emit::{
            SLOT_FAULTS, SLOT_MEMORY, SLOT_MESH_IN, SLOT_MESH_OUT, SLOT_STRIDES, SLOT_TLAS_BASE, SLOT_TLAS_MAX,
        };
        // (`SLOT_TABLE_STRIDES` of `emit/shader.rs`, which the translator does not export.)
        const SLOT_TABLE_STRIDES: u8 = 252;
        let taken = [SLOT_FAULTS, SLOT_MEMORY, SLOT_MESH_IN, SLOT_MESH_OUT, SLOT_STRIDES, SLOT_TABLE_STRIDES];
        for ours in [SLOT_TABLES, SLOT_SHIFTS] {
            assert!(!taken.contains(&ours), "slot {ours} is another root view's");
            assert!(!(SLOT_TLAS_BASE..=SLOT_TLAS_MAX).contains(&ours), "slot {ours} is in the acceleration structures' range");
        }
        assert_ne!(SLOT_TABLES, SLOT_SHIFTS);
    }

    /// Staging slot `s` of a region at heap slot `base` is heap slot `base + s`, and its raw twin is heap slot
    /// `base + s + raw` (none where the heap has no twins).
    #[test]
    fn a_staging_slot_and_its_twin_lie_raw_slots_apart() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU
        };
        // SAFETY: plain heap creation.
        let Ok(made) = (unsafe {
            host.device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 16,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        }) else {
            return;
        };
        // SAFETY: a live heap.
        let (start, step) = unsafe {
            (
                made.GetCPUDescriptorHandleForHeapStart().ptr,
                host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize,
            )
        };
        let twinned = Heap::new(&made, start, step as u32, 2, 3, 8, None);
        assert_eq!(cpu(&twinned, 1).ptr, start + 3 * step);
        assert_eq!(twin(&twinned, 1).map(|t| t.ptr), Some(start + 11 * step));
        let lone = Heap::new(&made, start, step as u32, 2, 3, 0, None);
        assert_eq!(cpu(&lone, 2).ptr, start + 4 * step);
        assert!(twin(&lone, 2).is_none());
    }

    #[test]
    fn keys_a_few_bytes_apart_hash_apart_and_the_same_key_the_same() {
        let h = |k: u64| BuildHasherDefault::<KeyHasher>::default().hash_one(k);
        assert_eq!(h(0x1000), h(0x1000));
        let all: std::collections::BTreeSet<u64> = (0..4096u64).map(|i| h(0x7ff0_0000_0000 + i * 16)).collect();
        assert_eq!(all.len(), 4096);
    }
}
