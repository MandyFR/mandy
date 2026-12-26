//! The real-time batches: how their queues take turns
//! (`LEONIDA_DSTORAGE_RING_ORDER`), and how long the title had to wait for
//! them, said every ten seconds.
//!
//! The title streams its textures through a ring of sixteen queues of the
//! real-time class, a batch to a queue, and takes the batches back in the
//! order it submitted them. Turns by the bytes each queue has started end all
//! sixteen late together, the one it waits for among them; in the order of
//! their submission each ends before the next. Another queue of that class
//! serves the reads the title stops for: the title asks for its entry at once,
//! where in the ring it asks for the oldest batch alone, whose turn it is.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// `LEONIDA_DSTORAGE_RING_ORDER`: on unless turned off, read once.
pub(super) fn ring_order() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_DSTORAGE_RING_ORDER");
        tracing::info!(
            on,
            "dstorage: real-time queues are served in the order of their submission, one the title waits for at once \
             (LEONIDA_DSTORAGE_RING_ORDER)"
        );
        on
    })
}

const EVERY: Duration = Duration::from_secs(10);
/// Times kept between two lines at most: what comes after is counted alone.
const MOST: usize = 4096;

/// What the real-time queues did since the last line. Kept under the
/// scheduler's lock.
#[derive(Default)]
pub(super) struct Batches {
    since: Option<Instant>,
    done: u64,
    reads: u64,
    bytes: u64,
    ahead: u64,
    /// Microseconds from the title's Submit to the entry behind the batch,
    /// and to it from the title's first question in vain.
    submitted_us: Vec<u32>,
    asked_us: Vec<u32>,
    /// The batches that ended and their microseconds from Submit, with
    /// [`super::together`] off and on: for a run in which it goes by turns.
    sides: [(u64, u64); 2],
}

impl Batches {
    /// A read of `bytes` starts, `ahead` of the queue whose turn it was.
    pub(super) fn started(&mut self, bytes: u64, ahead: bool) {
        self.reads += 1;
        self.bytes += bytes;
        self.ahead += u64::from(ahead);
    }

    /// A batch ends now: submitted at `submitted`, first asked for in vain at
    /// `asked`, if it was (microseconds, one clock).
    pub(super) fn ended(&mut self, now: u64, submitted: u64, asked: Option<u64>) {
        self.done += 1;
        self.end_on(super::together::on(), now.saturating_sub(submitted));
        for (times, from) in [(&mut self.submitted_us, Some(submitted)), (&mut self.asked_us, asked)] {
            if let Some(from) = from.filter(|_| times.len() < MOST) {
                times.push(u32::try_from(now.saturating_sub(from)).unwrap_or(u32::MAX));
            }
        }
    }

    fn end_on(&mut self, together: bool, us: u64) {
        let side = &mut self.sides[usize::from(together)];
        *side = (side.0 + 1, side.1 + us);
    }

    /// What batches took with that switch and without it; nothing where it did
    /// not go by turns.
    fn by_turns(&self) -> String {
        let [without, with] = self.sides;
        if without.0 == 0 || with.0 == 0 {
            return String::new();
        }
        let mean = |(n, us): (u64, u64)| us as f64 / n as f64 / 1e3;
        format!(
            "; from its Submit to done on average {:.1} ms without LEONIDA_DSTORAGE_TOGETHER (of {}), {:.1} with it (of {})",
            mean(without),
            without.0,
            mean(with),
            with.0
        )
    }

    /// The counts since the last line, where it is time to say them: by the
    /// caller, without the lock.
    pub(super) fn due(&mut self, now: Instant) -> Option<(Duration, Batches)> {
        let past = now.saturating_duration_since(*self.since.get_or_insert(now));
        if past < EVERY {
            return None;
        }
        Some((past, std::mem::replace(self, Batches { since: Some(now), ..Batches::default() })))
    }

    pub(super) fn say(mut self, past: Duration, ring_order: bool) {
        if self.reads + self.done == 0 {
            return;
        }
        let turns = self.by_turns();
        let [submitted, asked] = [&mut self.submitted_us, &mut self.asked_us].map(|times| spread(times));
        tracing::info!(
            "dstorage: real-time batches over {:.1} s (LEONIDA_DSTORAGE_RING_ORDER={}): {} done, {} reads of {:.1} MB, \
             {} of them ahead of their turn for a batch the title waited for; from its Submit to done {submitted}; from \
             its first question in vain to done {asked}{turns}",
            past.as_secs_f64(),
            u8::from(ring_order),
            self.done,
            self.reads,
            self.bytes as f64 / 1e6,
            self.ahead,
        );
    }
}

/// The median, the 95th percentile and the longest of `us`, and how many.
fn spread(us: &mut [u32]) -> String {
    if us.is_empty() {
        return "none".to_owned();
    }
    us.sort_unstable();
    let at = |percent: usize| f64::from(us[(us.len() * percent).div_ceil(100) - 1]) / 1e3;
    format!("{:.1} ms median, {:.1} at 95 %, {:.1} the longest (of {})", at(50), at(95), at(100), us.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_due_every_ten_seconds_with_what_came_since() {
        let start = Instant::now();
        let mut batches = Batches::default();
        assert!(batches.due(start).is_none());
        batches.started(64, false);
        batches.started(32, true);
        batches.ended(9_000, 1_000, None);
        batches.ended(9_000, 4_000, Some(8_000));
        assert!(batches.due(start + EVERY / 2).is_none());
        let (past, counts) = batches.due(start + EVERY).unwrap();
        assert_eq!(past, EVERY);
        assert_eq!((counts.done, counts.reads, counts.bytes, counts.ahead), (2, 2, 96, 1));
        assert_eq!((&counts.submitted_us[..], &counts.asked_us[..]), (&[8_000, 5_000][..], &[1_000][..]));
        // The next one counts from here.
        assert_eq!(batches.due(start + EVERY * 2).unwrap().1.reads, 0);
        batches.started(1, false);
        assert!(batches.due(start + EVERY * 3 - Duration::from_millis(1)).is_none());
        assert_eq!(batches.due(start + EVERY * 3).unwrap().1.reads, 1);
    }

    #[test]
    fn the_times_kept_are_bounded_and_spread_by_rank() {
        let mut batches = Batches::default();
        for _ in 0..MOST + 9 {
            batches.ended(2, 1, Some(1));
        }
        assert_eq!(batches.done, MOST as u64 + 9);
        assert_eq!((batches.submitted_us.len(), batches.asked_us.len()), (MOST, MOST));
        let mut us: Vec<u32> = (1..=20).rev().map(|ms| ms * 1000).collect();
        assert_eq!(spread(&mut us), "10.0 ms median, 19.0 at 95 %, 20.0 the longest (of 20)");
        assert_eq!(spread(&mut []), "none");
    }

    #[test]
    fn a_switch_that_goes_by_turns_has_its_batches_told_apart() {
        let mut batches = Batches::default();
        batches.end_on(false, 10_000);
        assert_eq!(batches.by_turns(), "");
        batches.end_on(true, 4_000);
        batches.end_on(true, 8_000);
        assert_eq!(
            batches.by_turns(),
            "; from its Submit to done on average 10.0 ms without LEONIDA_DSTORAGE_TOGETHER (of 1), 6.0 with it (of 2)"
        );
    }
}
