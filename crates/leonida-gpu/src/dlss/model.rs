//! The model (NGX's preset) DLSS Super Resolution and DLSS Ray Reconstruction
//! are made with, changed while the title runs.
//!
//! A feature keeps the model it was made with, so another one asked for in the
//! menu (`LEONIDA_DLSS_PRESET`, `LEONIDA_DLSS_RR_PRESET`, read again by
//! `leonida_core::live`) is a feature made again. A feature takes hundreds of
//! megabytes of the card's memory, and lists on their way to the card hold the
//! old one for two or three frames more. So the change is taken once it has stood
//! [`STANDS_MS`] (the arrows of the menu go through the models between two), the
//! old feature is let go first, and the new one is made once no list holds it
//! ([`Outgoing`]): there are never two for this. Meanwhile nothing is recorded and
//! the output keeps the last picture, as it does for a frame of ray reconstruction
//! without its guides. The new feature begins its history anew.
//!
//! A model that cannot be made leaves the one before it ([`failed`]).
//!
//! The old feature let go first is adapted from a GPL-3.0-or-later port
//! (docs/credits.md).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, Weak};

use leonida_core::live::Live;

use super::{Feature, Preset, now_ms, preset_name};

/// A model is taken once it has been asked for this long.
const STANDS_MS: u64 = 600;
/// `auto` ([`Preset::ByMode`]) as [`ASKED`] keeps it.
const BY_MODE: u32 = u32::MAX - 1;
/// No model.
const NONE: u32 = u32::MAX;

/// What is asked for, of Super Resolution and of Ray Reconstruction.
static ASKED: [Live; 2] = [
    Live::new(|| match super::preset() {
        Preset::Fixed(model) => model,
        Preset::ByMode => BY_MODE,
    }),
    Live::new(super::rr_preset),
];
/// The model the last feature of each kind was made with, and one that could not be made.
static MADE: [AtomicU32; 2] = [const { AtomicU32::new(NONE) }; 2];
static REFUSED: [AtomicU32; 2] = [const { AtomicU32::new(NONE) }; 2];
/// The model asked for in place of the one a feature of each kind has, and since when ([`now_ms`]).
static CHANGE: Mutex<[Option<(u32, u64)>; 2]> = Mutex::new([None; 2]);

/// The model for a feature at the perf-quality value `quality`, of Ray Reconstruction (`rr`) or of Super Resolution.
pub(super) fn now(rr: bool, quality: i32) -> u32 {
    let kind = usize::from(rr);
    let asked = match ASKED[kind].get() {
        BY_MODE => Preset::ByMode.at(quality),
        model => model,
    };
    in_place_of(asked, REFUSED[kind].load(Relaxed), MADE[kind].load(Relaxed))
}

/// The model `asked` for, or the last one `made` where it was `refused`.
fn in_place_of(asked: u32, refused: u32, made: u32) -> u32 {
    if asked == refused && made != NONE {
        made
    } else {
        asked
    }
}

/// Whether a feature `made` with one model stays although `wanted` is asked for: the same, or one that has not stood
/// long enough yet.
pub(super) fn stays(rr: bool, made: u32, wanted: u32) -> bool {
    let mut change = CHANGE.lock().unwrap_or_else(|e| e.into_inner());
    stays_at(&mut change[usize::from(rr)], made, wanted, now_ms())
}

fn stays_at(change: &mut Option<(u32, u64)>, made: u32, wanted: u32, now: u64) -> bool {
    if made == wanted {
        *change = None;
        return true;
    }
    match *change {
        Some((model, since)) if model == wanted => now.saturating_sub(since) < STANDS_MS,
        _ => {
            *change = Some((wanted, now));
            true
        }
    }
}

/// A feature was made with `model`.
pub(super) fn made(rr: bool, model: u32) {
    MADE[usize::from(rr)].store(model, Relaxed);
}

/// No feature could be made with `model`. Whether the model before it is to be made again in its place: there was one,
/// and it was another.
pub(super) fn failed(rr: bool, model: u32) -> bool {
    let kind = usize::from(rr);
    let before = MADE[kind].load(Relaxed);
    if before == NONE || before == model {
        return false;
    }
    REFUSED[kind].store(model, Relaxed);
    tracing::warn!(
        ray_reconstruction = rr,
        "DLSS: the model {} could not be made, {} goes on",
        preset_name(model),
        preset_name(before)
    );
    true
}

/// A feature let go for another model, while a list on its way to the card may hold it.
#[derive(Default)]
pub(super) struct Outgoing(Mutex<Option<(Weak<Feature>, u64)>>);

impl Outgoing {
    /// `old` is let go for `model`.
    pub(super) fn leaves(&self, old: &std::sync::Arc<Feature>, model: u32) {
        tracing::info!(
            from = preset_name(old.model),
            to = preset_name(model),
            "DLSS: another model is asked for: its feature is made once the old one has gone"
        );
        *self.lock() = Some((std::sync::Arc::downgrade(old), now_ms()));
    }

    /// Whether it is still held, and has been for less than `most` milliseconds.
    pub(super) fn waits(&self, most: u64) -> bool {
        let mut gone = self.lock();
        let waits = gone.as_ref().is_some_and(|(old, since)| {
            old.strong_count() != 0 && now_ms().saturating_sub(*since) < most
        });
        if !waits {
            *gone = None;
        }
        waits
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<(Weak<Feature>, u64)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: u32 = 11;
    const L: u32 = 12;
    const M: u32 = 13;

    #[test]
    fn a_model_is_taken_once_it_has_stood_and_those_passed_by_are_not() {
        let mut change = None;
        assert!(stays_at(&mut change, K, K, 0));
        // The arrows: L for a moment, then M.
        assert!(stays_at(&mut change, K, L, 1_000));
        assert!(stays_at(&mut change, K, L, 1_000 + STANDS_MS - 1));
        assert!(stays_at(&mut change, K, M, 1_600));
        assert!(stays_at(&mut change, K, M, 1_600 + STANDS_MS - 1));
        assert!(!stays_at(&mut change, K, M, 1_600 + STANDS_MS));
        // Made: nothing waits, and the next change stands from its own start.
        assert!(stays_at(&mut change, M, M, 2_300));
        assert_eq!(change, None);
        assert!(stays_at(&mut change, M, K, 9_000));
        // And back before it was taken: nothing is made.
        assert!(stays_at(&mut change, M, M, 9_100));
        assert!(stays_at(&mut change, M, K, 9_700));
        assert!(!stays_at(&mut change, M, K, 9_700 + STANDS_MS));
    }

    #[test]
    fn a_model_that_cannot_be_made_leaves_the_one_before() {
        assert_eq!(in_place_of(M, NONE, NONE), M);
        assert_eq!(in_place_of(M, NONE, K), M);
        assert_eq!(in_place_of(M, M, K), K, "refused: the last one made");
        assert_eq!(in_place_of(L, M, K), L, "another is tried");
        assert_eq!(
            in_place_of(M, M, NONE),
            M,
            "none was made before: as it is asked"
        );
    }
}
