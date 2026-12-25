//! What each of the title's look cameras gets of the mouse's motion.
//!
//! The motion is a running sum, never set back, and a camera gets what came to it since its own last share: the one
//! asked at every update gets all of it, and two asked in one update (one view goes over into another) get the same,
//! however far apart the title asks. A camera that comes in goes on from where the one before it was.
//!
//! What came while no camera was asked for (a menu, the map) is dropped, so that the view does not jump behind them. A
//! frame that takes long is no such time: see [`lately`].

/// The camera is live while the title asked for it this recently (µs).
const LIVE_US: u64 = 100_000;
/// And up to this long (µs) while the title showed no more than [`SLOW_FRAMES`] frames meanwhile: it asks for its camera
/// once a frame, and at ten frames a second or behind one frame that hung no ask comes within [`LIVE_US`].
const SLOW_US: u64 = 1_000_000;
/// (Two: the frame of the ask itself may be shown after it, and the next before the next ask.)
const SLOW_FRAMES: u64 = 2;

/// Whether a camera asked for `us` and `frames` of the title's frames ago is still asked for: the title is in the world and
/// not behind a menu.
pub(super) fn lately(us: u64, frames: u64) -> bool {
    us < LIVE_US || (us < SLOW_US && frames <= SLOW_FRAMES)
}

/// One look camera, by the address of the block the title fills for it.
#[derive(Clone, Copy, Debug)]
struct Look {
    block: usize,
    /// The update (the title's own clock) it was last asked in.
    update: u32,
    /// The sums it has been given, and those it had been before that share.
    given: [i64; 2],
    before: [i64; 2],
}

/// As many cameras as are followed (the title has two at once); the one asked for longest ago gives its place.
const LOOKS: usize = 4;

#[derive(Debug)]
pub(super) struct Shares {
    /// The last asked first.
    looks: [Option<Look>; LOOKS],
    /// The update of the last ask, and the one before it.
    updates: [u32; 2],
}

impl Shares {
    pub(super) const fn new() -> Self {
        Self { looks: [None; LOOKS], updates: [0; 2] }
    }

    /// The motion for the camera of `block`, asked for in `update`, `sum` being the running sums; none where no camera
    /// was asked for lately (`live`). And whether it is the first asked for in that update.
    pub(super) fn take(&mut self, block: usize, update: u32, sum: [i64; 2], live: bool) -> ([i32; 2], bool) {
        let first = self.updates[0] != update || self.looks[0].is_none();
        if first {
            self.updates = [update, self.updates[0]];
        }
        let own = self.looks.iter().position(|l| l.is_some_and(|l| l.block == block));
        let since = match (own.and_then(|n| self.looks[n]), self.looks[0]) {
            _ if !live => sum,
            // Asked for in the update before or in this one: it goes on.
            (Some(own), _) if self.updates.contains(&own.update) => own.given,
            // It comes in beside another of this update, or in the place of the one of the update before.
            (_, Some(last)) if last.update == update => last.before,
            (_, Some(last)) => last.given,
            (_, None) => sum,
        };
        self.looks[..=own.unwrap_or(LOOKS - 1)].rotate_right(1);
        self.looks[0] = Some(Look { block, update, given: sum, before: since });
        ([0, 1].map(|n| (sum[n] - since[n]).clamp(i32::MIN.into(), i32::MAX.into()) as i32), first)
    }

    /// Nothing that came until now, `sum`, goes to a camera any more.
    pub(super) fn forget(&mut self, sum: [i64; 2]) {
        for look in self.looks.iter_mut().flatten() {
            (look.given, look.before) = (sum, sum);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOOT: usize = 0x1000;
    const CAR: usize = 0x2000;

    #[test]
    fn a_slow_frame_is_no_menu() {
        // Sixty a second, and ten: an ask a frame, one or two shown in between.
        assert!(lately(16_667, 1) && lately(99_999, 9));
        assert!(lately(100_000, 1) && lately(130_000, 2), "ten frames a second and less");
        assert!(lately(700_000, 1), "one frame that hung");
        // A menu: the frames go on and the camera is not asked for. A loading screen, a stop.
        assert!(!lately(100_000, 3) && !lately(500_000, 15));
        assert!(!lately(SLOW_US, 0) && !lately(5_000_000, 1));
    }

    #[test]
    fn a_camera_gets_all_that_came_since_its_last_share() {
        let mut shares = Shares::new();
        assert_eq!(shares.take(FOOT, 1, [500, 500], false), ([0, 0], true), "what came before the first ask");
        assert_eq!(shares.take(FOOT, 2, [510, 497], true), ([10, -3], true));
        assert_eq!(shares.take(FOOT, 3, [510, 497], true), ([0, 0], true));
        assert_eq!(shares.take(FOOT, 4, [530, 497], true), ([20, 0], true));
        // Behind a menu; then one that let the mouse go.
        assert_eq!(shares.take(FOOT, 90, [900, 0], false), ([0, 0], true));
        shares.forget([950, 0]);
        assert_eq!(shares.take(FOOT, 91, [953, 0], true), ([3, 0], true));
    }

    #[test]
    fn two_cameras_of_one_update_get_the_same_and_one_that_comes_in_goes_on() {
        let mut shares = Shares::new();
        shares.take(FOOT, 1, [0, 0], true);
        assert_eq!(shares.take(FOOT, 2, [10, 0], true).0, [10, 0]);
        // Into a car: both for a while. (The mouse moves on between the two asks: that part is the next update's.)
        assert_eq!(shares.take(FOOT, 3, [20, 0], true), ([10, 0], true));
        assert_eq!(shares.take(CAR, 3, [22, 0], true), ([12, 0], false));
        assert_eq!(shares.take(FOOT, 4, [30, 0], true), ([10, 0], true));
        assert_eq!(shares.take(CAR, 4, [32, 0], true), ([10, 0], false));
        // The car's alone, then the other in its place: it goes on from there, with none of the motion twice.
        assert_eq!(shares.take(CAR, 5, [40, 0], true), ([8, 0], true));
        assert_eq!(shares.take(CAR, 6, [50, 0], true), ([10, 0], true));
        assert_eq!(shares.take(CAR, 7, [60, 0], true), ([10, 0], true));
        assert_eq!(shares.take(FOOT, 8, [70, 0], true), ([10, 0], true));
        // More cameras than are followed: the last asked are kept.
        for n in 0..3 * LOOKS {
            let sum = [80 + 10 * n as i64, 0];
            assert_eq!(shares.take(0x9000 + n, 9 + n as u32, sum, true), ([10, 0], true), "{n}");
        }
    }

    /// The title's clock may stand while it asks for its camera.
    #[test]
    fn a_clock_that_stands_loses_nothing() {
        let mut shares = Shares::new();
        shares.take(FOOT, 7, [0, 0], true);
        for n in 1..5 {
            assert_eq!(shares.take(FOOT, 7, [10 * n, 0], true), ([10, 0], false));
        }
    }
}
