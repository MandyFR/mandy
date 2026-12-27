//! When the title may be asked for its frame reset: while its game ticks, and at no other time.
//!
//! The title's frame reset (its request is a byte any thread can raise) runs every callback of a table. One step of
//! its session's start fills that table, and the steps after it make what the callbacks read: the render thread
//! begins frames all along. Asked for a reset in between, one of them takes the number of the rays' instances from a
//! pool that is not there yet, and the game ends (title+0xBFB84C, a read at 0xC). The table stays filled when a
//! session ends, whose pools go.
//!
//! The title's own settings ask for a reset from the tick of its game in play alone, which its state machine enters
//! once the start's steps have all been waited for. So does the layer, for all it takes up at a reset (another
//! upscaler or size, F1's grid of the reflections, the raw ones, the HUD's size, render targets to be made again):
//! [`crate::dlss::raise_reset`] raises the request while the tick has run within [`WITHIN_MS`] and did not leave the
//! game ([`over`]). What wants a reset wants it at every frame until it has it, so nothing is lost: a change made in
//! F1 while the title starts, in its first menu or while it loads is taken up at the first frames of play.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// How long after its last tick the game still counts as ticking: a frame of the slowest play. A longer one only
/// puts the request off to the next.
const WITHIN_MS: u64 = 250;

struct Playing {
    /// The tick is hooked: without it nothing tells, and the request is raised as it is asked for.
    told: AtomicBool,
    /// When the last tick began (host ms, 1 at least); 0: none yet, or it left the game.
    ticked: AtomicU64,
    /// A reset was wanted meanwhile, and it was said.
    held: AtomicBool,
}

static PLAYING: Playing = Playing::new();

impl Playing {
    const fn new() -> Self {
        Self { told: AtomicBool::new(false), ticked: AtomicU64::new(0), held: AtomicBool::new(false) }
    }

    fn may_reset(&self, now: u64) -> bool {
        let last = self.ticked.load(Relaxed);
        !self.told.load(Relaxed) || last != 0 && now.saturating_sub(last) <= WITHIN_MS
    }

    /// A reset is wanted and may not be asked for yet: whether that is to be said.
    fn holds(&self) -> bool {
        !self.held.swap(true, Relaxed)
    }

    /// A reset is asked for: whether it had to wait.
    fn lets_go(&self) -> bool {
        self.held.swap(false, Relaxed)
    }
}

/// The tick of the title's game in play tells ([`ticks`], [`over`]). Before the title runs.
pub fn hooked() {
    PLAYING.told.store(true, Relaxed);
}

/// A tick of the title's game in play begins.
pub fn ticks() {
    PLAYING.ticked.store(crate::host::now_ms().max(1), Relaxed);
}

/// That tick was the last: the title goes on to the end of the session.
pub fn over() {
    PLAYING.ticked.store(0, Relaxed);
}

/// Whether the title's frame reset may be asked for now.
pub(crate) fn may_reset() -> bool {
    PLAYING.may_reset(crate::host::now_ms())
}

/// Whether the title's game runs, as far as is told: not in its start, nor a loading screen.
pub(crate) fn runs() -> bool {
    may_reset()
}

/// A reset is wanted, and the title is not at its game: said once until it is asked for.
pub(crate) fn hold() {
    if PLAYING.holds() {
        tracing::info!("frame reset: a change waits for it while the title starts or loads, and is made once its game runs");
    }
}

/// The reset is asked for.
pub(crate) fn asked() {
    if PLAYING.lets_go() {
        tracing::info!("frame reset: the title's game runs, the change that waited is made now");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The title's start as its render thread sees it: frames for ten seconds, the table of callbacks filled after
    /// two of them, what the callbacks read after nine, the game's first tick then. A change made in F1 at the first
    /// frame: the reset is asked for at a frame that can have it, and once.
    #[test]
    fn a_change_while_the_title_starts_is_made_at_its_first_frames_of_play() {
        let playing = Playing::new();
        playing.told.store(true, Relaxed);
        let (filled, made) = (2_000, 9_000);
        let mut taken_at = None;
        for now in (16..12_000).step_by(16) {
            if now >= made + 1_000 {
                playing.ticked.store(now, Relaxed);
            }
            // (Of an empty table a reset takes nothing up: the change is wanted still.)
            if taken_at.is_none() && playing.may_reset(now) && now >= filled {
                assert!(now >= made, "the game ends at {now} ms: its pools are not there");
                taken_at = Some(now);
            }
        }
        assert_eq!(taken_at, Some(10_000), "kept until the first tick, then made at once");
    }

    #[test]
    fn a_loading_and_a_session_s_end_put_it_off_and_a_slow_frame_does_not() {
        let playing = Playing::new();
        playing.told.store(true, Relaxed);
        assert!(!playing.may_reset(5_000), "no tick yet");
        playing.ticked.store(5_000, Relaxed);
        assert!(playing.may_reset(5_000) && playing.may_reset(5_200), "five frames a second");
        assert!(!playing.may_reset(6_000), "a loading screen, which does not tick");
        playing.ticked.store(7_000, Relaxed);
        assert!(playing.may_reset(7_010));
        // The tick that leaves the game: its pools go from there on.
        playing.ticked.store(0, Relaxed);
        assert!(!playing.may_reset(7_020));
    }

    #[test]
    fn without_the_tick_s_hook_the_request_is_raised_as_it_was() {
        assert!(Playing::new().may_reset(0) && Playing::new().may_reset(60_000));
    }

    #[test]
    fn the_wait_is_said_once_and_its_end_once() {
        let playing = Playing::new();
        assert!(!playing.lets_go(), "nothing waited");
        for _ in 0..2 {
            assert!(playing.holds() && !playing.holds() && !playing.holds());
            assert!(playing.lets_go() && !playing.lets_go());
        }
    }
}
