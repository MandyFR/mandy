//! The lane's copies on the card, against the bytes they carry.

use std::sync::atomic::Ordering;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::copy_lane::Lane;
use super::{CopyBatch, CopyClass, CopyOp, CopyUp, Pool, host};

/// The graphics queue is told to wait for each batch before a slow lane has
/// sent it, as a submission does; each batch, of copies that lie over and
/// beside each other, must be all there for the list behind the wait.
#[test]
#[ignore = "requires a D3D12 device"]
fn lists_behind_a_batch_still_in_the_lane_read_its_bytes() {
    const BATCHES: usize = 24;
    const REGION: usize = 64 << 10;
    let host = host().expect("a D3D12 device");
    let total = (BATCHES * REGION) as u64;
    let card = host.uav_buffer(Pool::Copies, total).unwrap();
    let (upload, data) = host.upload_buffer(Pool::Upload, total).unwrap();
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: total,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: super::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut back: Option<ID3D12Resource> = None;
    // SAFETY: plain creation.
    unsafe {
        host.device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
            .unwrap();
    }
    let back = back.unwrap();
    let mut seed = 0x1234_5678_9abc_def1u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let sources: Vec<u8> = (0..total).map(|_| next() as u8).collect();
    // SAFETY: the upload buffer's mapping holds `total` bytes.
    unsafe { std::ptr::copy_nonoverlapping(sources.as_ptr(), data, sources.len()) };
    let mut expected = vec![0u8; sources.len()];

    let lane: Lane<Option<CopyOp>> = Lane::new();
    let first = host.copy_sent.load(Ordering::Acquire) + 1;
    let mut lists = Vec::new();
    std::thread::scope(|s| {
        s.spawn(|| {
            loop {
                let (op, _turn) = lane.next();
                match op {
                    None => return,
                    Some(CopyOp::Copies(batch)) => {
                        // Behind the graphics queue's wait, as a late thread is.
                        std::thread::sleep(std::time::Duration::from_millis(3));
                        assert!(host.copies_sent_now(batch.number, &batch.refs()));
                    }
                    Some(CopyOp::Signal(value)) => host.signal_copies_now(value),
                    Some(CopyOp::Tiles(_)) => unreachable!(),
                }
            }
        });
        for k in 0..BATCHES {
            let base = k * REGION;
            // The region whole first (made of nothing on the card), then
            // pieces over it.
            let mut few = vec![(base, base, REGION)];
            for _ in 0..600 {
                let len = 4 * (1 + next() as usize % 128);
                let at = base + 4 * (next() as usize % ((REGION - len) / 4));
                let from = base + 4 * (next() as usize % ((REGION - len) / 4));
                few.push((at, from, len));
            }
            for &(at, from, len) in &few {
                expected[at..at + len].copy_from_slice(&sources[from..from + len]);
            }
            let few = few
                .into_iter()
                .map(|(at, from, len)| CopyUp {
                    class: CopyClass::Heap,
                    to: card.clone(),
                    from: upload.clone(),
                    offset: from as u64,
                    at: at as u64,
                    len: len as u64,
                })
                .collect();
            // (Never finished: its lists are not used again.)
            let batch = CopyBatch { number: u64::MAX - 1, few, heap: None };
            lane.push_batch(Some(CopyOp::Copies(batch)), BATCHES);
            let value = first + k as u64;
            lane.push(Some(CopyOp::Signal(value)));
            // SAFETY: an open list of this test's own; buffers that live to
            // the end of it.
            unsafe {
                let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                let list: ID3D12GraphicsCommandList =
                    host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                list.CopyBufferRegion(&back, base as u64, &card, base as u64, REGION as u64);
                list.Close().unwrap();
                host.with_queue(crate::queues::GRAPHICS, |q| {
                    q.Wait(&host.copy_fence, value).unwrap();
                    q.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                });
                lists.push((allocator, list));
            }
        }
        lane.push(None);
    });
    host.copy_sent.store(first + BATCHES as u64 - 1, Ordering::Release);
    // SAFETY: the graphics queue, waited for; the readback buffer is mapped
    // while it is read.
    unsafe {
        let fence: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        host.with_queue(crate::queues::GRAPHICS, |q| q.Signal(&fence, 1)).unwrap();
        // (A null event: the call comes back once the value is reached.)
        fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).unwrap();
        host.device.GetDeviceRemovedReason().unwrap();
        let mut at = std::ptr::null_mut();
        back.Map(0, None, Some(&mut at)).unwrap();
        let read = std::slice::from_raw_parts(at.cast::<u8>(), expected.len());
        for (k, (read, expected)) in read.chunks(REGION).zip(expected.chunks(REGION)).enumerate() {
            assert!(read == expected, "batch {k}");
        }
        back.Unmap(0, None);
    }
}
