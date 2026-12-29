//! A trial for cards of Intel's (`LEONIDA_NATIVE_TILES_QUIET=1`, off without it): memory is put behind the card's addresses only while no list of the
//! engine's runs that was submitted before it.
//!
//! As a rule the queue that does it ([`super::mapper`]) works beside the others: the tiles it changes are none that a running list uses. Direct3D's debug
//! layer looks at whole buffers and calls that unsafe (message 1047), and whether every driver bears it is not known. With this on the mapper's thread
//! waits for the lists that are out, and those that come later wait for the mapper as they always do. So nothing runs meanwhile.
//!
//! Not the graphics queue itself: it may stand behind a word that a compute queue writes, in a list that waits for this very memory, and nobody would go
//! on. That may happen here too, so nobody is waited for longer than [`AT_MOST`]; how often that was too short is in the log's line of the mappings.
//! What copies do is not waited for (without heaps the processor writes into, `carry.rs`), nor what the files' queue does, which has textures only.
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use crate::d3d::err;

/// So long the mapper waits for lists that are out.
const AT_MOST: Duration = Duration::from_millis(100);

/// What went to one queue.
struct Queue {
    fence: ID3D12Fence,
    /// The value behind the last lists.
    last: u64,
    /// Lists that may still run: the mapper's value they wait for, and the fence's when they are done.
    out: VecDeque<(u64, u64)>,
}

pub(super) struct Quiet {
    device: ID3D12Device,
    queues: Mutex<BTreeMap<usize, Queue>>,
    waited: AtomicU64,
    microseconds: AtomicU64,
    too_long: AtomicU64,
}

impl Quiet {
    pub(super) fn wanted() -> bool {
        std::env::var("LEONIDA_NATIVE_TILES_QUIET").is_ok_and(|v| v.trim() == "1")
    }

    pub(super) fn new(device: &ID3D12Device) -> Quiet {
        let n = AtomicU64::default;
        Quiet { device: device.clone(), queues: Mutex::default(), waited: n(), microseconds: n(), too_long: n() }
    }

    fn queues(&self) -> MutexGuard<'_, BTreeMap<usize, Queue>> {
        self.queues.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Lists are about to go to queue `which`. `needs` lets the queue wait for the mapper and says for which value. (Under our lock: whoever maps next
    /// sees these lists.) What comes back goes to [`Self::went`].
    pub(super) fn goes(&self, which: usize, needs: impl FnOnce() -> Result<u64, String>) -> Result<(ID3D12Fence, u64), String> {
        let mut queues = self.queues();
        if let std::collections::btree_map::Entry::Vacant(new) = queues.entry(which) {
            // SAFETY: a plain creation.
            let fence = unsafe { self.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(err("a fence for quiet tiles"))?;
            new.insert(Queue { fence, last: 0, out: VecDeque::new() });
        }
        let needs = needs()?;
        let q = queues.get_mut(&which).ok_or("no such queue")?;
        // SAFETY: a plain query.
        let done = unsafe { q.fence.GetCompletedValue() };
        while q.out.front().is_some_and(|o| o.1 <= done) {
            q.out.pop_front();
        }
        q.last += 1;
        q.out.push_back((needs, q.last));
        Ok((q.fence.clone(), q.last))
    }

    /// They went.
    pub(super) fn went(queue: &ID3D12CommandQueue, (fence, value): &(ID3D12Fence, u64)) {
        // SAFETY: a fence of the queue's device. (If that fails the device is gone, and the next call says it.)
        let _ = unsafe { queue.Signal(fence, *value) };
    }

    /// Waits until all lists are done that do not themselves wait for the mapper's `value`, but no longer than [`AT_MOST`].
    pub(super) fn wait(&self, value: u64) {
        let behind = |q: &Queue| q.out.iter().rev().find(|o| o.0 < value).map(|o| (q.fence.clone(), o.1));
        let all: Vec<_> = self.queues().values().filter_map(behind).collect();
        // SAFETY: a plain query.
        let runs = || all.iter().any(|(fence, n)| unsafe { fence.GetCompletedValue() } < *n);
        if !runs() {
            return;
        }
        let since = Instant::now();
        while runs() {
            if since.elapsed() >= AT_MOST {
                self.too_long.fetch_add(1, Relaxed);
                break;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        self.waited.fetch_add(1, Relaxed);
        self.microseconds.fetch_add(since.elapsed().as_micros() as u64, Relaxed);
    }

    pub(super) fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!("; quiet tiles: {} waits for running lists, {} ms in all, {} given up", n(&self.waited), n(&self.microseconds) / 1000, n(&self.too_long))
    }
}

#[cfg(test)]
mod tests {
    use super::super::testgpu::Gpu;
    use super::*;

    #[test]
    fn lists_that_run_are_waited_for_and_those_that_wait_for_us_are_not() {
        let Some(gpu) = Gpu::get() else { return };
        let quiet = Quiet::new(&gpu.device);
        // SAFETY: a plain creation.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let took = |value| {
            let since = Instant::now();
            quiet.wait(value);
            since.elapsed()
        };
        let counts = || (quiet.waited.load(Relaxed), quiet.too_long.load(Relaxed));
        took(5);
        assert_eq!(counts(), (0, 0), "nothing went yet");
        // Lists that wait for value 4 hang on the card.
        let lists = quiet.goes(0, || Ok(4)).unwrap();
        // SAFETY: our fence and the tests' queue.
        unsafe { gpu.queue.Wait(&gate, 1) }.unwrap();
        Quiet::went(&gpu.queue, &lists);
        took(4);
        assert_eq!(counts(), (0, 0), "they wait for this one themselves");
        assert!(took(5) >= AT_MOST);
        assert_eq!(counts(), (1, 1), "nobody hangs for ever");
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(20));
                // SAFETY: our fence.
                unsafe { gate.Signal(1) }.unwrap();
            });
            assert!(took(5) >= Duration::from_millis(15));
        });
        assert_eq!(counts().0, 2, "waited for");
        // SAFETY: a plain query.
        while unsafe { lists.0.GetCompletedValue() } < lists.1 {
            std::thread::yield_now();
        }
        let before = counts();
        took(5);
        assert_eq!(counts(), before, "all is done");
        assert_eq!(quiet.goes(0, || Ok(5)).unwrap().1, 2);
        assert_eq!(quiet.queues()[&0].out.len(), 1, "what is done is forgotten");
    }
}
