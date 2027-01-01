//! Memory that is made anew, and work the card was sent before: only on a Mac.
//!
//! The title's programs find textures by a number, in a table that is written while the card is at work: a texture is there, and the place that stood for it shows it.
//! Lists that were sent before may read that place too. On a PC they see the old view or the new one, and either is fine. D3DMetal tells Metal which memory a piece of
//! work may touch when the work is sent. What is made later that work does not know, and if it reads a texture there macOS ends it ("GPU Address Fault"), and after a
//! second one it runs nothing of the game's any more (docs/macos.md, "When the card gives up"). A texture in a heap that was there already does no harm, nor does a buffer.
//!
//! What comes for the next heap of views has nothing to wait for: lists that get that one are sent later ([`super::views::heaps`]). But what the engine writes goes into heaps that lists
//! have. So such a view stands aside there when it is written ([`super::views::Views`]) and is shown just before the next lists are sent, which are the first that need it: by then
//! the card is mostly through with those that do not know its memory, and if it is not, whoever sends lists waits for it ([`Behind::wait`]). (Whoever wrote the view
//! waited at first. That was a thread that records the frame, and half a second of every minute.)
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::AcqRel, Ordering::Acquire, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::queues::Queue;
use super::slow::{self, On};
use super::submit::lock;
use crate::d3d::err;

/// Calls that handed lists to a queue, since the start.
static CALLS: AtomicU64 = AtomicU64::new(0);

/// Those that are counted and not handed over yet.
static UNDER_WAY: AtomicU64 = AtomicU64::new(0);

/// Lists are about to be handed to a queue.
pub(super) fn sending() {
    // (In this order: see [`all_handed`].)
    UNDER_WAY.fetch_add(1, AcqRel);
    CALLS.fetch_add(1, AcqRel);
}

/// They were.
pub(super) fn sent() {
    UNDER_WAY.fetch_sub(1, AcqRel);
}

/// So many calls were counted, if every one of them was handed over. Else a signal now would stand before one that is counted already, and would say that the card is
/// through with it when it has not begun.
fn all_handed(calls: &AtomicU64, under_way: &AtomicU64) -> Option<u64> {
    let calls = calls.load(Acquire);
    (under_way.load(Acquire) == 0).then_some(calls)
}

/// For memory that was just made: calls up to this one may not know it.
pub(super) fn now() -> u64 {
    CALLS.load(Acquire)
}

/// Nobody waits longer: the card may itself wait for something the waiting thread is to do.
const MOST: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 1000 });
/// How often it is asked.
const LOOK: Duration = Duration::from_micros(200);
/// The queues are to say how far they are after so many calls: about a frame's.
const FOLLOWED: u64 = 6;

/// Whose memory a view is of that waits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Of {
    /// Of a texture the card draws into.
    Ours,
    /// Of one of the files'.
    Files,
}

/// The queues that run lists, and how far they are.
pub(super) struct Behind {
    queues: Vec<(Queue, ID3D12Fence)>,
    /// The values the fences were given and have not come to as far as anybody looked, each with the calls it stands behind; and the last of all.
    told: Mutex<(VecDeque<(u64, u64)>, (u64, u64))>,
    /// The card is through with this many calls.
    through: AtomicU64,
    /// Of either kind ([`Of`]): how often, microseconds in all, the longest.
    waits: [[AtomicU64; 3]; 2],
    in_vain: AtomicU64,
}

impl Behind {
    pub(super) fn new<'a>(device: &ID3D12Device, queues: impl Iterator<Item = &'a Queue>) -> Result<Behind, String> {
        // SAFETY: plain creations.
        let with = |q: &Queue| Ok((q.clone(), unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(err("a fence for new memory"))?));
        Ok(Behind {
            queues: queues.map(with).collect::<Result<_, String>>()?,
            told: Mutex::default(),
            through: AtomicU64::new(0),
            waits: Default::default(),
            in_vain: AtomicU64::new(0),
        })
    }

    /// So many calls the card is through with, as far as anybody looked.
    pub(super) fn through(&self) -> u64 {
        self.through.load(Acquire)
    }

    /// The queues say it when they are through with the `calls` so far.
    fn tell(&self, (open, last): &mut (VecDeque<(u64, u64)>, (u64, u64)), calls: u64) {
        *last = (last.0 + 1, calls);
        open.push_back(*last);
        for (queue, fence) in &self.queues {
            // SAFETY: a fence of ours. (If it fails the device is gone, and the next call says it.)
            let _ = unsafe { queue.Signal(fence, last.0) };
        }
    }

    /// What they said by now.
    fn hear(&self, open: &mut VecDeque<(u64, u64)>) {
        // SAFETY: plain queries. (A device that is gone says all ones.)
        let done = self.queues.iter().map(|(_, fence)| unsafe { fence.GetCompletedValue() }).min().unwrap_or(u64::MAX);
        while let Some(&(value, calls)) = open.front()
            && value <= done
        {
            open.pop_front();
            self.through.fetch_max(calls, AcqRel);
        }
    }

    /// Lists were handed over ([`sent`]): now and then the queues are asked to say when they are through. Memory that was made long ago is known to be old then. (They were
    /// asked at the moment somebody wanted it, and with that it waited for all that was under way, a frame and more, like memory that was just made.)
    pub(super) fn follow(&self) {
        if let Some(calls) = all_handed(&CALLS, &UNDER_WAY) {
            self.followed(calls);
        }
    }

    fn followed(&self, calls: u64) {
        let mut told = lock(&self.told);
        self.hear(&mut told.0);
        if calls >= told.1.1 + FOLLOWED {
            self.tell(&mut told, calls);
        }
    }

    /// Looks how far the card is, and sees to it that it will say so once it is through with all calls up to `since` ([`now`]). Whether it is.
    pub(super) fn look(&self, since: u64) -> bool {
        if self.through() >= since {
            return true;
        }
        let mut told = lock(&self.told);
        if told.1.1 < since {
            // (A call that is counted and not handed over yet comes behind the signal. It does so after the memory was made, and knows it.)
            self.tell(&mut told, now());
        }
        self.hear(&mut told.0);
        self.through() >= since
    }

    /// Returns when the card is through with all calls up to `since`, or after [`MOST`].
    pub(super) fn wait(&self, since: u64, of: Of) {
        if self.look(since) {
            return;
        }
        let began = Instant::now();
        while !self.look(since) {
            if began.elapsed() >= MOST {
                self.in_vain.fetch_add(1, Relaxed);
                // (Nobody waits for the same again.)
                self.through.fetch_max(since, AcqRel);
                break;
            }
            std::thread::sleep(LOOK);
        }
        slow::spent(On::Fresh, began);
        let took = began.elapsed().as_micros() as u64;
        let [times, all, longest] = &self.waits[of as usize];
        times.fetch_add(1, Relaxed);
        all.fetch_add(took, Relaxed);
        longest.fetch_max(took, Relaxed);
    }

    pub(super) fn line(&self) -> String {
        let [ours, files] = self.waits.each_ref().map(|w| {
            let [times, all, longest] = w.each_ref().map(|v| v.load(Relaxed));
            format!("{times} times, {:.1} ms in all, {:.1} at the most", all as f64 / 1000.0, longest as f64 / 1000.0)
        });
        format!("views of new memory waited for lists sent before: of textures drawn into {ours}; of the files' {files}; {} in vain", self.in_vain.load(Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::super::testgpu::Gpu;
    use super::*;

    #[test]
    fn a_call_that_is_counted_and_not_handed_over_is_not_said_to_be_over() {
        let [calls, under_way] = [7, 0].map(AtomicU64::new);
        assert_eq!(all_handed(&calls, &under_way), Some(7));
        under_way.store(1, Relaxed);
        assert_eq!(all_handed(&calls, &under_way), None);
    }

    /// Made before calls the card is through with, wanted while it has others to do.
    #[test]
    fn memory_that_was_made_long_ago_waits_for_nothing() {
        let Some(gpu) = Gpu::get() else { return };
        let behind = Behind::new(&gpu.device, [&gpu.queue].into_iter()).expect("a fence");
        // (Numbers of the test's own: other tests count calls as well.)
        behind.followed(FOLLOWED - 1);
        assert_eq!(behind.told.lock().unwrap().1.0, 0, "not at every call");
        behind.followed(FOLLOWED);
        gpu.run(|_| {});
        // SAFETY: a plain creation, and a queue that waits until the test says so.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a gate");
        // SAFETY: as above.
        unsafe { gpu.queue.Wait(&gate, 1) }.expect("a wait");
        behind.followed(2 * FOLLOWED);
        behind.wait(3, Of::Files);
        behind.wait(FOLLOWED, Of::Ours);
        assert_eq!((behind.waits.each_ref().map(|w| w[0].load(Relaxed)), behind.through()), ([0, 0], FOLLOWED));
        assert!(!behind.look(FOLLOWED + 1), "that one the card has not begun");
        // SAFETY: as above.
        unsafe { gate.Signal(1) }.expect("a signal");
        gpu.run(|_| {});
        behind.followed(2 * FOLLOWED);
        assert_eq!((behind.through(), behind.told.lock().unwrap().0.len()), (2 * FOLLOWED, 0), "nothing is kept of what is over");
        assert!(gpu.complaints().is_empty());
    }

    #[test]
    fn new_memory_waits_for_what_was_sent_before_it_and_for_nothing_else() {
        let Some(gpu) = Gpu::get() else { return };
        let behind = Arc::new(Behind::new(&gpu.device, [&gpu.queue].into_iter()).expect("a fence"));
        behind.wait(0, Of::Files);
        assert_eq!(behind.waits.iter().map(|w| w[0].load(Relaxed)).sum::<u64>(), 0, "nothing was sent before");
        // SAFETY: a plain creation, and a queue that waits until the test says so.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a gate");
        // SAFETY: as above.
        unsafe { gpu.queue.Wait(&gate, 1) }.expect("a wait");
        sending();
        let since = now();
        let over = Arc::new(AtomicBool::new(false));
        let (b, o) = (behind.clone(), over.clone());
        let waits = std::thread::spawn(move || {
            b.wait(since, Of::Files);
            o.store(true, Relaxed);
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!over.load(Relaxed), "the card has not begun");
        // SAFETY: as above.
        unsafe { gate.Signal(1) }.expect("a signal");
        waits.join().expect("it ends");
        let waits = || behind.waits.each_ref().map(|w| w[0].load(Relaxed));
        assert_eq!((waits(), behind.in_vain.load(Relaxed)), ([0, 1], 0));
        assert!(behind.waits[1][1].load(Relaxed) >= 40_000 && crate::render::slow::sums()[On::Fresh as usize] >= 40_000_000, "a long frame's line names it");
        // Once the card is through nobody asks again, whatever else was made before that.
        behind.wait(since, Of::Ours);
        assert_eq!((waits(), behind.told.lock().unwrap().1.0, behind.through()), ([0, 1], 1, since));
        // Whoever only looks does not wait, and hears it when it is so.
        // SAFETY: as above.
        unsafe { gpu.queue.Wait(&gate, 2) }.expect("a wait");
        sending();
        let next = now();
        assert!(!behind.look(next) && !behind.look(next) && behind.look(since) && waits() == [0, 1]);
        // A card that waits for the waiting thread is not waited for for ever.
        sending();
        let began = Instant::now();
        behind.wait(now(), Of::Ours);
        assert_eq!(waits(), [1, 1]);
        assert!(began.elapsed() >= MOST && began.elapsed() < MOST * 4, "{:?}", began.elapsed());
        assert_eq!(behind.in_vain.load(Relaxed), 1);
        // SAFETY: as above.
        unsafe { gate.Signal(2) }.expect("a signal");
        gpu.run(|_| {});
        assert!(gpu.complaints().is_empty());
        println!("{}", behind.line());
    }
}
