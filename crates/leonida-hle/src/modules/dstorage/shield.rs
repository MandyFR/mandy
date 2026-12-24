//! The first two workers run what the frame waits for above the title's
//! threads (`LEONIDA_DSTORAGE_SHIELD`, on by default): a read of an urgent
//! class, one that has waited, or one into a mip's buffer, from its start to
//! its status entry, the landing of its mip between them. Else a read just
//! submitted runs below every thread of the title until it has waited long
//! enough (`active_priority`), and on a processor the frame fills that wait is
//! the whole of its time.
//!
//! The two share 60 ms of each 100, the time in file reads and sleeps left
//! out; past that a read keeps the priority it has without this, the title's at
//! least. A read already begun is not cut short. They go no higher than the
//! audio decoder's thread, and where that one was put at the title's level or
//! below (`LEONIDA_XMA_PRIORITY`) this is off: reads would go before the sound.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{ABOVE_NORMAL, NORMAL};

const ALLOWANCE: Duration = Duration::from_millis(60);
const WINDOW: Duration = Duration::from_millis(100);
/// The workers that have it, by their number.
const READERS: usize = 2;
/// A read of any class that has waited this long has it.
pub(super) const WAITED: Duration = Duration::from_millis(8);

/// `LEONIDA_DSTORAGE_SHIELD`: on unless turned off, read once.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = leonida_core::switch::on_by_default("LEONIDA_DSTORAGE_SHIELD");
        let decoder = crate::modules::audio::decoder_priority();
        let on = asked && super::priorities() && decoder >= ABOVE_NORMAL;
        tracing::info!(
            on,
            audio_decoder_priority = decoder,
            "dstorage: the first two workers run the reads the frame waits for above the title's threads, 60 ms of each \
             100 between them (LEONIDA_DSTORAGE_SHIELD)"
        );
        on
    })
}

/// Whether worker `reader` runs so a read the frame waits for (`wanted`).
pub(super) fn covers(burst: bool, reader: usize, wanted: bool) -> bool {
    !burst && reader < READERS && wanted
}

/// What the reads run so have taken of the last [`WINDOW`].
struct Spent {
    sum: Duration,
    ended: VecDeque<(Instant, Duration)>,
}

impl Spent {
    const fn new() -> Self {
        Self { sum: Duration::ZERO, ended: VecDeque::new() }
    }

    fn left(&mut self, now: Instant) -> bool {
        while let Some(&(at, cost)) = self.ended.front() {
            if now.saturating_duration_since(at) < WINDOW {
                break;
            }
            self.ended.pop_front();
            self.sum -= cost;
        }
        self.sum < ALLOWANCE
    }

    fn charge(&mut self, now: Instant, cost: Duration) {
        self.sum += cost;
        self.ended.push_back((now, cost));
    }
}

static SPENT: Mutex<Spent> = Mutex::new(Spent::new());
/// Since the last line: reads run so, those past the allowance, and the
/// microseconds charged.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

thread_local! {
    /// The read this worker runs so: when it began, and its time in file reads
    /// and sleeps.
    static RUNNING: Cell<Option<(Instant, Duration)>> = const { Cell::new(None) };
}

fn lock(spent: &Mutex<Spent>) -> std::sync::MutexGuard<'_, Spent> {
    spent.lock().unwrap_or_else(|e| e.into_inner())
}

/// A worker begins a read it covers, whose priority is `own` without this: the
/// priority it runs at, until [`end`].
pub(super) fn begin(own: i32) -> i32 {
    let priority = begin_in(&SPENT, own);
    COUNTS[usize::from(RUNNING.get().is_none())].fetch_add(1, Relaxed);
    priority
}

fn begin_in(spent: &Mutex<Spent>, own: i32) -> i32 {
    let now = Instant::now();
    if !lock(spent).left(now) {
        return own.max(NORMAL);
    }
    RUNNING.set(Some((now, Duration::ZERO)));
    own.max(ABOVE_NORMAL)
}

/// Runs a file read or a sleep: no time of the processor's.
#[inline]
pub(super) fn waits<T>(wait: impl FnOnce() -> T) -> T {
    let running = RUNNING.get();
    let counted = super::ecores::counts();
    if running.is_none() && !counted {
        return wait();
    }
    let from = Instant::now();
    let result = wait();
    let took = from.elapsed();
    if let Some((began, waited)) = running {
        RUNNING.set(Some((began, waited + took)));
    }
    if counted {
        super::ecores::waited(took);
    }
    result
}

/// The read is done, or this worker ran none so. The priority is the
/// worker's to change: it keeps it for the status entry it now writes.
pub(super) fn end() {
    end_in(&SPENT);
}

fn end_in(spent: &Mutex<Spent>) {
    let Some((began, waited)) = RUNNING.take() else { return };
    let mut spent = lock(spent);
    // (Under the lock, so that the ends stay in order.)
    let now = Instant::now();
    let cost = now.saturating_duration_since(began).saturating_sub(waited);
    spent.charge(now, cost);
    drop(spent);
    COUNTS[2].fetch_add(cost.as_micros() as u64, Relaxed);
}

/// The counts since the last line, `past` ago.
pub(super) fn say(past: Duration) {
    let [run, over, us] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    if run + over != 0 {
        tracing::info!(
            "dstorage: reads run above the title's threads over {:.1} s (LEONIDA_DSTORAGE_SHIELD): {run}, {:.1} ms of the \
             processor in all; {over} more past the allowance",
            past.as_secs_f64(),
            us as f64 / 1e3,
        );
    }
}

/// Reads run so since the last line.
#[cfg(test)]
pub(super) fn run_so() -> u64 {
    COUNTS[0].load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_primaries_alone_run_so_and_only_what_the_frame_waits_for() {
        assert!(covers(false, 0, true) && covers(false, 1, true));
        assert!(!covers(false, 2, true) && !covers(true, 0, true) && !covers(false, 0, false));
    }

    #[test]
    fn the_allowance_is_of_the_last_hundred_milliseconds() {
        let ms = Duration::from_millis;
        let at = Instant::now();
        let mut spent = Spent::new();
        assert!(spent.left(at));
        spent.charge(at, ms(40));
        assert!(spent.left(at + ms(20)));
        // The last one runs over: it is charged whole.
        spent.charge(at + ms(30), ms(21));
        assert!(!spent.left(at + ms(99)));
        assert!(spent.left(at + ms(100)));
        assert_eq!(spent.sum, ms(21));
        assert!(spent.left(at + ms(130)));
        assert_eq!((spent.sum, spent.ended.len()), (Duration::ZERO, 0));
    }

    #[test]
    fn a_read_is_raised_within_the_allowance_and_never_put_below_its_own_priority() {
        let spent = Mutex::new(Spent::new());
        let begin = |own| begin_in(&spent, own);
        let (below, over) = (super::super::BELOW_NORMAL, ABOVE_NORMAL + 1);
        assert_eq!([below, ABOVE_NORMAL, over].map(begin), [ABOVE_NORMAL, ABOVE_NORMAL, over]);
        let slept = Duration::from_millis(30);
        assert_eq!(waits(|| { std::thread::sleep(slept); 7 }), 7);
        assert!(RUNNING.get().unwrap().1 >= slept, "the sleep is no time of the processor's");
        end_in(&spent);
        end_in(&spent);
        assert_eq!(lock(&spent).ended.len(), 1, "charged once");
        lock(&spent).charge(Instant::now(), ALLOWANCE);
        assert_eq!([below, ABOVE_NORMAL].map(begin), [NORMAL, ABOVE_NORMAL]);
        assert!(RUNNING.get().is_none(), "nothing to charge past the allowance");
        assert_eq!(waits(|| 7), 7);
        end_in(&spent);
        assert_eq!(lock(&spent).ended.len(), 2);
    }
}
