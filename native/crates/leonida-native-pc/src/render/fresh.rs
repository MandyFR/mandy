//! Memory that is made anew, and work the card was sent before: only on a Mac.
//!
//! The title's programs find textures by a number, in a table that is written while the card is at work: a texture is there, and the place that stood for it shows it.
//! Lists that were sent before may read that place too. On a PC they see the old view or the new one, and either is fine. D3DMetal tells Metal which memory a piece of
//! work may touch when the work is sent. What is made later that work does not know, and if it reads a texture there macOS ends it ("GPU Address Fault"), and after a
//! second one it runs nothing of the game's any more (docs/macos.md, "When the card gives up"). A texture in a heap that was there already does no harm, nor does a buffer.
//!
//! So whoever writes such a view waits until the card is through with everything that was sent before the memory was made ([`Behind::wait`]). That happens where much is
//! made at once, as the world appears, and seldom after that: heaps are used again.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::AcqRel, Ordering::Acquire, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::submit::lock;
use crate::d3d::err;

/// Calls that handed lists to a queue, since the start.
static CALLS: AtomicU64 = AtomicU64::new(0);

/// Lists are about to be handed to a queue.
pub(super) fn sending() {
    CALLS.fetch_add(1, AcqRel);
}

/// For memory that was just made: calls up to this one may not know it.
pub(super) fn now() -> u64 {
    CALLS.load(Acquire)
}

/// Nobody waits longer: the card may itself wait for something the waiting thread is to do.
const MOST: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 1000 });
/// How often it is asked.
const LOOK: Duration = Duration::from_micros(200);

/// The queues that run lists, and how far they are.
pub(super) struct Behind {
    queues: Vec<(ID3D12CommandQueue, ID3D12Fence)>,
    /// The last value the fences were given, and the calls it stands behind.
    told: Mutex<(u64, u64)>,
    /// The card is through with this many calls.
    through: AtomicU64,
    waits: AtomicU64,
    in_vain: AtomicU64,
    microseconds: AtomicU64,
    longest: AtomicU64,
}

impl Behind {
    pub(super) fn new<'a>(device: &ID3D12Device, queues: impl Iterator<Item = &'a ID3D12CommandQueue>) -> Result<Behind, String> {
        // SAFETY: plain creations.
        let with = |q: &ID3D12CommandQueue| Ok((q.clone(), unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(err("a fence for new memory"))?));
        Ok(Behind {
            queues: queues.map(with).collect::<Result<_, String>>()?,
            told: Mutex::default(),
            through: AtomicU64::new(0),
            waits: AtomicU64::new(0),
            in_vain: AtomicU64::new(0),
            microseconds: AtomicU64::new(0),
            longest: AtomicU64::new(0),
        })
    }

    /// Returns when the card is through with all calls up to `since` ([`now`]), or after [`MOST`].
    pub(super) fn wait(&self, since: u64) {
        if self.through.load(Acquire) >= since {
            return;
        }
        let (value, calls) = {
            let mut told = lock(&self.told);
            if told.1 < since {
                // (A call that is counted and not handed over yet comes behind the signal. It does so after the memory was made, and knows it.)
                *told = (told.0 + 1, now());
                for (queue, fence) in &self.queues {
                    // SAFETY: a fence of ours. (If it fails the device is gone, and the next call says it.)
                    let _ = unsafe { queue.Signal(fence, told.0) };
                }
            }
            *told
        };
        let began = Instant::now();
        // SAFETY: plain queries. (A device that is gone says all ones.)
        while self.queues.iter().any(|(_, fence)| unsafe { fence.GetCompletedValue() } < value) {
            if began.elapsed() >= MOST {
                self.in_vain.fetch_add(1, Relaxed);
                break;
            }
            std::thread::sleep(LOOK);
        }
        // (In vain as well: nobody waits for the same again.)
        self.through.fetch_max(calls, AcqRel);
        let took = began.elapsed().as_micros() as u64;
        self.waits.fetch_add(1, Relaxed);
        self.microseconds.fetch_add(took, Relaxed);
        self.longest.fetch_max(took, Relaxed);
    }

    pub(super) fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        let ms = |v: &AtomicU64| n(v) as f64 / 1000.0;
        format!(
            "views of new memory waited {} times for lists sent before ({} in vain), {:.1} ms in all, {:.1} at the most",
            n(&self.waits),
            n(&self.in_vain),
            ms(&self.microseconds),
            ms(&self.longest)
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::super::testgpu::Gpu;
    use super::*;

    #[test]
    fn new_memory_waits_for_what_was_sent_before_it_and_for_nothing_else() {
        let Some(gpu) = Gpu::get() else { return };
        let behind = Arc::new(Behind::new(&gpu.device, [&gpu.queue].into_iter()).expect("a fence"));
        behind.wait(0);
        assert_eq!(behind.waits.load(Relaxed), 0, "nothing was sent before");
        // SAFETY: a plain creation, and a queue that waits until the test says so.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a gate");
        // SAFETY: as above.
        unsafe { gpu.queue.Wait(&gate, 1) }.expect("a wait");
        sending();
        let since = now();
        let over = Arc::new(AtomicBool::new(false));
        let (b, o) = (behind.clone(), over.clone());
        let waits = std::thread::spawn(move || {
            b.wait(since);
            o.store(true, Relaxed);
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!over.load(Relaxed), "the card has not begun");
        // SAFETY: as above.
        unsafe { gate.Signal(1) }.expect("a signal");
        waits.join().expect("it ends");
        assert_eq!((behind.waits.load(Relaxed), behind.in_vain.load(Relaxed)), (1, 0));
        // Once the card is through nobody asks again, whatever else was made before that.
        behind.wait(since);
        assert_eq!((behind.waits.load(Relaxed), behind.told.lock().unwrap().0), (1, 1));
        // A card that waits for the waiting thread is not waited for for ever.
        // SAFETY: as above.
        unsafe { gpu.queue.Wait(&gate, 2) }.expect("a wait");
        sending();
        let began = Instant::now();
        behind.wait(now());
        assert!(began.elapsed() >= MOST && began.elapsed() < MOST * 4, "{:?}", began.elapsed());
        assert_eq!(behind.in_vain.load(Relaxed), 1);
        // SAFETY: as above.
        unsafe { gate.Signal(2) }.expect("a signal");
        gpu.run(|_| {});
        assert!(gpu.complaints().is_empty());
        println!("{}", behind.line());
    }
}
