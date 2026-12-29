//! Whether the card ran what it was sent to its end: only on a Mac, where nothing else says so.
//!
//! macOS ends a piece of work in which the card reads an address where nothing is, or stands still, and after a few of those it ignores all that the
//! process sends. D3DMetal says none of it: the fence comes to its value and the device is there. So the game goes on, at its full rate, with nothing
//! drawn, and once that went on until the Mac's window server answered no more and the Mac started again (docs/macos.md, "When the card gives up").
//!
//! So behind everything of a call stands a small list of ours, in which the card copies the call's number to where we see it. (A copy, because
//! D3DMetal's `WriteBufferImmediate` writes nothing.) After WinMac's `Mark` (docs/credits.md).
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::crash;
use super::submit::lock;

/// A list in which the card copies a number.
struct Mark {
    list: ID3D12CommandList,
    _memory: (ID3D12CommandAllocator, [ID3D12Resource; 2]),
    /// What it copies, and where to.
    number: *mut u64,
    seen: *const u64,
}
// SAFETY: a closed list; the memory stays mapped as long as its buffers, and a mark is with one call at a time.
unsafe impl Send for Mark {}
// SAFETY: as above.
unsafe impl Sync for Mark {}

impl Mark {
    fn new(device: &ID3D12Device, kind: usize) -> windows::core::Result<Mark> {
        const BYTES: usize = 256;
        let kind = [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE][kind];
        let (from, number) = crash::shared(device, D3D12_HEAP_TYPE_UPLOAD, BYTES)?;
        let (to, seen) = crash::shared(device, D3D12_HEAP_TYPE_READBACK, BYTES)?;
        // SAFETY: plain creations; buffers of ours that live as long as the list, and memory nobody else has yet.
        unsafe {
            seen.cast::<u64>().write_volatile(0);
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
            let list: ID3D12GraphicsCommandList7 = device.CreateCommandList::<_, _, ID3D12GraphicsCommandList>(0, kind, &allocator, None)?.cast()?;
            super::ours::recording(&allocator, &list);
            crash::all_done(&list);
            list.CopyBufferRegion(&to, 0, &from, 0, size_of::<u64>() as u64);
            list.Close()?;
            Ok(Mark { list: list.cast()?, _memory: (allocator, [from, to]), number: number.cast(), seen: seen.cast() })
        }
    }
}

/// What stands behind a call: which mark, and the number the card copies.
pub(super) type Behind = (usize, u64);

/// The marks of all queues.
pub(super) struct Marks {
    device: ID3D12Device,
    all: Mutex<Vec<Arc<Mark>>>,
    /// Those no call has, by the kind of their list.
    free: [Mutex<Vec<usize>>; 2],
    last: AtomicU64,
    #[cfg(test)]
    loses: std::sync::atomic::AtomicBool,
}

impl Marks {
    pub(super) fn new(device: &ID3D12Device) -> Marks {
        Marks {
            device: device.clone(),
            all: Mutex::default(),
            free: Default::default(),
            last: AtomicU64::new(0),
            #[cfg(test)]
            loses: Default::default(),
        }
    }

    /// The list to run behind a call of this kind's. (None: the device makes none any more, and whoever sends work hears that.)
    pub(super) fn behind(&self, kind: usize) -> Option<(Behind, ID3D12CommandList)> {
        let free = lock(&self.free[kind]).pop();
        let n = match free {
            Some(n) => n,
            None => {
                let mark = Arc::new(Mark::new(&self.device, kind).ok()?);
                let mut all = lock(&self.all);
                all.push(mark);
                all.len() - 1
            }
        };
        let mark = lock(&self.all)[n].clone();
        let number = self.last.fetch_add(1, Relaxed) + 1;
        #[cfg(test)]
        let written = if self.loses.swap(false, Relaxed) { 0 } else { number };
        #[cfg(not(test))]
        let written = number;
        // SAFETY: memory of the mark's, which no call has: the card does not read it before it is sent.
        unsafe { mark.number.write_volatile(written) };
        Some(((n, number), mark.list.clone()))
    }

    /// The queue's fence has come past the call: whether the card came to its end. The mark is free for another.
    pub(super) fn came(&self, kind: usize, (n, number): Behind) -> bool {
        let mark = lock(&self.all)[n].clone();
        // SAFETY: memory of the mark's, which stays; the card is through with it.
        let came = unsafe { mark.seen.read_volatile() } == number;
        lock(&self.free[kind]).push(n);
        came
    }

    #[cfg(test)]
    pub(super) fn lose_the_next(&self) {
        self.loses.store(true, Relaxed);
    }

    #[cfg(test)]
    pub(super) fn made(&self) -> usize {
        lock(&self.all).len()
    }
}
