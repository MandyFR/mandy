//! A notice on the picture when frame generation runs on too few real frames a second.
//!
//! The generated frames are computed between two of the title's: the further apart those are, the more of what moves
//! breaks up or leaves copies. Players take 4x or 6x at 20 to 30 real frames a second and see broken edges, and nothing
//! told them why. In plain words, in the player's language: how many real frames there are, how many it takes, and what
//! to do. Once a run, in the turn of the other notices ([`crate::fg_notice`]), `LEONIDA_FG_NOTICE=0` with them.
//!
//! What is low ([`floor`]): under 40 from 3x on, and under 28 at 2x, where one frame in two is real. Measured at 2x with
//! DLSS (docs/frame-generation.md): 0.92 of the road's detail kept at 42.6 real frames a second, 0.45 at 22; nothing
//! between was. 28 and not 30: a 60 Hz screen with vertical sync leaves 2x just under 30.
//!
//! What is not counted either way: a menu, a map, a load, a cutscene, a window without the focus, and seconds with many
//! shaders in the making. A rate held by the cap ([`HELD`]) is a choice and counts as enough: 30 picked in F1 says
//! nothing, 20 under that cap does.

use std::sync::Mutex;

use leonida_core::i18n::{format, text};

use crate::rt_notice::{self, Watch};

/// Seconds of play with too few real frames before it is said. One with enough takes back [`BACK`] of them: a rate that
/// goes up and down around the floor says nothing, one that is low four seconds in five does.
const WAIT: u32 = 45;
const BACK: u32 = 3;
/// Once low, it is so until this many of them are taken back: five good seconds in a row.
const MENDED: u32 = 15;
/// This share of the cap reached, the cap holds the rate.
const HELD: f64 = 0.9;
/// Shaders in the making from which a second says nothing of the settings.
const MANY_SHADERS: u64 = 4;

/// The real frames a second under which `shown` pictures to each of them (2x to 6x) are too many.
fn floor(shown: u32) -> f64 {
    if shown > 2 { 40.0 } else { 28.0 }
}

/// A second as it was.
#[derive(Clone, Copy, Debug)]
struct Second {
    /// Pictures shown to each of the title's frames, as the generator says it (0 or 1: none generated).
    shown: u32,
    /// The title's own frames; none before the first count.
    fps: Option<f32>,
    /// The most of them the caps let through.
    cap: f64,
    /// The player plays, and nothing passing slows the title.
    counts: bool,
}

impl Second {
    fn now() -> Second {
        let shown = crate::overlay::shown_each();
        Second {
            shown,
            fps: crate::overlay::pill::fps_now(),
            cap: cap(crate::frame::paced_fps(), crate::slfg::frame_limit_us(), shown),
            // (The title's own memory is read for it: only while frames are generated.)
            counts: shown > 1
                && crate::pipeline::compiling() < MANY_SHADERS
                && leonida_menu::poll::focused()
                && rt_notice::in_the_world(),
        }
    }
}

/// The real frames a second the player's caps let through: the title's (`paced`), and `LEONIDA_FG_FRAME_CAP`'s of the
/// pictures shown, `limit_us` between two of them (0: none).
fn cap(paced: f64, limit_us: u32, shown: u32) -> f64 {
    match limit_us {
        0 => paced,
        us => paced.min(1e6 / f64::from(us) / f64::from(shown.max(1))),
    }
}

/// Too few real frames: how many, and the pictures shown to each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Few {
    fps: u32,
    shown: u32,
}

struct Low {
    /// The seconds that count against it, [`WAIT`] at most.
    score: u32,
    low: bool,
    /// The frames of the low seconds and how many those were: what is said is never a figure that is enough.
    frames: f64,
    seconds: u32,
}

impl Low {
    const fn new() -> Low {
        Low { score: 0, low: false, frames: 0.0, seconds: 0 }
    }

    fn second(&mut self, s: Second) -> Option<Few> {
        if s.shown < 2 {
            *self = Low::new();
            return None;
        }
        if let Some(fps) = s.fps.map(f64::from).filter(|_| s.counts) {
            if fps < floor(s.shown) && fps < s.cap * HELD {
                self.score = (self.score + 1).min(WAIT);
                self.frames += fps;
                self.seconds += 1;
            } else {
                self.score = self.score.saturating_sub(BACK);
            }
        }
        if self.score == 0 {
            *self = Low::new();
        }
        self.low = self.score >= if self.low { WAIT - MENDED + 1 } else { WAIT };
        self.low.then(|| Few { fps: (self.frames / f64::from(self.seconds.max(1))) as u32, shown: s.shown })
    }
}

/// Once a second, `taken` when another notice has the place. Whether this one is on the screen.
pub(crate) fn second(taken: bool) -> bool {
    static LOW: Mutex<Low> = Mutex::new(Low::new());
    static WATCH: Mutex<Watch> = Mutex::new(Watch::after(1));
    let few = LOW.lock().unwrap_or_else(|e| e.into_inner()).second(Second::now());
    rt_notice::turn(&WATCH, few, taken, |few| {
        tracing::info!(
            real_fps = few.fps,
            shown_each = few.shown,
            "frame generation: the player is told on the screen that the real frame rate is too low for it (LEONIDA_FG_NOTICE=0: never)"
        );
        let waits = matches!(crate::overlay::limit(), Some(crate::overlay::Limit::Processor));
        lines(few, waits, &crate::overlay::advisor::menu_key_name())
    })
}

/// What is said: what is wrong, how to have more real frames, and what fewer generated ones change. `card_waits`: the
/// graphics card has time to spare, so that a lower picture gives next to nothing. `menu`: the settings menu's key.
fn lines(few: Few, card_waits: bool, menu: &str) -> Vec<String> {
    let Few { fps, shown } = few;
    vec![
        format("notice.fg.few", &[&fps]),
        if card_waits { text("notice.fg.card_waits").to_owned() } else { format("notice.fg.lower_picture", &[&menu]) },
        if shown > 2 {
            format("notice.fg.lower_factor", &[&shown, &(shown - 1), &menu])
        } else {
            format("notice.fg.turn_off", &[&menu])
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of play at 6x and `fps` real frames, under a cap of 60.
    fn at(fps: f32) -> Second {
        Second { shown: 6, fps: Some(fps), cap: 60.0, counts: true }
    }

    fn run(low: &mut Low, s: Second, n: u32) -> Vec<Few> {
        (0..n).filter_map(|_| low.second(s)).collect()
    }

    /// Whether `s` for ten minutes is ever told.
    fn told(s: Second) -> bool {
        !run(&mut Low::new(), s, 600).is_empty()
    }

    #[test]
    fn a_low_rate_is_told_after_its_time_and_only_while_it_lasts() {
        let mut low = Low::new();
        assert_eq!(run(&mut low, at(24.6), WAIT - 1), []);
        assert_eq!(run(&mut low, at(24.6), 1), [Few { fps: 24, shown: 6 }]);
        // A good second or two do not end it, five do; and it takes a while to be low again.
        assert_eq!(run(&mut low, at(55.0), 4).len(), 4);
        assert_eq!(run(&mut low, at(55.0), 1), []);
        assert_eq!(run(&mut low, at(24.6), MENDED - 1), []);
        assert_eq!(run(&mut low, at(24.6), 1).len(), 1);
    }

    #[test]
    fn a_rate_around_the_floor_or_a_passing_dip_is_not_told() {
        let mut low = Low::new();
        for _ in 0..200 {
            assert_eq!(run(&mut low, at(38.0), 2), []);
            assert_eq!(run(&mut low, at(42.0), 1), []);
        }
        // Half a minute of heavy traffic, then the road.
        for _ in 0..10 {
            assert_eq!(run(&mut low, at(30.0), 30), []);
            assert_eq!(run(&mut low, at(50.0), 10), []);
        }
        // Low four seconds in five is; and the figure is the low seconds', never one that is enough.
        let mut low = Low::new();
        let said: Vec<_> = (0..500).filter_map(|i| low.second(at(if i % 5 == 0 { 90.0 } else { 39.5 }))).collect();
        assert_eq!(said.first(), Some(&Few { fps: 39, shown: 6 }));
    }

    #[test]
    fn menus_loads_and_cutscenes_count_for_nothing_either_way() {
        let away = Second { counts: false, ..at(8.0) };
        assert!(!told(away));
        // The map every half a minute does not put it off for ever.
        let mut low = Low::new();
        assert_eq!(run(&mut low, at(25.0), 30), []);
        assert_eq!(run(&mut low, away, 600), []);
        assert_eq!(run(&mut low, at(25.0), WAIT - 30).len(), 1);
        // No count yet.
        assert!(!told(Second { fps: None, ..at(0.0) }));
    }

    #[test]
    fn a_rate_the_player_capped_is_a_choice() {
        for cap in [30.0, 40.0] {
            assert!(!told(Second { cap, ..at(cap as f32 - 0.4) }), "{cap}");
            assert!(told(Second { cap, ..at(20.0) }), "20 under a cap of {cap} is no choice");
        }
        // The shown pictures' cap: 120 of them a second, 20 to each of the title's at 6x.
        assert_eq!(cap(60.0, 0, 6), 60.0);
        assert!((cap(60.0, 8_333, 6) - 20.0).abs() < 0.01);
        assert!(!told(Second { cap: cap(60.0, 8_333, 6), ..at(19.8) }));
        assert_eq!(cap(30.0, 8_333, 2), 30.0);
    }

    #[test]
    fn two_times_is_low_later_than_the_higher_factors() {
        assert!(told(Second { shown: 3, ..at(33.0) }) && told(Second { shown: 2, ..at(22.0) }));
        // A 60 Hz screen's half.
        assert!(!told(Second { shown: 2, ..at(29.9) }));
        assert!(!told(at(42.6)));
        // Without frame generation nothing is; and it turned off in between starts over.
        for shown in [0, 1] {
            assert!(!told(Second { shown, ..at(20.0) }));
        }
        let mut low = Low::new();
        assert_eq!(run(&mut low, at(20.0), WAIT).len(), 1);
        assert_eq!(run(&mut low, Second { shown: 0, ..at(20.0) }, 1), []);
        assert_eq!(run(&mut low, at(20.0), WAIT - 1), []);
    }

    #[test]
    fn it_is_put_on_the_screen_once_a_run() {
        let (mut low, mut watch) = (Low::new(), Watch::after(1));
        let shows = (0..3600).filter(|_| {
            let few = low.second(at(22.0));
            watch.second(few, true, false).is_some()
        });
        assert_eq!(shows.count(), 2, "there, and away again");
    }

    #[test]
    fn what_to_do_goes_by_what_holds_the_rate_and_by_the_factor() {
        let six = lines(Few { fps: 24, shown: 6 }, false, "F6");
        assert!(six[0].contains("24") && six[1].contains("F6") && six[2].contains("6x"), "{six:?}");
        let waits = lines(Few { fps: 24, shown: 6 }, true, "F6");
        assert!(waits[1] != six[1] && waits[2] == six[2]);
        let two = lines(Few { fps: 24, shown: 2 }, false, "F6");
        assert!(two[2] != six[2] && two[2].contains("F6"));
        assert!(![six, waits, two].concat().iter().any(|l| l.contains('{')));
    }

    /// Each language has its own words, and they fit beside a 4:3 picture.
    #[test]
    fn every_line_is_there_in_every_language_and_fits() {
        rt_notice::tests::fit(&[
            "notice.fg.few",
            "notice.fg.lower_picture",
            "notice.fg.card_waits",
            "notice.fg.lower_factor",
            "notice.fg.turn_off",
        ]);
    }
}
