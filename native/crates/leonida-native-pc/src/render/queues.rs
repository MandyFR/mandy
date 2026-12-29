//! Command queues are made and let go of one at a time.
//!
//! NVIDIA's driver loses the card where one thread makes a queue while another lets go of one (RTX 3090, driver 621.40). Two threads that did nothing else
//! lost it three times of three, after 19 to 718 queues, and with one lock around both never. Six of the things the tests do, at once, lost it in each of
//! nine runs, after four of 60 rounds at the most, and with the lock here went through all of them five times.
//!
//! Most of ours are made at the start, but some come or go while the game runs: the window's own as pictures are generated or not, one beside the engine's at
//! the first of those pictures, one that is asked for the card's clock with the first regular lines of the log (frame 328), one each time DLSS 5 is made. So
//! this is the one place that makes them, and whoever has a [`Queue`] last lets go of it under the same lock, at whatever end of a function that is. A frame
//! that makes none waits for nothing.
//!
//! What this does not see: the queues that DXGI, Streamline and the other libraries make for themselves. And a library that is handed one of these has it
//! too: the last of the two lets go of it, beside whatever is done here if that is the library. A swap chain has the queue it is made on as long as it is
//! there (the window's goes first); Intel's frame generation may have it until the next buffers are made, and an overlay that keeps the buffers as long as it
//! likes. Where a queue is not gone with the last `Queue`, the log says so once.
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{IUnknown, Interface};

/// Held while a queue is made or let go of.
static ONE: Mutex<()> = Mutex::new(());

fn alone<T>(f: impl FnOnce() -> T) -> T {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    f()
}

/// A command queue. It goes when the last who has it lets go of it, alone.
#[derive(Clone)]
pub(crate) struct Queue(Arc<Held>);

struct Held(ManuallyDrop<ID3D12CommandQueue>);

impl Queue {
    pub(crate) fn new(device: &ID3D12Device, desc: &D3D12_COMMAND_QUEUE_DESC) -> windows::core::Result<Queue> {
        // SAFETY: a plain creation; the description lives for the call.
        alone(|| unsafe { device.CreateCommandQueue(desc) }).map(Queue::of)
    }

    /// One of a kind with nothing special about it.
    pub(crate) fn of_kind(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> windows::core::Result<Queue> {
        Queue::new(device, &D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() })
    }

    /// One that a library gave.
    ///
    /// # Safety
    /// A live `ID3D12CommandQueue`, and a reference to it that is the caller's to give away.
    pub(super) unsafe fn from_raw(queue: *mut c_void) -> Queue {
        // SAFETY: the caller's.
        Queue::of(unsafe { ID3D12CommandQueue::from_raw(queue) })
    }

    fn of(queue: ID3D12CommandQueue) -> Queue {
        Queue(Arc::new(Held(ManuallyDrop::new(queue))))
    }
}

impl Deref for Queue {
    type Target = ID3D12CommandQueue;

    fn deref(&self) -> &ID3D12CommandQueue {
        &self.0.0
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: once, and nobody of ours has it any more; the reference is given back by hand for the count that comes with it.
        let left = alone(|| unsafe {
            let queue = IUnknown::from(ManuallyDrop::take(&mut self.0));
            let release = queue.vtable().Release;
            release(queue.into_raw())
        });
        if left > 0 {
            outlived(left);
        }
    }
}

/// Somebody else will let go of it, beside whatever is done here: a library, or a reference taken past [`Queue`], which no test may have.
#[cold]
fn outlived(left: u32) {
    if cfg!(test) && !std::thread::panicking() {
        panic!("a queue is not gone with the last of ours: {left} still have it");
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| tracing::info!("PC renderer: a queue of ours is not gone with us: {left} still have it (said once)"));
}

#[cfg(test)]
#[path = "queues_tests.rs"]
mod tests;
