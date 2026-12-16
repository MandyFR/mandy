//! Which copies the host queues' waits for the copy queue stood behind, and
//! the copy queue's line once a minute.
//!
//! A host submission's queue goes behind the copy queue's latest fence
//! signal (`crate::host`, `Host::behind_copies`), whatever classes of copies
//! were sent before that signal. [`Share`] keeps, per signal, the classes
//! sent since the signal before it, so that a wait can be counted by what it
//! stood behind: the fed graphics heap's copies alone, those and others',
//! or others' alone. [`Minute`] sums the per-second counts of
//! `crate::host`'s `copy_line` and of `crate::heapfeed`'s `line` and says
//! them at INFO once a minute, in every build and with no switch.

// Not wired yet: the host calls in from the next change on.
#![allow(dead_code)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The bit of copy class `class` (`crate::host::CopyClass as usize`).
pub(crate) const fn bit(class: usize) -> u8 {
    1 << class
}

/// The fed graphics heap's bit (`CopyClass::Heap`).
pub(crate) const HEAP: u8 = bit(0);

/// Signals kept.
const RING: usize = 64;

/// Per fence signal of the copy queue, the classes of the copies sent since
/// the signal before it.
pub(crate) struct Share {
    pending: u8,
    ring: [(u64, u8); RING],
}

/// What a wait stood behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Behind {
    /// The fed graphics heap's copies and no others.
    HeapAlone = 0,
    /// The fed heap's copies and others'.
    HeapAndOthers = 1,
    /// Others' alone.
    OthersAlone = 2,
    /// A signal in between is no longer kept.
    NotKept = 3,
}

impl Share {
    pub(crate) const fn new() -> Share {
        Share {
            pending: 0,
            ring: [(0, 0); RING],
        }
    }

    /// Copies of `classes` were sent to the copy queue.
    pub(crate) fn sent(&mut self, classes: u8) {
        self.pending |= classes;
    }

    /// The copy queue's fence was signalled with `value`, behind everything
    /// sent so far.
    pub(crate) fn signalled(&mut self, value: u64) {
        self.ring[(value % RING as u64) as usize] = (value, std::mem::take(&mut self.pending));
    }

    /// A queue that was behind `waited` goes behind `value`: the classes of
    /// the copies it newly stands behind; `None` if a signal in
    /// `(waited, value]` is no longer kept.
    pub(crate) fn behind(&self, waited: u64, value: u64) -> Option<u8> {
        if value <= waited {
            return Some(0);
        }
        if value - waited > RING as u64 {
            return None;
        }
        let mut classes = 0;
        for v in waited + 1..=value {
            let (kept, of) = self.ring[(v % RING as u64) as usize];
            if kept != v {
                return None;
            }
            classes |= of;
        }
        Some(classes)
    }
}

/// [`Behind`] of what [`Share::behind`] answered.
pub(crate) fn kind(classes: Option<u8>) -> Behind {
    match classes {
        None => Behind::NotKept,
        Some(c) if c == HEAP => Behind::HeapAlone,
        Some(c) if c & HEAP != 0 => Behind::HeapAndOthers,
        Some(_) => Behind::OthersAlone,
    }
}

/// How often the line is said.
pub(crate) const EVERY: Duration = Duration::from_secs(60);

/// The sums since the last line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Minute {
    frames: f64,
    /// As `crate::host`'s `COPY_COUNTS`: per class the copies and their
    /// bytes, then the lists and the fence signals.
    counts: [u64; 10],
    /// Submissions put behind the copy queue, and those it had not reached.
    waits: [u64; 2],
    /// Per [`Behind`]: the same two.
    by: [[u64; 2]; 4],
    /// The feed: ranges taken at announcements, their bytes, microseconds
    /// its lock was held.
    fed: [u64; 3],
}

impl Minute {
    pub(crate) const fn new() -> Minute {
        Minute {
            frames: 0.0,
            counts: [0; 10],
            waits: [0; 2],
            by: [[0; 2]; 4],
            fed: [0; 3],
        }
    }

    /// One second's counts over `frames` frames.
    pub(crate) fn add(
        &mut self,
        frames: f64,
        counts: &[u64; 10],
        waits: [u64; 2],
        by: [[u64; 2]; 4],
    ) {
        self.frames += frames;
        for (sum, n) in self.counts.iter_mut().zip(counts) {
            *sum += n;
        }
        for (sum, n) in self.waits.iter_mut().zip(waits) {
            *sum += n;
        }
        for (sums, ns) in self.by.iter_mut().zip(by) {
            for (sum, n) in sums.iter_mut().zip(ns) {
                *sum += n;
            }
        }
    }

    /// One second's counts of the feed.
    pub(crate) fn add_fed(&mut self, fed: [u64; 3]) {
        for (sum, n) in self.fed.iter_mut().zip(fed) {
            *sum += n;
        }
    }

    /// The line over `seconds`; `None` when there is nothing to say.
    pub(crate) fn line(&self, seconds: f64) -> Option<String> {
        let nothing =
            self.counts.iter().all(|&v| v == 0) && self.waits == [0, 0] && self.fed == [0; 3];
        if self.frames <= 0.0 || nothing {
            return None;
        }
        let n = |v: u64| v as f64 / self.frames;
        let mb = |v: u64| v as f64 / 1e6 / self.frames;
        let class = |k: usize| (n(self.counts[2 * k]), mb(self.counts[2 * k + 1]));
        let [h, o, t, p] = [0, 1, 2, 3].map(class);
        let by = |k: Behind| (n(self.by[k as usize][0]), n(self.by[k as usize][1]));
        let [alone, with, others, lost] = [
            Behind::HeapAlone,
            Behind::HeapAndOthers,
            Behind::OthersAlone,
            Behind::NotKept,
        ]
        .map(by);
        Some(format!(
            "the copy queue over {seconds:.0} s, per frame over {:.0} frames: the fed graphics heap {:.0} ranges taken at \
             announcements ({:.2} MB, the feed's lock held {:.0} microseconds), sent as {:.1} copies ({:.2} MB); \
             buffer objects {:.1} ({:.2} MB), taken buffers {:.1} ({:.2} MB), pieces {:.1} ({:.2} MB); {:.1} lists, {:.1} \
             fence signals; host submissions put behind it {:.1}, of them {:.1} it had not reached; by what they went \
             behind (all, not reached): the fed heap's copies alone {:.1}, {:.1}; the fed heap's and others' {:.1}, {:.1}; \
             others' alone {:.1}, {:.1}; not told apart {:.1}, {:.1}",
            self.frames,
            n(self.fed[0]),
            mb(self.fed[1]),
            n(self.fed[2]),
            h.0,
            h.1,
            o.0,
            o.1,
            t.0,
            t.1,
            p.0,
            p.1,
            n(self.counts[8]),
            n(self.counts[9]),
            n(self.waits[0]),
            n(self.waits[1]),
            alone.0,
            alone.1,
            with.0,
            with.1,
            others.0,
            others.1,
            lost.0,
            lost.1,
        ))
    }
}

static SHARE: Mutex<Share> = Mutex::new(Share::new());

/// Since the last second, per [`Behind`]: waits counted, and of them those
/// put on a queue.
static WAITS: [[AtomicU64; 2]; 4] = [const { [const { AtomicU64::new(0) }; 2] }; 4];

static MINUTE: Mutex<(Minute, Option<Instant>)> = Mutex::new((Minute::new(), None));

/// Copies of `classes` went to the copy queue (`Host::copy_send_refs`).
pub(crate) fn sent(classes: u8) {
    SHARE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .sent(classes);
}

/// The copy queue's fence was signalled with `value` (`Host::signal_copies`).
pub(crate) fn signalled(value: u64) {
    SHARE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .signalled(value);
}

/// A host queue that was behind `waited` goes behind `value`
/// (`Host::behind_copies`); `put`: a wait went on the queue (the copy queue
/// had not reached `value`).
pub(crate) fn behind(waited: u64, value: u64, put: bool) {
    let k = kind(
        SHARE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .behind(waited, value),
    ) as usize;
    WAITS[k][0].fetch_add(1, Relaxed);
    if put {
        WAITS[k][1].fetch_add(1, Relaxed);
    }
}

/// One second's counts of the feed (`crate::heapfeed::line`, called before
/// [`second`]).
pub(crate) fn fed_second(fed: [u64; 3]) {
    MINUTE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .0
        .add_fed(fed);
}

/// One second's counts of the copy queue over `frames` frames
/// (`crate::host`'s `copy_line`): summed, and said at INFO every [`EVERY`].
pub(crate) fn second(frames: f64, counts: &[u64; 10], waits: [u64; 2]) {
    let by = std::array::from_fn(|k| std::array::from_fn(|i| WAITS[k][i].swap(0, Relaxed)));
    let mut minute = MINUTE.lock().unwrap_or_else(|e| e.into_inner());
    minute.0.add(frames, counts, waits, by);
    let since = *minute.1.get_or_insert_with(Instant::now);
    if since.elapsed() < EVERY {
        return;
    }
    let line = minute.0.line(since.elapsed().as_secs_f64());
    *minute = (Minute::new(), Some(Instant::now()));
    drop(minute);
    if let Some(line) = line {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_stands_behind_the_classes_sent_since_the_value_it_had() {
        let mut share = Share::new();
        share.sent(HEAP);
        share.signalled(1);
        share.sent(bit(1));
        share.sent(bit(2));
        share.signalled(2);
        share.sent(HEAP);
        share.signalled(3);
        assert_eq!(share.behind(0, 1), Some(HEAP));
        assert_eq!(share.behind(1, 2), Some(bit(1) | bit(2)));
        assert_eq!(share.behind(0, 3), Some(HEAP | bit(1) | bit(2)));
        assert_eq!(share.behind(2, 3), Some(HEAP));
        assert_eq!(share.behind(3, 3), Some(0), "nothing new to stand behind");
    }

    #[test]
    fn classes_sent_after_a_signal_wait_for_the_next_one() {
        let mut share = Share::new();
        share.sent(HEAP);
        share.signalled(1);
        share.sent(bit(3));
        assert_eq!(
            share.behind(0, 1),
            Some(HEAP),
            "the pieces' copies are behind no signal yet"
        );
        share.signalled(2);
        assert_eq!(share.behind(1, 2), Some(bit(3)));
    }

    #[test]
    fn a_signal_no_longer_kept_is_said_so() {
        let mut share = Share::new();
        for value in 1..=(RING as u64 + 5) {
            share.sent(HEAP);
            share.signalled(value);
        }
        assert_eq!(share.behind(0, 3), None, "signals 1 to 3 were overwritten");
        assert_eq!(
            share.behind(0, RING as u64 + 5),
            None,
            "more signals than are kept"
        );
        assert_eq!(share.behind(RING as u64, RING as u64 + 5), Some(HEAP));
        assert_eq!(
            share.behind(RING as u64 + 5, RING as u64 + 7),
            None,
            "a signal never made here (another signaller) is not kept"
        );
    }

    #[test]
    fn a_wait_is_named_by_the_fed_heaps_part_in_it() {
        assert_eq!(kind(Some(HEAP)), Behind::HeapAlone);
        assert_eq!(kind(Some(HEAP | bit(2))), Behind::HeapAndOthers);
        assert_eq!(kind(Some(bit(1) | bit(3))), Behind::OthersAlone);
        assert_eq!(kind(Some(0)), Behind::OthersAlone);
        assert_eq!(kind(None), Behind::NotKept);
    }

    #[test]
    fn the_minute_line_says_each_figure_per_frame() {
        let mut minute = Minute::new();
        // Two seconds of 50 frames each.
        for _ in 0..2 {
            minute.add(
                50.0,
                // heap 350,000 copies of 1,500 MB; objects 3,000 of 700 MB; taken 500 of 400 MB;
                // pieces 100 of 5 MB; 450 lists, 400 signals.
                &[
                    350_000,
                    1_500_000_000,
                    3_000,
                    700_000_000,
                    500,
                    400_000_000,
                    100,
                    5_000_000,
                    450,
                    400,
                ],
                [400, 390],
                [[100, 90], [250, 250], [40, 40], [10, 10]],
            );
            minute.add_fed([450_000, 1_550_000_000, 60_000]);
        }
        assert_eq!(
            minute.line(60.0).as_deref(),
            Some(
                "the copy queue over 60 s, per frame over 100 frames: the fed graphics heap 9000 ranges taken at \
                 announcements (31.00 MB, the feed's lock held 1200 microseconds), sent as 7000.0 copies (30.00 MB); \
                 buffer objects 60.0 (14.00 MB), taken buffers 10.0 (8.00 MB), pieces 2.0 (0.10 MB); 9.0 lists, 8.0 \
                 fence signals; host submissions put behind it 8.0, of them 7.8 it had not reached; by what they went \
                 behind (all, not reached): the fed heap's copies alone 2.0, 1.8; the fed heap's and others' 5.0, 5.0; \
                 others' alone 0.8, 0.8; not told apart 0.2, 0.2"
            )
        );
    }

    #[test]
    fn a_minute_with_no_frame_or_nothing_sent_says_nothing() {
        assert_eq!(Minute::new().line(60.0), None);
        let mut minute = Minute::new();
        minute.add(100.0, &[0; 10], [0, 0], [[0; 2]; 4]);
        assert_eq!(
            minute.line(60.0),
            None,
            "frames and no copy, no wait, no range"
        );
        minute.add_fed([1, 64, 2]);
        assert!(
            minute.line(60.0).is_some(),
            "a range taken is something to say"
        );
    }
}
