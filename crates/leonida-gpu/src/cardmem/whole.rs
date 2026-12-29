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

/// Of the budget others take one part in so many at the most ([`ours`]).
const OTHERS_PART: u64 = 8;

/// What is the title's of a budget of `asked` bytes for the whole card: less what `others` hold, an eighth at the most.
/// With a quarter a budget of 8 GB left the title 6,144 MB, where a card of 8 GB lets it have some 7,300, and what does
/// not fit comes off the textures alone.
fn ours(asked: u64, others: u64) -> u64 {
    asked - others.min(asked / OTHERS_PART)
}

/// What is the title's of a budget of `asked` bytes now (0: none asked for).
pub(super) fn of(asked: u64) -> u64 {
    ours(asked, OTHERS.load(Relaxed))
}

/// Tests: others hold so much.
#[cfg(test)]
pub(super) fn others_hold(bytes: u64) {
    OTHERS.store(bytes, Relaxed);
}

/// The others' share to go by, from the one so far and what they hold now.
fn step(was: u64, now: u64) -> u64 {
    if now.abs_diff(was) < STEP { was } else { now }
}

/// Whether the title's part of a budget of `asked` bytes is another one when others hold `now` and not `was`.
fn moves(asked: u64, was: u64, now: u64) -> bool {
    ours(asked, was) != ours(asked, now)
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
            OTHERS.store(now, Relaxed);
            let asked = super::ASKED.load(Relaxed);
            if moves(asked, was, now) {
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
    fn the_title_gets_what_others_leave_of_the_budget_and_seven_eighths_at_the_least() {
        assert_eq!(ours(8192 * MB, 0), 8192 * MB);
        assert_eq!(ours(8192 * MB, 900 * MB), 7292 * MB);
        assert_eq!([1024, 1025, 3800, 20_000].map(|others| ours(8192 * MB, others * MB) / MB), [7168; 4]);
        assert_eq!(ours(4096 * MB, 3000 * MB), 3584 * MB);
        assert_eq!(ours(0, 900 * MB), 0, "none asked for stays none");
    }

    /// Once others hold more than comes off, what they do besides leaves the title's part as it is: nothing is said and
    /// no budget taken again.
    #[test]
    fn what_others_do_past_their_eighth_moves_nothing() {
        let moves = |was: u64, now: u64| moves(8192 * MB, was * MB, now * MB);
        assert_eq!([moves(0, 900), moves(900, 1028), moves(3800, 1000), moves(900, 3800)], [true; 4]);
        assert_eq!([moves(1024, 3800), moves(3800, 5000), moves(3800, 1024), moves(900, 900)], [false; 4]);
    }

    /// The size of card to behave as is the limit as it was named; what others hold comes off the title's part alone.
    #[test]
    fn the_limit_is_told_as_it_was_named_with_the_titles_part_of_it() {
        let at = |limit: Option<u64>, others: u64| super::super::with_limit(limit.map(|mb| mb * MB), others * MB, super::super::limit);
        assert_eq!([at(Some(8192), 3800), at(Some(8192), 900)], [[8192 * MB, 7168 * MB], [8192 * MB, 7292 * MB]]);
        assert_eq!(at(None, 3800), [0, 0]);
    }

    #[test]
    fn small_moves_of_the_others_do_not_count() {
        assert_eq!([step(900 * MB, 1000 * MB), step(900 * MB, 1028 * MB), step(900 * MB, 700 * MB)], [900 * MB, 1028 * MB, 700 * MB]);
    }
}
