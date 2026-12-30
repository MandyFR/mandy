//! Neural rendering on an RTX 20, 30 or 40 card and DLSS frame generation above
//! 2x are never on the card together, nor right after one another: both at once
//! lose it (`DXGI_ERROR_DEVICE_HUNG`). The player's choice of more than 2x goes
//! first: the network stops, [`FRAMES`] pass, and only then more than one frame is
//! generated. The other way round the network waits as long after the last such
//! frame. Whoever comes back for a moment (a count that goes down and up again)
//! waits anew.

use std::sync::{Mutex, MutexGuard};

/// Frames between the last of one and the first of the other: more than the card
/// and the generator have under way.
const FRAMES: u64 = 24;

struct Apart {
    /// More than 2x is asked of DLSS.
    asked: bool,
    /// The last frame each had: more than one generated, and the network.
    multi: Option<u64>,
    ran: Option<u64>,
}

static APART: Mutex<Apart> = Mutex::new(Apart { asked: false, multi: None, ran: None });

fn held() -> MutexGuard<'static, Apart> {
    APART.lock().unwrap_or_else(|e| e.into_inner())
}

fn over(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|last| now.saturating_sub(last) > FRAMES)
}

impl Apart {
    fn generated(&mut self, count: u32, dlss: bool, now: u64) -> u32 {
        self.asked = dlss && count > 1;
        if !self.asked {
            return count;
        }
        if !over(self.ran, now) {
            return 1;
        }
        self.multi = Some(now);
        count
    }

    fn runs(&mut self, now: u64) -> bool {
        let runs = !self.asked && over(self.multi, now);
        if runs {
            self.ran = Some(now);
        }
        runs
    }
}

/// How many frames are generated to each of the title's at frame `now`, of the
/// `count` asked for; `dlss`: DLSS makes them.
pub(crate) fn generated(count: u32, dlss: bool, now: u64) -> u32 {
    held().generated(count, dlss, now)
}

/// Whether the network runs at frame `now`; it counts as run then.
pub(super) fn runs(now: u64) -> bool {
    held().runs(now)
}

/// More than 2x is asked for: the network waits for less (for the menu).
pub(super) fn waits() -> bool {
    held().asked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_never_share_a_frame_and_pass_the_turn_after_a_while() {
        let mut a = Apart { asked: false, multi: None, ran: None };
        // The network runs beside 2x.
        assert!(a.runs(100));
        assert_eq!(a.generated(1, true, 100), 1);
        // 4x is asked for: the network stops at once, and 2x stays until it is long gone.
        assert_eq!(a.generated(3, true, 101), 1);
        assert!(!a.runs(101));
        assert_eq!(a.generated(3, true, 100 + FRAMES), 1);
        assert_eq!(a.generated(3, true, 101 + FRAMES), 3);
        assert!(!a.runs(200));
        // Back to 2x: the network waits as long.
        assert_eq!(a.generated(3, true, 200), 3);
        assert_eq!(a.generated(1, true, 201), 1);
        assert!(!a.runs(200 + FRAMES));
        assert!(a.runs(201 + FRAMES));
        // Another maker of frames is none of its concern.
        assert_eq!(a.generated(3, false, 202 + FRAMES), 3);
        assert!(a.runs(203 + FRAMES));
    }
}
