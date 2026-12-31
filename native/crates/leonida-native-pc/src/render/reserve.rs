//! The card's memory asked of Windows as this process's own, as the usual engine does (`leonida-gpu` `cardmem/reserve.rs`). (origin: NOTICE.md)
//!
//! Windows gives a process a budget of the card's memory and takes from it when other programs ask for some. What the game has beyond it goes to the PC's
//! memory, and frames stay slow until it is back. A process may say how much of the card it cannot do without: the budget is held at no less, and the
//! others are taken from first. No byte is taken by it, and nothing that is drawn changes. It helps where other programs want the card, not where the game
//! alone is too large for it.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// How often it is looked at, the change that sets it again, and the one that is worth a line.
const EVERY: Duration = Duration::from_secs(1);
const STEP: u64 = 32 << 20;
const SAID: u64 = 256 << 20;
/// Refusals in a row after which it is not asked again.
const TRIES: u32 = 5;
/// Whether a small card does so by itself, as in the usual engine. On an RTX 4070 laptop (8 GB) with 1.5 GB of its card taken by another program, two games
/// with it and two without: 19.4 and 18.3 frames a second on average, which is within what two equal games differ by, and nothing was slower for it.
const BY_ITSELF: bool = true;
/// Cards with less than this are small: those of 8 GB and below.
const SMALL: u64 = 9_000 << 20;

/// Whether the memory is reserved, with `LEONIDA_VRAM_RESERVE` as `asked`, on a card with `physical` bytes of its own.
fn asked_on(asked: Option<&str>, physical: u64, shares: bool, wine: bool) -> bool {
    if shares || physical == 0 {
        return false;
    }
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => BY_ITSELF && !wine && physical < SMALL,
    }
}

/// What to reserve: the budget, at most what Windows says it can (more is refused). What is held already can be held again.
fn target(available: u64, held: u64, budget: u64) -> u64 {
    available.max(held).min(budget)
}

fn due(target: u64, set: Option<u64>, held: u64) -> bool {
    target != 0 && set.is_none_or(|s| s.abs_diff(target) >= STEP || held.saturating_add(STEP) < target)
}

/// What is known from one look to the next.
#[derive(Default)]
struct State {
    at: Option<Instant>,
    set: Option<u64>,
    refused: u32,
}

impl State {
    /// One look at it: `ask` says the budget, what Windows would reserve and what it holds already, `reserve` has it hold so much. Whether it is over, and
    /// nothing more is asked. (`on`: it is wanted at all. Else neither of the two is ever called.)
    fn look(&mut self, on: bool, now: Instant, ask: impl FnOnce() -> Option<[u64; 3]>, reserve: impl FnOnce(u64) -> Result<(), String>) -> bool {
        if !on {
            return true;
        }
        if self.at.is_some_and(|at| now.saturating_duration_since(at) < EVERY) {
            return false;
        }
        self.at = Some(now);
        let Some([budget, available, held]) = ask() else { return false };
        let target = target(available, held, super::limit::of(budget));
        if !due(target, self.set, held) {
            return false;
        }
        match reserve(target) {
            Ok(()) => {
                if self.set.is_none_or(|s| s.abs_diff(target) >= SAID) {
                    let [target, budget, available] = [target, budget, available].map(|bytes| bytes >> 20);
                    tracing::info!("PC renderer: {target} MiB of the card's memory reserved for the game, of a budget of {budget}; Windows could reserve {available} (LEONIDA_VRAM_RESERVE)");
                }
                (self.set, self.refused) = (Some(target), 0);
            }
            Err(e) => {
                self.refused += 1;
                if self.refused == TRIES {
                    tracing::warn!("PC renderer: Windows does not reserve {} MiB of the card's memory for the game: {e}", target >> 20);
                }
            }
        }
        self.refused >= TRIES
    }
}

/// The engine ended a frame: once a second at most.
pub(super) fn look() {
    static ON: OnceLock<bool> = OnceLock::new();
    static STATE: Mutex<State> = Mutex::new(State { at: None, set: None, refused: 0 });
    /// Nothing more is asked.
    static OVER: AtomicBool = AtomicBool::new(false);
    if OVER.load(Relaxed) || super::card_memory() == 0 {
        return;
    }
    let on = *ON.get_or_init(|| {
        let asked = std::env::var("LEONIDA_VRAM_RESERVE").ok();
        asked_on(asked.as_deref(), super::card_memory(), super::card::shares_memory(), crate::panels::on_wine())
    });
    let mut state = match STATE.try_lock() {
        Ok(state) => state,
        Err(TryLockError::Poisoned(e)) => PoisonError::into_inner(e),
        Err(TryLockError::WouldBlock) => return,
    };
    if state.look(on, Instant::now(), super::card::reservable, super::card::reserve) {
        OVER.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn a_card_reserves_where_it_is_told_to() {
        let (small, large) = (8188 * MIB, 12_282 * MIB);
        assert_eq!([small, large, 0].map(|card| asked_on(None, card, false, false)), [BY_ITSELF, false, false]);
        assert!(!asked_on(None, small, true, false), "a card that shares the PC's memory");
        assert!(!asked_on(None, small, false, true), "not Windows itself");
        for no in ["0", "off", " No ", "false"] {
            assert!(!asked_on(Some(no), small, false, false), "{no}");
        }
        for yes in ["1", "on", " Yes "] {
            assert_eq!([(large, false), (small, true)].map(|(card, shares)| asked_on(Some(yes), card, shares, false)), [true, false], "{yes}");
        }
    }

    #[test]
    fn what_is_reserved_is_the_budget_as_far_as_windows_allows() {
        assert_eq!(target(3900 * MIB, 0, 6600 * MIB), 3900 * MIB);
        assert_eq!(target(7300 * MIB, 0, 6600 * MIB), 6600 * MIB);
        assert_eq!(target(100 * MIB, 3900 * MIB, 6600 * MIB), 3900 * MIB, "Windows' room counted without what is held");
        assert_eq!(target(100 * MIB, 6600 * MIB, 6100 * MIB), 6100 * MIB, "a budget that fell");
    }

    #[test]
    fn it_is_set_again_only_where_it_moved() {
        assert!(due(3900 * MIB, None, 0));
        assert!(!due(0, None, 0));
        assert_eq!([3900, 3920, 3932, 3868].map(|mib| due(mib * MIB, Some(3900 * MIB), 3900 * MIB)), [false, false, true, true]);
        assert!(due(3900 * MIB, Some(3900 * MIB), 3000 * MIB), "Windows holds less than was set");
    }

    /// Windows is asked nothing where it is not wanted; where it is, once a second, and it holds something new only where that moved.
    #[test]
    fn windows_is_asked_only_where_it_is_wanted() {
        let (mut asked, mut held) = (0, Vec::new());
        let began = Instant::now();
        let mut look = |state: &mut State, on: bool, after: Duration, has: [u64; 3], agrees: bool| {
            let over = state.look(
                on,
                began + after,
                || {
                    asked += 1;
                    Some(has)
                },
                |bytes| {
                    held.push(bytes / MIB);
                    if agrees { Ok(()) } else { Err("no".to_owned()) }
                },
            );
            (over, asked, held.clone())
        };
        let (none, has) = (Duration::ZERO, [6600 * MIB, 3900 * MIB, 0]);
        assert_eq!(look(&mut State::default(), false, none, has, true), (true, 0, vec![]), "not wanted: it is over, and nobody was asked");
        let mut state = State::default();
        assert_eq!(look(&mut state, true, none, has, true), (false, 1, vec![3900]));
        assert_eq!(look(&mut state, true, EVERY - Duration::from_millis(1), has, true), (false, 1, vec![3900]), "within the second");
        assert_eq!(look(&mut state, true, EVERY, [6600 * MIB, 0, 3900 * MIB], true), (false, 2, vec![3900]), "it is held");
        assert_eq!(look(&mut state, true, 2 * EVERY, [3000 * MIB, 0, 3900 * MIB], true), (false, 3, vec![3900, 3000]), "the budget fell");
        // Refused five times in a row it is over.
        let mut state = State::default();
        let said: Vec<bool> = (0..TRIES).map(|n| look(&mut state, true, n * EVERY, has, false).0).collect();
        assert_eq!(said, [false, false, false, false, true]);
    }
}
