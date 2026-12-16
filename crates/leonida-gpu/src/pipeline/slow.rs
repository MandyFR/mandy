//! What else the driver was making while one creation took long: a line for each that takes [`LONG`] or more.
//! On an RTX 5090 (2026-12-16) a draw stood 1.73 s for a pipeline made from its blob, where they take 100 ms at most:
//! was the driver busy with another one?

use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) const LONG: Duration = Duration::from_millis(250);

/// The creations under way and the number begun since the start.
#[derive(Default)]
pub(super) struct Running {
    pub(super) now: Vec<(u64, Instant, bool)>,
    pub(super) begun: u64,
}

static RUNNING: Mutex<Running> = Mutex::new(Running { now: Vec::new(), begun: 0 });

impl Running {
    /// One begins: its number, the others under way, those of them without a blob, and the time of the oldest.
    pub(super) fn begin(&mut self, at: Instant, from_blob: bool) -> (u64, usize, usize, Duration) {
        let compiling = self.now.iter().filter(|(_, _, blob)| !blob).count();
        let oldest = self.now.iter().map(|(_, began, _)| at.duration_since(*began)).max().unwrap_or_default();
        let others = self.now.len();
        self.begun += 1;
        self.now.push((self.begun, at, from_blob));
        (self.begun, others, compiling, oldest)
    }

    /// The one of that number ended: the others begun since, and those still under way.
    pub(super) fn end(&mut self, number: u64) -> (u64, usize) {
        self.now.retain(|(n, _, _)| *n != number);
        (self.begun - number, self.now.len())
    }
}

/// Ends the creation of that number however `create` ends.
struct Ending(u64);
impl Drop for Ending {
    fn drop(&mut self) {
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).end(self.0);
    }
}

/// Runs `create`, the driver's call alone.
pub(super) fn told<T>(from_blob: bool, create: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let (number, others, compiling, oldest) =
        RUNNING.lock().unwrap_or_else(|e| e.into_inner()).begin(began, from_blob);
    let ending = Ending(number);
    let made = create();
    let took = began.elapsed();
    if took >= LONG {
        std::mem::forget(ending);
        let (since, still) = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).end(number);
        tracing::info!(
            ms = took.as_millis() as u64,
            from_blob,
            others_at_the_start = others,
            of_them_compiled = compiling,
            oldest_of_them_ms = oldest.as_millis() as u64,
            begun_meanwhile = since,
            still_under_way = still,
            thread = std::thread::current().name().unwrap_or("?"),
            "pipeline: one creation took long in the driver"
        );
    }
    made
}

#[cfg(test)]
mod tests {
    use super::Running;
    use std::time::{Duration, Instant};

    #[test]
    fn a_creation_knows_the_others_around_it() {
        let mut running = Running::default();
        let start = Instant::now();
        let (first, others, _, _) = running.begin(start, false);
        assert_eq!(others, 0);
        let (second, others, compiling, oldest) = running.begin(start + Duration::from_millis(30), true);
        assert_eq!((others, compiling, oldest), (1, 1, Duration::from_millis(30)));
        assert_eq!(running.end(first), (1, 1));
        assert_eq!(running.end(second), (0, 0));
    }
}
