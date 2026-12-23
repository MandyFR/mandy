//! The zeros of a new heap, for the past pool's heaps that the next pool takes
//! over (`super::past_heap`; `LEONIDA_RESIZE_ZERO_POOL`, on by default).
//!
//! Nearly all the title's textures in its alias pool are written whole before they
//! are read, and find another member's bytes at their first use in any heap. Four
//! kinds are read where nothing wrote them (`crate::barriers`, `zeros/kinds.txt`,
//! the lines `read`). One, the lighting's targets of half the render size
//! (R11G11B10), is why such targets keep memory of their own (`crate::poolheap`,
//! `Own::HALF`): what is never written there is zero for as long as the heap lives,
//! as the host gives a new heap zeros (none of the layer's is asked for without).
//! In a past heap it was whatever the past layout had there, for as long as that one
//! lived: outlines in colour over what stands before the water at night, until the
//! next start or a change to a size the heap did not serve.
//!
//! So the heaps are given zeros, whole. Not those textures at the title's first
//! discard of them: a heap of zeros is what a new one is, for every member there is
//! and whatever reads it first, and no barrier of any frame is looked at for it. One
//! list, once a change, sent and waited for while the card has nothing else to do:
//! 13 ms for 960 MB in 60 heaps on an RTX 4070 Laptop, of a reset of 1.1 to 2 s.
//! What it took is in the line on the change (`pool_zeroed_ms`), which says how many
//! heaps were given zeros since the start too (`heaps_zeroed`): it moves with a
//! change alone.
//!
//! `LEONIDA_RESIZE_ZERO_POOL=look`: a loud colour in place of the zeros. What a
//! picture shows of it after a change is read before it is written.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::IDLE;
use crate::perf_flags::ZeroPool;

/// The heaps given zeros since the start.
static ZEROED: AtomicU64 = AtomicU64::new(0);

pub(super) fn heaps_zeroed() -> u64 {
    ZEROED.load(Relaxed)
}

/// Whether a heap of `flags` can be given them: one that takes buffers. (On a card
/// whose heaps hold one kind of resource each, that of the targets takes none: the
/// next layout has a new one.) So with nothing to give.
pub(super) fn can_be_given(flags: D3D12_HEAP_FLAGS) -> bool {
    !flags.contains(D3D12_HEAP_FLAG_DENY_BUFFERS) || crate::perf_flags::zero_pool() == ZeroPool::Off
}

/// The bytes a copy takes from the source at once.
const SOURCE: u64 = 16 << 20;
/// Bright and finite in every float format, and as the bits a copy writes.
const LOUD: u32 = 0x7bff_7bff;

/// Fills `heaps`, which nothing uses, with zeros, ahead of all that is sent to the
/// graphics queue from here. The milliseconds it took, or why it was not done.
pub(super) fn give(heaps: &[ID3D12Heap], how: ZeroPool) -> Result<f64, String> {
    let began = Instant::now();
    let host = crate::host::host_if_initialized().ok_or("no device")?;
    let fail = |e: windows::core::Error| format!("refused by the host: {e}");
    let source = match how {
        ZeroPool::Off => return Err("turned off".to_owned()),
        // (A new buffer holds zeros, as a new heap does.)
        ZeroPool::On => host.uav_buffer(crate::hostmem::Pool::Copies, SOURCE),
        ZeroPool::Look => loud(&host.device),
    };
    let source = source.ok_or("no memory for the source")?;
    let mut whole = Vec::with_capacity(heaps.len());
    for heap in heaps {
        let bytes = crate::poolheap::heap_size(heap);
        whole.push((host.uav_buffer_from(heap, 0, bytes).ok_or("no buffer over a heap")?, bytes));
    }
    // SAFETY: plain creations on a live device; a list of copies between live buffers inside their bounds, sent to the
    // graphics queue under its lock and waited for before any of it is let go. The heaps are used by nothing: the past
    // layout's members are named by no list, and none of the next exists yet.
    unsafe {
        let device = &host.device;
        let allocator: ID3D12CommandAllocator =
            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(fail)?;
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).map_err(fail)?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(fail)?;
        for (buffer, bytes) in &whole {
            for at in (0..*bytes).step_by(SOURCE as usize) {
                list.CopyBufferRegion(buffer, at, &source, 0, SOURCE.min(bytes - at));
            }
        }
        list.Close().map_err(fail)?;
        let lists = [Some(list.cast::<ID3D12CommandList>().map_err(fail)?)];
        crate::host::sendprep::on_graphics(host, |queue| {
            // (pagein: not gated: the list names buffers of the layer's own alone, no texture still paged in; this
            // thread waits for it, and would for those.)
            queue.ExecuteCommandLists(&lists);
            queue.Signal(&fence, 1)
        })
        .map_err(fail)?;
        while fence.GetCompletedValue() == 0 {
            if began.elapsed() >= IDLE {
                // (It is done all the same, ahead of what is sent after it.)
                std::mem::forget((lists, list, allocator, fence, source, whole));
                return Err("sent, and not done in time to be waited for".to_owned());
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        device.GetDeviceRemovedReason().map_err(fail)?;
    }
    ZEROED.fetch_add(heaps.len() as u64, Relaxed);
    Ok(began.elapsed().as_secs_f64() * 1e3)
}

/// A buffer of [`SOURCE`] bytes the card reads [`LOUD`] from.
fn loud(device: &ID3D12Device) -> Option<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: SOURCE,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    let mut at = std::ptr::null_mut();
    // SAFETY: a plain creation; the whole buffer is mapped, and written inside its bounds.
    unsafe {
        device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut made)
            .ok()?;
        let buffer = made?;
        buffer.Map(0, None, Some(&mut at)).ok()?;
        std::slice::from_raw_parts_mut(at.cast::<u32>(), SOURCE as usize / 4).fill(LOUD);
        buffer.Unmap(0, None);
        Some(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    #[test]
    fn a_heap_that_takes_no_buffer_is_not_taken_over() {
        assert!(can_be_given(D3D12_HEAP_FLAG_NONE) && can_be_given(D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS));
        let off = crate::perf_flags::zero_pool() == ZeroPool::Off;
        for flags in [D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES] {
            assert_eq!(can_be_given(flags), off);
        }
    }

    /// The first and the last word of each 64 KiB of `heap`.
    fn words(host: &crate::host::Host, heap: &ID3D12Heap) -> Vec<u32> {
        let bytes = crate::poolheap::heap_size(heap);
        let over = host.uav_buffer_from(heap, 0, bytes).expect("a buffer over it");
        let back = host.read_back_buffer(crate::hostmem::Pool::Copies, bytes).expect("a buffer to read");
        // SAFETY: plain creations; a copy between two live buffers of one size, waited for; the whole of the second is mapped.
        unsafe {
            let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(kind).unwrap();
            let list: ID3D12GraphicsCommandList = host.device.CreateCommandList(0, kind, &allocator, None).unwrap();
            let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            list.CopyBufferRegion(&back, 0, &over, 0, bytes);
            list.Close().unwrap();
            let lists = [Some(list.cast::<ID3D12CommandList>().unwrap())];
            crate::host::sendprep::test_graphics(|queue| {
                queue.ExecuteCommandLists(&lists);
                queue.Signal(&fence, 1).unwrap();
            });
            while fence.GetCompletedValue() == 0 {
                std::thread::yield_now();
            }
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            let read = std::slice::from_raw_parts(at.cast::<u32>(), bytes as usize / 4);
            let ends = read.chunks(1 << 14).flat_map(|tile| [tile[0], tile[tile.len() - 1]]).collect();
            back.Unmap(0, None);
            ends
        }
    }

    /// On the card: a pool of 960 MB in pieces, which held another layout's bytes, holds none after, and what that takes.
    #[test]
    #[ignore = "needs a D3D12 device and its own process"]
    fn a_past_pools_heaps_hold_zeros_as_new_ones_do() {
        let host = crate::host::host().expect("a D3D12 device");
        let heap = |mb: u64| {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: mb * MB,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Alignment: 64 << 10,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain heap creation.
            unsafe { host.device.CreateHeap(&desc, &mut heap) }.unwrap();
            heap.unwrap()
        };
        for heaps in [vec![16; 60], vec![960], vec![18, 1]] {
            let heaps: Vec<ID3D12Heap> = heaps.into_iter().map(heap).collect();
            assert!(words(host, &heaps[0]).iter().all(|&w| w == 0), "a new heap");
            let loud = give(&heaps, ZeroPool::Look).unwrap();
            for heap in [&heaps[0], heaps.last().unwrap()] {
                assert!(words(host, heap).iter().all(|&w| w == LOUD));
            }
            let before = heaps_zeroed();
            let zeros = give(&heaps, ZeroPool::On).unwrap();
            for heap in [&heaps[0], heaps.last().unwrap()] {
                assert!(words(host, heap).iter().all(|&w| w == 0));
            }
            assert_eq!(heaps_zeroed(), before + heaps.len() as u64);
            let mb = heaps.iter().map(crate::poolheap::heap_size).sum::<u64>() / MB;
            eprintln!("{} heaps of {mb} MB: zeros in {zeros:.1} ms, the loud colour in {loud:.1} ms", heaps.len());
        }
        assert!(give(&[], ZeroPool::Off).is_err());
    }
}
