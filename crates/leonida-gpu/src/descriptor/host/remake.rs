//! The views of the slots a drain makes again together
//! (`LEONIDA_REMAKE_BATCH`, `super::super::remake_batch`): the slots that show
//! one mip handle mostly ask for the same view of the same texture, made once
//! in a CPU-only heap of ours and copied to each. Ported from a GPL-3.0 port
//! (see docs/credits.md).

use windows::Win32::Graphics::Direct3D12::*;

use crate::texevents::Hosted;

const BATCH_SRVS: u32 = 256;

/// The texture's address and the view's words.
pub(super) type SrvKey = (usize, [u32; 10]);

pub(super) struct CachedSrv<O> {
    cpu: D3D12_CPU_DESCRIPTOR_HANDLE,
    // Pin the write-once resource so its raw address cannot be recycled.
    _owner: O,
}

/// A CPU-only heap of [`BATCH_SRVS`] slots. The title can rewrite a slot of
/// its own as soon as its made lock is let go: only copy from private CPU
/// descriptors, never from a previous destination.
struct Scratch {
    _heap: ID3D12DescriptorHeap,
    cpu: usize,
    step: usize,
}

#[derive(Default)]
pub(super) struct SrvCache {
    scratch: std::cell::OnceCell<Option<Scratch>>,
    entries: crate::host::FastMap<SrvKey, CachedSrv<std::sync::Arc<Hosted>>>,
}

thread_local! {
    static SPARE_SRVS: std::cell::Cell<SrvCache> = std::cell::Cell::default();
}

/// One call of `remake_batch`. The batch owns the scratch even on reentry.
pub(crate) struct RemakeBatch(SrvCache);

impl RemakeBatch {
    pub(crate) fn new() -> Self {
        Self(SPARE_SRVS.try_with(std::cell::Cell::take).unwrap_or_default())
    }
}

impl Drop for RemakeBatch {
    fn drop(&mut self) {
        let mut cache = std::mem::take(&mut self.0);
        cache.entries.clear();
        let _ = SPARE_SRVS.try_with(|spare| spare.set(cache));
    }
}

fn srv_scratch(device: &ID3D12Device) -> Option<Scratch> {
    let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    // SAFETY: the global host device lives for the process. The scratch
    // heap is CPU-only and never registered for title or staged writes.
    unsafe {
        let heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: BATCH_SRVS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            })
            .ok()?;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart().ptr;
        Some(Scratch { _heap: heap, cpu, step: device.GetDescriptorHandleIncrementSize(kind) as usize })
    }
}

impl RemakeBatch {
    /// The view `words` of `texture` at `dst`, made by `create` where the
    /// batch has none, and copied from its own. Whether there is a view.
    pub(super) fn srv(
        &mut self,
        device: &ID3D12Device,
        texture: &ID3D12Resource,
        words: &[u32; 10],
        owner: &std::sync::Arc<Hosted>,
        dst: D3D12_CPU_DESCRIPTOR_HANDLE,
        create: impl FnOnce(D3D12_CPU_DESCRIPTOR_HANDLE) -> bool,
    ) -> bool {
        use windows::core::Interface;
        let SrvCache { scratch, entries } = &mut self.0;
        write_batch_srv(
            entries,
            (texture.as_raw() as usize, *words),
            owner,
            dst,
            |i| {
                let s = scratch.get_or_init(|| srv_scratch(device)).as_ref()?;
                Some(D3D12_CPU_DESCRIPTOR_HANDLE { ptr: s.cpu + i as usize * s.step })
            },
            create,
            // SAFETY: a slot of our heap, and one of the CPU-only heap that
            // this thread alone writes.
            |dst, src| unsafe { device.CopyDescriptorsSimple(1, dst, src, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) },
        )
    }
}

/// A full or unavailable scratch heap falls back to direct construction.
/// Refused views are never cached.
fn write_batch_srv<O: Clone>(
    entries: &mut crate::host::FastMap<SrvKey, CachedSrv<O>>,
    key: SrvKey,
    owner: &O,
    dst: D3D12_CPU_DESCRIPTOR_HANDLE,
    scratch: impl FnOnce(u32) -> Option<D3D12_CPU_DESCRIPTOR_HANDLE>,
    create: impl FnOnce(D3D12_CPU_DESCRIPTOR_HANDLE) -> bool,
    copy: impl FnOnce(D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_CPU_DESCRIPTOR_HANDLE),
) -> bool {
    let next = entries.len() as u32;
    let cached = match entries.entry(key) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => {
            let Some(cpu) = (next < BATCH_SRVS).then(|| scratch(next)).flatten() else {
                return create(dst);
            };
            if !create(cpu) {
                return false;
            }
            e.insert(CachedSrv { cpu, _owner: owner.clone() })
        }
    };
    copy(dst, cached.cpu);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remake_batch_dedups_identical_tex_desc_srvs() {
        use std::cell::Cell;
        use std::sync::Arc;

        let owner = Arc::new(());
        let mut entries = crate::host::FastMap::default();
        let cpu = |ptr| D3D12_CPU_DESCRIPTOR_HANDLE { ptr };
        let words = [28, 5, 5768, 0, 1, 4, 0, 2, 0, 0];
        let key = (17, words);
        // Mock D3D12 storage with disjoint title and private CPU ranges.
        let slots = [const { Cell::new(None) }; 64];
        let creates = Cell::new(0);
        let mut write = |dst, key| {
            write_batch_srv(
                &mut entries,
                key,
                &owner,
                cpu(dst),
                |i| Some(cpu(32 + i as usize)),
                |at| {
                    creates.set(creates.get() + 1);
                    slots[at.ptr].set(Some(key));
                    true
                },
                |dst, src| {
                    assert!(src.ptr >= 32);
                    slots[dst.ptr].set(slots[src.ptr].get());
                },
            )
        };
        for i in 0..10 {
            assert!(write(i, key));
            assert_eq!(slots[i].get(), Some(key));
        }
        assert_eq!(creates.get(), 1);
        // The title replaces the first destination, followed by duplicate
        // handles and a change of resource or any SRV word.
        slots[0].set(None);
        assert!(write(1, key));
        assert_eq!(slots[1].get(), Some(key));
        assert!(write(0, (18, words)));
        for i in 0..10 {
            let mut changed = words;
            changed[i] ^= 1;
            assert!(write(0, (17, changed)));
            assert_eq!(slots[0].get(), Some((17, changed)));
        }
        assert!(write(0, key));
        assert_eq!(slots[0].get(), Some(key));
        assert_eq!(creates.get(), 12);
        assert_eq!(Arc::strong_count(&owner), 13);
        entries.clear();
        assert_eq!(Arc::strong_count(&owner), 1);
    }

    #[test]
    fn batch_srv_refusal_and_scratch_failure_do_not_seed_the_cache() {
        let mut entries = crate::host::FastMap::default();
        let dst = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: 1 };
        let scratch = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: 2 };
        for target in [Some(scratch), None] {
            let made = write_batch_srv(
                &mut entries,
                (17, [0; 10]),
                &(),
                dst,
                |_| target,
                |at| {
                    assert_eq!(at.ptr, target.unwrap_or(dst).ptr);
                    at.ptr == dst.ptr
                },
                |_, _| panic!("invalid scratch copy"),
            );
            assert_eq!(made, target.is_none());
            assert!(entries.is_empty());
        }
    }
}
