//! Variables that F1 changes while the title runs.
//!
//! A feature that reads its `LEONIDA_*` variable once can follow the settings
//! menu only at the next start. One that can change in play keeps what it reads
//! in a [`Live`] instead: the answer is kept until the menu gives a variable
//! another value ([`give`]), then read again. A look costs two loads.
//!
//! The variable stays the one place the choice lives: `leonida run` sets it from
//! the menu's file before the title starts, one the player set goes first (the
//! menu leaves such a row alone), and F1 sets it again as the row changes.
//!
//! `LEONIDA_LIVE_SETTINGS=0` ([`on`]): the options that became live with this
//! module wait for the next start again, as they did.
//!
//! Adapted from a GPL-3.0 port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Counts the variables given since the start; a [`Live`] reads again once it moved.
static GIVEN: AtomicU32 = AtomicU32::new(1);

/// Whether the options that go by this module follow the menu in play
/// (`LEONIDA_LIVE_SETTINGS`, on unless turned off). Read once.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on_by_default("LEONIDA_LIVE_SETTINGS"))
}

/// Gives the variable `var` the value `to` (`None`: takes it away), and has every
/// [`Live`] read its own again at its next look.
pub fn give(var: &str, to: Option<&str>) {
    // SAFETY: on Windows the environment is the system's, which locks it for every reader and writer.
    unsafe {
        match to {
            Some(to) => std::env::set_var(var, to),
            None => std::env::remove_var(var),
        }
    }
    read_again();
}

/// Every [`Live`] reads its variable again at its next look.
fn read_again() {
    // (0 is a `Live` that never read; four billion changes are not to be feared.)
    GIVEN.fetch_add(1, Ordering::AcqRel);
}

/// A number read from the environment by `read`, kept until a variable is given.
pub struct Live {
    read: fn() -> u32,
    /// [`GIVEN`] as it was read, above the number; 0: not read yet.
    kept: AtomicU64,
}

impl Live {
    /// What `read` gives, read at the first look.
    pub const fn new(read: fn() -> u32) -> Self {
        Self {
            read,
            kept: AtomicU64::new(0),
        }
    }

    /// The number now: the one kept, or read again after a change.
    pub fn get(&self) -> u32 {
        let given = GIVEN.load(Ordering::Acquire);
        let kept = self.kept.load(Ordering::Relaxed);
        if (kept >> 32) as u32 == given {
            return kept as u32;
        }
        // (Two threads that read at once read the same; one that read just before a change reads
        // again at its next look, for it keeps the count it found.)
        let number = (self.read)();
        self.kept.store(
            u64::from(given) << 32 | u64::from(number),
            Ordering::Relaxed,
        );
        number
    }

    /// As [`Self::get`], for a switch: `read` gave 0 for off.
    pub fn is_on(&self) -> bool {
        self.get() != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_is_read_again_once_it_is_given_and_not_before() {
        static READS: AtomicU32 = AtomicU32::new(0);
        const VAR: &str = "LEONIDA_LIVE_TEST";
        static LIVE: Live = Live::new(|| {
            READS.fetch_add(1, Ordering::Relaxed);
            std::env::var(VAR)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        });
        give(VAR, None);
        assert_eq!((LIVE.get(), LIVE.is_on()), (0, false));
        let reads = READS.load(Ordering::Relaxed);
        for _ in 0..100 {
            assert_eq!(LIVE.get(), 0);
        }
        assert_eq!(
            READS.load(Ordering::Relaxed),
            reads,
            "kept between two changes"
        );
        give(VAR, Some("7"));
        assert_eq!((LIVE.get(), LIVE.is_on()), (7, true));
        give(VAR, Some("4294967295"));
        assert_eq!(LIVE.get(), u32::MAX);
        give(VAR, None);
        assert_eq!(LIVE.get(), 0);
    }
}
