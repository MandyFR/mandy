//! The title's watchdog while the card's driver holds a call of ours
//! (`LEONIDA_DRIVER_STALL_FEED`, on by default).
//!
//! The title ends itself after 30 s without a frame. On a card short of memory
//! the driver can stand for many seconds in one call, or the card in one
//! submission, while memory is moved out to make room, and nothing is wrong. The
//! watchdog was fed only while pipelines are being made (`crate::pipeline`).
//! Now also while a call of ours has stood in the driver for [`LONG_MS`], or,
//! with the card's use past what the layer aims at, a wait of ours for the card;
//! for [`MOST_MS`] without a frame at most, so that a hang still ends the run.
//! A device that is lost ends it before that (`super::lost`).
//!
//! From another port: `docs/credits.md`.

use std::sync::Mutex;
#[cfg(test)]
use std::sync::atomic::Ordering::Release;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

use super::{Doing, SLOT, SLOTS, Slot, TAKEN, now_ms};

/// A call or a wait this long is a stall.
const LONG_MS: u64 = 2_000;
/// The longest time without a frame that is still fed.
const MOST_MS: u64 = 120_000;

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_DRIVER_STALL_FEED"))
}

#[derive(Default)]
struct State {
    /// The frame last seen, and when it was new.
    frame: Option<(u64, Instant)>,
    /// Whether the card's use was past its target when that could last be read:
    /// a thread that stands in the driver may hold the figures.
    short: bool,
    feeding: bool,
}

/// Whether the watchdog is fed now for a stall of the driver's: asked twice a
/// second by the thread that feeds it (`crate::pipeline`).
pub(crate) fn wanted() -> bool {
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    if !on() {
        return false;
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = state.get_or_insert_with(State::default);
    if let Some(figures) = crate::cardmem::figures_last() {
        state.short = figures.used > figures.target();
    }
    let (at, frame) = (Instant::now(), crate::frame::current());
    let since = match state.frame {
        Some((of, since)) if of == frame => since,
        _ => state.frame.insert((frame, at)).1,
    };
    let frameless = at.duration_since(since).as_millis() as u64;
    let taken = (TAKEN.load(Relaxed) as usize).min(SLOTS);
    let notes = SLOT[..taken].iter().filter_map(Slot::note).map(|(what, since)| (Doing::from(what), since));
    let [driver, card] = longest(now_ms(), notes);
    let feed = holds(driver, card, state.short, frameless);
    if feed != state.feeding {
        state.feeding = feed;
        if feed {
            tracing::warn!(
                in_the_driver_ms = driver,
                waiting_for_the_card_ms = card,
                card_memory_short = state.short,
                "title's watchdog: fed while the card's driver holds us (LEONIDA_DRIVER_STALL_FEED)"
            );
        } else {
            tracing::info!(frameless_ms = frameless, "title's watchdog: no longer fed for the card's driver");
        }
    }
    feed
}

/// How long the oldest call into the driver and the oldest wait for the card of
/// `notes` (what a thread does, since when) have stood at `now`, in ms.
fn longest(now: u64, notes: impl Iterator<Item = (Doing, u64)>) -> [u64; 2] {
    notes.fold([0; 2], |[driver, card], (what, since)| {
        let ms = now.saturating_sub(since);
        match what {
            Doing::DriverCall => [driver.max(ms), card],
            Doing::CardWait => [driver, card.max(ms)],
            _ => [driver, card],
        }
    })
}

/// Whether a stall of `driver` ms in the driver and `card` ms waiting for the
/// card is fed through, `frameless` ms after the last frame, with the card's
/// memory `short` or not.
fn holds(driver: u64, card: u64, short: bool, frameless: u64) -> bool {
    frameless < MOST_MS && (driver >= LONG_MS || (short && card >= LONG_MS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_stall_in_the_driver_is_fed_through_for_two_minutes() {
        assert!(holds(2_000, 0, false, 2_100));
        assert!(holds(0, 2_000, true, 2_100), "the card stands and is short of memory");
        assert!(!holds(0, 60_000, false, 60_000), "the card stands with room: a hang");
        assert!(!holds(1_999, 1_999, true, 60_000), "many short ones");
        assert!(holds(119_000, 0, true, 119_999));
        assert!(!holds(120_000, 120_000, true, 120_000), "two minutes without a frame");
    }

    #[test]
    fn the_oldest_call_and_the_oldest_wait_count_and_nothing_else() {
        let notes = [
            (Doing::GuardsLock, 0),
            (Doing::DriverCall, 7_000),
            (Doing::CardWait, 6_000),
            (Doing::DriverCall, 4_000),
            (Doing::PipelineMake, 100),
        ];
        assert_eq!(longest(10_000, notes.into_iter()), [6_000, 4_000]);
        assert_eq!(longest(3_000, notes.into_iter()), [0, 0], "noted ahead of the clock that is read");
        assert_eq!(longest(10_000, notes.into_iter().filter(|n| n.0 == Doing::Idle)), [0, 0]);
    }

    #[test]
    fn a_call_that_ends_while_it_is_looked_at_never_stands_since_the_process_began() {
        use std::sync::atomic::AtomicBool;
        static ENDS: AtomicBool = AtomicBool::new(false);
        let (told, tells) = std::sync::mpsc::channel();
        let calls = std::thread::spawn(move || {
            told.send(super::super::slot().expect("a slot")).unwrap();
            while !ENDS.load(Relaxed) {
                // (The time of a call as long after the start as one of a real game; before and behind it the slot has nothing and nought.)
                let s = super::super::slot().unwrap();
                s.since.store(5_000_000, Release);
                s.what.store(Doing::DriverCall as u32, Release);
                super::super::put_back(Some((Doing::Nothing as u32, 0, 0)));
            }
        });
        let s = tells.recv().unwrap();
        let mut seen = 0;
        for _ in 0..2_000_000 {
            if let Some((what, since)) = s.note() {
                if what == Doing::DriverCall as u32 {
                    assert_eq!(since, 5_000_000);
                    seen += 1;
                }
            }
        }
        ENDS.store(true, Relaxed);
        calls.join().unwrap();
        assert!(seen > 0, "the calls were never seen at all");
    }

    #[test]
    fn a_call_into_the_driver_is_noted_until_it_returns_over_what_was_noted_before() {
        let mine = || {
            let s = super::super::slot().expect("a slot");
            (Doing::from(s.what.load(Relaxed)), s.arg.load(Relaxed))
        };
        let _line = super::super::doing(Doing::LineWait, 7);
        {
            let _call = super::super::in_driver();
            assert_eq!(mine().0, Doing::DriverCall);
        }
        assert_eq!(mine(), (Doing::LineWait, 7));
    }
}
