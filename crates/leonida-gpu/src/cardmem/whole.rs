//! The budget a player asks for is of the whole card.
//!
//! Who names 8 GB wants no more than that in use on the card, as the system's own tools show it. What other programs
//! hold there (the desktop, a browser, a recorder) is no less in the way than what the title does, and the system
//! takes it off by itself only where the card is full: a card of 12 GB with a budget of 8 asked for had 8.9 in use.
//! So the title gets what the others leave of the budget ([`ours`]).
//!
//! Windows' counter of the card's memory in use by all programs is read every few seconds on a thread of its own, and
//! only while a budget is asked for. Wine has none: the budget is the title's alone there, as it is until the counter
//! has answered.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, Once, PoisonError};
use std::time::Duration;

use windows::Win32::Foundation::LUID;
use windows_sys::Win32::System::Performance::*;

/// How often the counter is read.
const EVERY: Duration = Duration::from_secs(3);
/// How long the start waits for its first answer (some tenths of a second).
const PATIENCE: Duration = Duration::from_secs(2);
/// The others' share follows by steps of this at the least: it goes up and down a little all the time.
const STEP: u64 = 128 << 20;

/// Bytes other programs hold of the card, as last taken.
static OTHERS: AtomicU64 = AtomicU64::new(0);
/// Whether the counter has answered once, or never will.
static KNOWN: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// What is the title's of a budget of `asked` bytes for the whole card: less what `others` hold, a quarter at the
/// most, so that no other program leaves the title without enough to run.
fn ours(asked: u64, others: u64) -> u64 {
    asked - others.min(asked / 4)
}

/// What is the title's of a budget of `asked` bytes now (0: none asked for).
pub(super) fn of(asked: u64) -> u64 {
    ours(asked, OTHERS.load(Relaxed))
}

/// The others' share to go by, from the one so far and what they hold now.
fn step(was: u64, now: u64) -> u64 {
    if now.abs_diff(was) < STEP { was } else { now }
}

/// Reads the counter from now on. `wait`: until it has answered, for the start's choices go by it.
pub(super) fn begin(wait: bool) {
    static BEGUN: Once = Once::new();
    BEGUN.call_once(|| {
        let begun = !crate::host::on_wine()
            && std::thread::Builder::new().name("card-others".into()).spawn(watch).is_ok();
        if !begun {
            known();
        }
    });
    if wait {
        let guard = KNOWN.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = KNOWN.1.wait_timeout_while(guard, PATIENCE, |known| !*known);
    }
}

fn known() {
    *KNOWN.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    KNOWN.1.notify_all();
}

fn watch() {
    let Some(host) = crate::host::host_if_initialized() else { return known() };
    // SAFETY: a plain question to the live device.
    let counter = Counter::of(unsafe { host.device.GetAdapterLuid() });
    let Some(counter) = counter else {
        tracing::info!("card memory: how much other programs hold is not known; the budget asked for is the title's alone");
        return known();
    };
    loop {
        if super::ASKED.load(Relaxed) != 0
            && let Some((all, [_, own, ..])) = counter.read().zip(host.video_memory())
        {
            let was = OTHERS.load(Relaxed);
            let now = step(was, all.saturating_sub(own));
            if now != was {
                OTHERS.store(now, Relaxed);
                let asked = super::ASKED.load(Relaxed);
                tracing::info!(
                    "card memory: other programs hold {} MB; of the {} MB asked for the whole card {} are the title's",
                    now >> 20,
                    asked >> 20,
                    ours(asked, now) >> 20
                );
                crate::pager::card_budget_changed();
            }
        }
        known();
        std::thread::sleep(EVERY);
    }
}

/// `\GPU Adapter Memory(..)\Dedicated Usage`: what all programs together have of the card's own memory. It stays open
/// for the run, on the one thread that reads it.
struct Counter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl Counter {
    fn of(card: LUID) -> Option<Counter> {
        let path = format!("\\GPU Adapter Memory(luid_0x{:08X}_0x{:08X}_phys_0)\\Dedicated Usage\0", card.HighPart, card.LowPart);
        let path: Vec<u16> = path.encode_utf16().collect();
        let mut it = Counter { query: std::ptr::null_mut(), counter: std::ptr::null_mut() };
        // SAFETY: room for both handles, and a text with an end.
        unsafe {
            if PdhOpenQueryW(std::ptr::null(), 0, &mut it.query) != 0 {
                return None;
            }
            (PdhAddEnglishCounterW(it.query, path.as_ptr(), 0, &mut it.counter) == 0).then_some(())?;
        }
        it.read().map(|_| it)
    }

    fn read(&self) -> Option<u64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the query's own counter, and room for the value, asked for as a large integer.
        unsafe {
            let good = PdhCollectQueryData(self.query) == 0
                && PdhGetFormattedCounterValue(self.counter, PDH_FMT_LARGE, std::ptr::null_mut(), &mut value) == 0
                && value.CStatus <= 1;
            good.then(|| value.Anonymous.largeValue.max(0) as u64)
        }
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        if !self.query.is_null() {
            // SAFETY: opened above, and nobody has it any more.
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MB: u64 = 1 << 20;

    #[test]
    fn the_title_gets_what_others_leave_of_the_budget_and_three_quarters_at_the_least() {
        assert_eq!(ours(8192 * MB, 0), 8192 * MB);
        assert_eq!(ours(8192 * MB, 900 * MB), 7292 * MB);
        assert_eq!(ours(4096 * MB, 3000 * MB), 3072 * MB);
        assert_eq!(ours(0, 900 * MB), 0, "none asked for stays none");
    }

    #[test]
    fn small_moves_of_the_others_do_not_count() {
        assert_eq!([step(900 * MB, 1000 * MB), step(900 * MB, 1028 * MB), step(900 * MB, 700 * MB)], [900 * MB, 1028 * MB, 700 * MB]);
    }
}
