//! When the title's reflections go raw and when they go back ([`super`]): what is decided at each
//! frame the title's render thread begins, apart from what it is decided for.
//!
//! The title keeps the size of its reflections from one frame reset to the next, and what it does
//! with them can change at any frame. So two steps: the rays on every pixel at a reset ([`Turns::grid`]),
//! with the title's own filters as before; then, once Ray Reconstruction answers frame after frame,
//! the raw way ([`Turns::live`]). Back the same way: frames that Ray Reconstruction does not clean
//! have the title's filters again at once, and the title its own grid at the next reset.
//!
//! The full grid is of no use before Ray Reconstruction answers, so the reset for it waits for that
//! ([`Now::settled`]); and none is asked of a title that still starts (`crate::playing`). Asked for
//! from the start, the first set-up has the full grid already (`super::from_the_start`), and there is
//! no reset at all.

/// Frames Ray Reconstruction upscales one after another before the reflections go raw.
const SETTLED: u32 = 16;
/// Frames without it one after another before they go back: one or two alone (a cut, a menu that
/// opens) are not worth two changes of what the network averages.
const GONE: u32 = 4;

/// Whether Ray Reconstruction upscales one frame after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Answers {
    row: u32,
    without: u32,
    pub(super) settled: bool,
}

impl Answers {
    pub(super) const NONE: Self = Answers { row: 0, without: 0, settled: false };

    /// The next upscale had it (`yes`) or something in its place.
    pub(super) fn next(&mut self, yes: bool) {
        if yes {
            self.without = 0;
            self.row = (self.row + 1).min(SETTLED);
            self.settled |= self.row == SETTLED;
        } else {
            self.row = 0;
            self.without = (self.without + 1).min(GONE + 1);
            self.settled &= self.without <= GONE;
        }
    }
}

/// What is known as a frame begins.
#[derive(Clone, Copy, Debug)]
pub(super) struct Now {
    /// The player asks for them, and why they cannot be had where they cannot.
    pub(super) asked: bool,
    pub(super) barred: Option<&'static str>,
    /// Ray Reconstruction is wanted and DLSS answers the title.
    pub(super) cleaned: bool,
    /// The programs and the passes are made.
    pub(super) made: bool,
    /// Ray Reconstruction upscales one frame after another.
    pub(super) settled: bool,
}

/// Where the reflections are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Turns {
    /// The title traces every pixel, as of its start or its last reset.
    pub(super) grid: bool,
    pub(super) live: bool,
}

impl Turns {
    pub(super) const TITLES: Self = Turns { grid: false, live: false };

    /// Whether the title should trace every pixel.
    pub(super) fn wants(now: &Now) -> bool {
        now.asked && now.cleaned && now.barred.is_none()
    }

    /// A frame begins: whether the title is to be asked for a reset.
    pub(super) fn frame(&mut self, now: &Now) -> bool {
        let wanted = Self::wants(now);
        self.live = wanted && self.grid && now.made && now.settled;
        wanted != self.grid && (now.settled || !wanted)
    }

    /// Why the frame that begins is not raw; none where it is.
    pub(super) fn why_not(&self, now: &Now) -> Option<&'static str> {
        if self.live {
            None
        } else if !now.asked {
            Some("turned off")
        } else if now.barred.is_some() {
            now.barred
        } else if !now.cleaned {
            Some("Ray Reconstruction does not run")
        } else if !now.settled {
            Some("Ray Reconstruction does not upscale one frame after another (a start, a menu, a film)")
        } else if !self.grid {
            Some("the title has yet to make its reflections' textures again for them")
        } else {
            Some("their programs are not made yet")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Now = Now { asked: true, barred: None, cleaned: true, made: true, settled: true };

    #[test]
    fn a_title_that_shows_no_world_yet_is_asked_for_no_full_grid() {
        let start = Now { settled: false, ..ALL };
        let mut turns = Turns::TITLES;
        for made in [false, true] {
            assert!(!turns.frame(&Now { made, ..start }) && !turns.live);
        }
        assert!(turns.frame(&ALL), "Ray Reconstruction is at its frames");
        // Set up in full before it ran, and not wanted after all: back as soon as it can be.
        for unwanted in [Now { asked: false, ..start }, Now { cleaned: false, ..start }, Now { barred: Some("a reason"), ..start }] {
            assert!(Turns { grid: true, live: false }.frame(&unwanted), "{unwanted:?}");
        }
        // Set up in full before it ran: raw without a reset.
        let mut turns = Turns { grid: true, live: false };
        assert!(!turns.frame(&start) && !turns.live && !turns.frame(&ALL) && turns.live);
    }

    #[test]
    fn they_go_raw_after_a_reset_and_back_at_once() {
        let mut turns = Turns::TITLES;
        assert!(turns.frame(&ALL) && !turns.live, "the title's own grid: a reset first");
        turns.grid = Turns::wants(&ALL);
        assert!(!turns.frame(&ALL) && turns.live && turns.why_not(&ALL).is_none());
        for (now, reset) in [
            (Now { asked: false, ..ALL }, true),
            (Now { cleaned: false, ..ALL }, true),
            (Now { barred: Some("a reason"), ..ALL }, true),
            // (The frames after may have them again: not worth a second of black.)
            (Now { settled: false, ..ALL }, false),
            (Now { made: false, ..ALL }, false),
        ] {
            let mut turns = Turns { grid: true, live: true };
            assert_eq!(turns.frame(&now), reset, "{now:?}");
            assert!(!turns.live && turns.why_not(&now).is_some(), "{now:?}");
        }
    }

    /// Off, or without Ray Reconstruction, nothing is asked of a title that has its own grid.
    #[test]
    fn nothing_is_asked_of_the_title_for_what_nobody_wants() {
        for now in [Now { asked: false, ..ALL }, Now { cleaned: false, ..ALL }, Now { barred: Some("a reason"), ..ALL }] {
            let mut turns = Turns::TITLES;
            assert!(!turns.frame(&now) && turns == Turns::TITLES && !Turns::wants(&now));
        }
    }

    #[test]
    fn a_frame_or_two_without_an_answer_change_nothing() {
        let mut answers = Answers::NONE;
        for _ in 1..SETTLED {
            answers.next(true);
            assert!(!answers.settled);
        }
        answers.next(true);
        assert!(answers.settled);
        for _ in 0..3 {
            for _ in 0..GONE {
                answers.next(false);
                assert!(answers.settled);
            }
            answers.next(true);
        }
        for _ in 0..=GONE {
            answers.next(false);
        }
        assert!(!answers.settled, "a menu, a film: the title's own filters again");
        for _ in 0..100 {
            answers.next(false);
        }
        for _ in 0..SETTLED {
            assert!(!answers.settled);
            answers.next(true);
        }
        assert!(answers.settled);
    }
}
