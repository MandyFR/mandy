//! How long the oldest read waits for a worker, for who chooses by it (`apps/leonida` `stream_speed.rs`). Nothing is
//! kept until [`observe`]; then the scheduler, which holds its lock there anyway, says it at each change of its queues.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

static CLOCK: OnceLock<Instant> = OnceLock::new();
/// When the oldest read was submitted, in microseconds of [`CLOCK`] and one more; 0: none waits.
static OLDEST: AtomicU64 = AtomicU64::new(0);

/// Has the oldest read's wait kept from now on.
pub fn observe() {
    CLOCK.get_or_init(Instant::now);
}

/// The oldest read waiting was submitted `at` (`None`: none waits), asked of the scheduler only while it is kept.
pub(super) fn publish(at: impl FnOnce() -> Option<Instant>) {
    if let Some(start) = CLOCK.get() {
        OLDEST.store(
            at().map_or(0, |at| {
                1 + at.saturating_duration_since(*start).as_micros() as u64
            }),
            Relaxed,
        );
    }
}

/// How long the oldest read has waited, in microseconds; 0 with none, or while it is not kept.
pub fn us() -> u64 {
    match (OLDEST.load(Relaxed), CLOCK.get()) {
        (0, _) | (_, None) => 0,
        (stamp, Some(start)) => (start.elapsed().as_micros() as u64).saturating_sub(stamp - 1),
    }
}
