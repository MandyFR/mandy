//! A list's host render target and depth views kept for the same views
//! (`LEONIDA_TARGET_VIEW_CACHE`, off by default): a set of the targets
//! names in a small heap of the state's own the view made for the same host
//! texture and description before, instead of making it again in the
//! thread's own slots (`Host::rtv`, `Host::dsv`). D3D12 copies the
//! descriptors at `OMSetRenderTargets`, so a slot written again after the
//! call changes nothing recorded; within one call, the slots it names are
//! not taken for another view ([`Ring::take`]).
//!
//! Each view holds its texture: the address of a texture the title released
//! cannot come back as another's under a kept view. The views are let go
//! at the state's reset and when its list has run. Ported from a GPL-3.0
//! port (see docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_DEPTH_STENCIL_VIEW_DESC, D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_TYPE,
    D3D12_DESCRIPTOR_HEAP_TYPE_DSV, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, D3D12_RENDER_TARGET_VIEW_DESC, ID3D12DescriptorHeap,
    ID3D12Resource,
};
use windows::core::Interface;

static FOUND: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);

/// Render target views kept: twice the targets a set names at most.
const RTV_SLOTS: usize = 16;
/// Depth views kept.
const DSV_SLOTS: usize = 4;

/// Whether the switch is on (read once).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = switch_of(std::env::var("LEONIDA_TARGET_VIEW_CACHE").ok().as_deref());
        if on {
            tracing::info!("perf: render target and depth views kept by each list for the same views (LEONIDA_TARGET_VIEW_CACHE)");
        }
        on
    })
}

fn switch_of(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| ["1", "on", "true", "yes"].iter().any(|w| v.eq_ignore_ascii_case(w)))
}

/// With `LEONIDA_PHASE_STATS=1`, with its line: the views found again and
/// made, a frame.
pub(crate) fn report(frames: u64) {
    let found = FOUND.swap(0, Ordering::Relaxed);
    let made = MADE.swap(0, Ordering::Relaxed);
    if !on() || frames == 0 {
        return;
    }
    let n = frames as f64;
    tracing::info!(
        "target view cache (LEONIDA_TARGET_VIEW_CACHE), per frame over {frames} frames: {:.1} views found again, {:.1} made",
        found as f64 / n,
        made as f64 / n,
    );
}

/// A view by what makes it: the host texture (0 for a typed null view),
/// whether it has a description, and the description's words.
pub(super) type Key = (usize, bool, [u32; 10]);

/// `N` slots of views by key, taken round the ring; the slots a set of
/// targets names (its stamp) are not taken again by that set.
pub(super) struct Ring<T, const N: usize> {
    keys: [Option<Key>; N],
    held: [Option<T>; N],
    stamps: [u64; N],
    next: usize,
}

impl<T, const N: usize> Default for Ring<T, N> {
    fn default() -> Self {
        Self { keys: [None; N], held: std::array::from_fn(|_| None), stamps: [0; N], next: 0 }
    }
}

impl<T, const N: usize> Ring<T, N> {
    /// Lets every view go.
    pub(super) fn clear(&mut self) {
        self.keys = [None; N];
        self.held.iter_mut().for_each(|h| *h = None);
        self.stamps = [0; N];
        self.next = 0;
    }

    /// The slot of the view of `key` for the set `stamp` (not 0), and
    /// whether it is to be made: one kept, or the next slot round the ring
    /// that this set does not name, now `key`'s and holding `held`. `None`
    /// if every slot is named by this set.
    pub(super) fn take(&mut self, key: Key, stamp: u64, held: impl FnOnce() -> Option<T>) -> Option<(usize, bool)> {
        if let Some(i) = self.keys.iter().position(|k| *k == Some(key)) {
            self.stamps[i] = stamp;
            return Some((i, false));
        }
        let i = (0..N).map(|k| (self.next + k) % N).find(|&i| self.stamps[i] != stamp)?;
        self.next = (i + 1) % N;
        self.keys[i] = Some(key);
        self.held[i] = held();
        self.stamps[i] = stamp;
        Some((i, true))
    }
}

/// A heap of `kind` with `n` views, not shader visible, with its step.
fn heap(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device, kind: D3D12_DESCRIPTOR_HEAP_TYPE, n: usize) -> Option<(ID3D12DescriptorHeap, usize)> {
    // SAFETY: plain creations and queries on our device.
    unsafe {
        let heap = device
            .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: n as u32, ..Default::default() })
            .ok()?;
        Some((heap, device.GetDescriptorHandleIncrementSize(kind) as usize))
    }
}

/// The state's own target views ([`Ring`]), in heaps made at its first view.
#[derive(Default)]
pub(super) struct TargetViews {
    heaps: Option<[(ID3D12DescriptorHeap, usize); 2]>,
    failed: bool,
    rtvs: Ring<ID3D12Resource, RTV_SLOTS>,
    dsvs: Ring<ID3D12Resource, DSV_SLOTS>,
    stamp: u64,
}

impl TargetViews {
    /// Lets every view and the textures they hold go (the heaps stay).
    pub(super) fn clear(&mut self) {
        self.rtvs.clear();
        self.dsvs.clear();
    }

    /// A new set of targets begins: the slots it names are its own until
    /// the next.
    pub(super) fn begin(&mut self) {
        self.stamp += 1;
    }

    fn heaps(&mut self, host: &crate::host::Host) -> Option<&[(ID3D12DescriptorHeap, usize); 2]> {
        if self.heaps.is_none() && !self.failed {
            self.heaps = heap(&host.device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, RTV_SLOTS)
                .zip(heap(&host.device, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, DSV_SLOTS))
                .map(|(r, d)| [r, d]);
            if self.heaps.is_none() {
                self.failed = true;
                tracing::warn!("target view cache: no heap for a list's views; views made in the thread's slots");
            }
        }
        self.heaps.as_ref()
    }

    /// A render target view as `Host::rtv` makes it at `slot` (a view of a
    /// mip or slice the texture lacks is a typed null view), kept by the
    /// state; `None` where none can be kept (the caller makes it in the
    /// thread's slot).
    pub(super) fn rtv(
        &mut self,
        host: &crate::host::Host,
        resource: Option<&ID3D12Resource>,
        desc: Option<&D3D12_RENDER_TARGET_VIEW_DESC>,
    ) -> Option<D3D12_CPU_DESCRIPTOR_HANDLE> {
        let stamp = self.stamp;
        let start = {
            let [(rtvs, step), _] = self.heaps(host)?;
            // SAFETY: a live heap.
            (unsafe { rtvs.GetCPUDescriptorHandleForHeapStart() }, *step)
        };
        let key = key_of(resource, desc);
        let (i, make) = self.rtvs.take(key, stamp, || resource.cloned())?;
        let handle = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.0.ptr + i * start.1 };
        count(make);
        if make {
            let resource = match (resource, desc) {
                (Some(texture), Some(d))
                    if !crate::descriptor::host::in_texture(texture, &crate::descriptor::host::view_words(d), 2, true) =>
                {
                    None
                }
                _ => resource,
            };
            // SAFETY: a slot of the state's heap; a live resource the slot
            // holds, or none with a description (a typed null view).
            unsafe { host.device.CreateRenderTargetView(resource, desc.map(std::ptr::from_ref), handle) };
        }
        Some(handle)
    }

    /// A depth view as `Host::dsv` makes it, kept by the state; `None` where
    /// none can be kept.
    pub(super) fn dsv(
        &mut self,
        host: &crate::host::Host,
        resource: &ID3D12Resource,
        desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>,
    ) -> Option<D3D12_CPU_DESCRIPTOR_HANDLE> {
        let stamp = self.stamp;
        let start = {
            let [_, (dsvs, step)] = self.heaps(host)?;
            // SAFETY: a live heap.
            (unsafe { dsvs.GetCPUDescriptorHandleForHeapStart() }, *step)
        };
        let key = key_of(Some(resource), desc);
        let (i, make) = self.dsvs.take(key, stamp, || Some(resource.clone()))?;
        let handle = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.0.ptr + i * start.1 };
        count(make);
        if make {
            // SAFETY: a slot of the state's heap and a live resource it holds.
            unsafe { host.device.CreateDepthStencilView(resource, desc.map(std::ptr::from_ref), handle) };
        }
        Some(handle)
    }
}

fn count(made: bool) {
    if made {
        MADE.fetch_add(1, Ordering::Relaxed);
    } else {
        FOUND.fetch_add(1, Ordering::Relaxed);
    }
}

fn key_of<T>(resource: Option<&ID3D12Resource>, desc: Option<&T>) -> Key {
    (
        resource.map_or(0, |r| r.as_raw() as usize),
        desc.is_some(),
        desc.map_or([0; 10], crate::descriptor::host::view_words),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(texture: usize, word: u32) -> Key {
        (texture, true, [word, 4, 0, 0, 0, 0, 0, 0, 0, 0])
    }

    #[test]
    fn switch_is_off_unless_asked() {
        assert!(!switch_of(None));
        assert!(!switch_of(Some("0")));
        assert!(switch_of(Some("1")));
        assert!(switch_of(Some(" yes ")));
    }

    #[test]
    fn a_view_is_found_again_for_the_same_key_only() {
        let mut ring = Ring::<u32, 4>::default();
        assert_eq!(ring.take(key(1, 28), 1, || Some(1)), Some((0, true)));
        assert_eq!(ring.take(key(1, 28), 2, || Some(1)), Some((0, false)));
        // Another texture, another description, none: made.
        assert_eq!(ring.take(key(2, 28), 2, || Some(2)), Some((1, true)));
        assert_eq!(ring.take(key(1, 29), 2, || Some(3)), Some((2, true)));
        assert_eq!(ring.take((1, false, [0; 10]), 2, || Some(4)), Some((3, true)));
        // Let go: made again.
        ring.clear();
        assert_eq!(ring.take(key(1, 28), 3, || Some(1)), Some((0, true)));
        assert!(ring.held[1].is_none());
    }

    #[test]
    fn a_set_never_takes_the_slots_it_names() {
        let mut ring = Ring::<u32, 4>::default();
        // Set 1 names slots 0 and 1; set 2 names slot 1 again, then three
        // new views: slot 1 is passed over, and a fifth has no room.
        ring.take(key(1, 0), 1, || None);
        ring.take(key(2, 0), 1, || None);
        assert_eq!(ring.take(key(2, 0), 2, || None), Some((1, false)));
        assert_eq!(ring.take(key(3, 0), 2, || None), Some((2, true)));
        assert_eq!(ring.take(key(4, 0), 2, || None), Some((3, true)));
        assert_eq!(ring.take(key(5, 0), 2, || None), Some((0, true)));
        assert_eq!(ring.take(key(6, 0), 2, || None), None);
        // The next set takes them again, round the ring.
        assert_eq!(ring.take(key(6, 0), 3, || None), Some((1, true)));
    }

    #[test]
    fn a_view_holds_its_texture_until_its_slot_is_taken() {
        let held = std::rc::Rc::new(());
        let mut ring = Ring::<std::rc::Rc<()>, 2>::default();
        ring.take(key(1, 0), 1, || Some(held.clone()));
        assert_eq!(std::rc::Rc::strong_count(&held), 2);
        ring.take(key(2, 0), 2, || None);
        ring.take(key(3, 0), 3, || None);
        assert_eq!(std::rc::Rc::strong_count(&held), 1);
        ring.take(key(1, 0), 4, || Some(held.clone()));
        ring.clear();
        assert_eq!(std::rc::Rc::strong_count(&held), 1);
    }
}
