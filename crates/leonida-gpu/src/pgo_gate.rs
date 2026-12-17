//! The instrumented build's profile starts when the game is played
//! (`scripts/build_dist_pgo.ps1`, `--cfg pgo_gen`): the counters go back to
//! zero once, at the second report line in a row with the world drawn and no
//! pipeline waited for, so that the start, the shaders' preparation and the
//! loading weigh nothing in it. Adapted from a GPL-3.0-or-later port (see
//! docs/credits.md).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

struct Gate {
    steady: AtomicU32,
    done: AtomicBool,
}

impl Gate {
    const fn new() -> Self {
        Self { steady: AtomicU32::new(0), done: AtomicBool::new(false) }
    }

    /// True once: 500 draws a frame or more, none dropped, four pipelines
    /// being made at most, two reports in a row.
    fn opens(&self, draws: f64, dropped: f64, making: u64) -> bool {
        if self.done.load(Ordering::Relaxed) {
            return false;
        }
        if draws >= 500.0 && dropped < 1.0 && making <= 4 {
            self.steady.fetch_add(1, Ordering::Relaxed) + 1 >= 2 && !self.done.swap(true, Ordering::SeqCst)
        } else {
            self.steady.store(0, Ordering::Relaxed);
            false
        }
    }
}

#[cfg(pgo_gen)]
pub(crate) fn report(draws: f64, dropped: f64, making: u64) {
    unsafe extern "C" {
        fn __llvm_profile_reset_counters();
    }
    static GATE: Gate = Gate::new();
    if GATE.opens(draws, dropped, making) {
        // SAFETY: provided by the profile runtime that `-Cprofile-generate` links.
        unsafe { __llvm_profile_reset_counters() };
        tracing::info!(draws, "pgo: the game is played, the profile counters start from zero");
    }
}

#[cfg(test)]
mod tests {
    use super::Gate;

    #[test]
    fn it_opens_once_at_the_second_steady_report() {
        let gate = Gate::new();
        assert!(!gate.opens(5000.0, 0.0, 0));
        assert!(!gate.opens(5000.0, 3.0, 0), "draws dropped: from the start again");
        assert!(!gate.opens(5000.0, 0.0, 4));
        assert!(gate.opens(5000.0, 0.0, 0));
        assert!(!gate.opens(5000.0, 0.0, 0), "once");
    }

    #[test]
    fn menus_and_pipelines_being_made_do_not_count() {
        let gate = Gate::new();
        for _ in 0..5 {
            assert!(!gate.opens(11.0, 0.0, 0) && !gate.opens(6000.0, 0.0, 5));
        }
    }
}
