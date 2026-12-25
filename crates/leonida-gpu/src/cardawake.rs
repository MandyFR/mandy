//! An NVIDIA card's clocks kept up while the title draws next to nothing
//! (`LEONIDA_CARD_AWAKE`, on by default).
//!
//! In its pause menu, and on the black screen between two scenes, the title
//! draws a handful of things a frame. The driver takes the card's clocks down
//! for it, and needs some tenths of a second to bring them back once the
//! world is drawn again: the first frames behind every such stretch are long.
//! The boost of the driver's low latency mode holds the card at its highest
//! clock whatever the load. It is asked for while the frames are that light
//! and given back once the world has been drawn for [`ENDS`]
//! ([`crate::reflex::lift`]): in play the mode is what the player chose.
//!
//! The card would have rested there, so this has ends: [`MOST`] for one
//! stretch, however long the menu stays open, and at once while a window of
//! another program is in front (a minimised window is never in front) or the
//! PC runs on its battery. It goes with the low latency mode: where that is
//! off, or the card is not NVIDIA's, nothing is asked of anybody.
//!
//! A black screen draws less still, and there the driver lets the core's
//! clock fall in spite of the boost, the memory's not. Work to keep the core
//! awake as well is not given.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// A frame of fewer draws is a light one. In our players' logs, as means of
/// five seconds: 4 to 12 on a loading screen; 372 and 484 in the pause menu
/// with its map, 503 there in a game played together, and 631 in frames as
/// quick as that menu's; 703 and up where the world is emptiest, thousands in
/// a street.
const LIGHT: u64 = 650;
/// So many light frames in a row begin a stretch. One alone is the frame
/// without a picture between two shots of a cutscene.
const BEGINS: u32 = 4;
/// How long the frames have to be heavy again before a stretch is over: by
/// then the world's own load holds the clocks.
const ENDS: Duration = Duration::from_millis(1500);
/// The longest the card is kept awake for one stretch.
const MOST: Duration = Duration::from_secs(180);

/// The stretch of light frames the title is in, if any.
struct Watch {
    /// Light frames in a row.
    light: u32,
    /// When the stretch began, and since when the frames are heavy again.
    began: Option<Instant>,
    heavy: Option<Instant>,
    awake: bool,
}

impl Watch {
    const fn new() -> Self {
        Self { light: 0, began: None, heavy: None, awake: false }
    }

    /// A frame of `draws` was presented at `now`: whether the card is to be
    /// kept awake from here on. `may` ([`may`]) is asked only where it would
    /// be.
    fn frame(&mut self, draws: u64, now: Instant, may: impl FnOnce() -> bool) -> bool {
        if draws < LIGHT {
            self.heavy = None;
            self.light = self.light.saturating_add(1);
            if self.light >= BEGINS {
                self.began.get_or_insert(now);
            }
        } else {
            self.light = 0;
            if now.duration_since(*self.heavy.get_or_insert(now)) >= ENDS {
                self.began = None;
            }
        }
        let within = self.began.is_some_and(|began| now.duration_since(began) < MOST);
        self.awake = within && (self.awake || self.light >= BEGINS) && may();
        self.awake
    }
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_CARD_AWAKE");
        tracing::info!(on, "card clocks: kept up behind the pause menu and on black screens, with Reflex on (LEONIDA_CARD_AWAKE)");
        on
    })
}

/// Whether the card may be kept from its rest: somebody looks at the game,
/// and the PC has a mains supply.
fn may() -> bool {
    in_front() && !power().is_some_and(rests_on)
}

/// `SYSTEM_POWER_STATUS`: the mains (0 without, 1 with, 255 not known), and
/// whether Windows saves the battery (1), among what the battery holds.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Power {
    mains: u8,
    battery: u8,
    percent: u8,
    saving: u8,
    seconds: [u32; 2],
}

/// How the PC is powered; `None` where Windows does not say.
fn power() -> Option<Power> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut Power) -> i32;
    }
    let mut power = Power::default();
    // SAFETY: the structure Windows fills, of its size and layout.
    (unsafe { GetSystemPowerStatus(&mut power) } != 0).then_some(power)
}

/// Whether a PC powered like this leaves the card its rest: on its battery,
/// or told by Windows to save it. A desktop has mains or does not know.
fn rests_on(power: Power) -> bool {
    power.mains == 0 || power.saving == 1
}

/// Whether a window of this process is the one in front.
fn in_front() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut process = 0;
    // SAFETY: plain questions about the foreground window.
    unsafe {
        let window = GetForegroundWindow();
        !window.is_invalid() && GetWindowThreadProcessId(window, Some(&mut process)) != 0 && process == std::process::id()
    }
}

/// The title has presented, a picture or none, `drawn` draws run so far.
pub(crate) fn presented(drawn: u64) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    static WATCH: Mutex<Watch> = Mutex::new(Watch::new());
    let draws = drawn.saturating_sub(LAST.swap(drawn, Relaxed));
    crate::outside::drew(draws);
    crate::reflex::lift(asked(crate::reflex::active(), on, || {
        WATCH.lock().unwrap_or_else(PoisonError::into_inner).frame(draws, Instant::now(), may)
    }));
}

/// Whether the card is to be kept awake: nothing is looked at, and the switch
/// neither read nor said, while the driver has no low latency mode on, as on
/// every card that is not NVIDIA's.
fn asked(active: bool, on: impl FnOnce() -> bool, watch: impl FnOnce() -> bool) -> bool {
    active && on() && watch()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD: u64 = 6000;
    const MENU: u64 = 77;

    /// Frames of `draws` for `ms`, 60 a second, where the card may be kept
    /// awake or not: what the last says.
    fn play(watch: &mut Watch, at: &mut Instant, draws: u64, ms: u64, may: bool) -> bool {
        let end = *at + Duration::from_millis(ms);
        let mut awake = watch.awake;
        while *at < end {
            awake = watch.frame(draws, *at, || may);
            *at += Duration::from_micros(16_667);
        }
        awake
    }

    #[test]
    fn a_menu_keeps_the_card_awake_until_the_world_has_been_drawn_for_a_while() {
        let (mut w, mut at) = (Watch::new(), Instant::now());
        assert!(!play(&mut w, &mut at, WORLD, 5000, true), "nothing in play");
        assert!(play(&mut w, &mut at, MENU, 100, true), "before the clocks have fallen");
        assert!(play(&mut w, &mut at, MENU, 20_000, true));
        assert!(play(&mut w, &mut at, WORLD, 1000, true), "while the world's load takes over");
        assert!(!play(&mut w, &mut at, WORLD, 1000, true));
        assert!(play(&mut w, &mut at, 3, 2000, true), "a black screen later");
    }

    #[test]
    fn a_game_left_in_its_menu_lets_the_card_rest_after_three_minutes() {
        let (mut w, mut at) = (Watch::new(), Instant::now());
        assert!(play(&mut w, &mut at, MENU, 179_000, true));
        assert!(!play(&mut w, &mut at, MENU, 2000, true));
        assert!(!play(&mut w, &mut at, MENU, 600_000, true));
        // Not for another menu a moment later: only once the world was there.
        assert!(!play(&mut w, &mut at, WORLD, 500, true));
        assert!(!play(&mut w, &mut at, MENU, 1000, true));
        assert!(!play(&mut w, &mut at, WORLD, 3000, true));
        assert!(play(&mut w, &mut at, MENU, 1000, true));
    }

    #[test]
    fn never_while_another_window_is_in_front_or_on_battery() {
        let (mut w, mut at) = (Watch::new(), Instant::now());
        assert!(play(&mut w, &mut at, MENU, 1000, true));
        assert!(!w.frame(MENU, at, || false), "the first frame behind Alt+Tab");
        assert!(!play(&mut w, &mut at, MENU, 5000, false));
        assert!(play(&mut w, &mut at, MENU, 100, true), "back in the same menu");
        assert!(!play(&mut w, &mut at, WORLD, 100, false));
        assert!(!play(&mut w, &mut at, WORLD, 100, true), "the world needs no help");
    }

    #[test]
    fn a_frame_without_a_picture_between_two_shots_changes_nothing() {
        let (mut w, mut at) = (Watch::new(), Instant::now());
        for _ in 0..400 {
            assert!(!play(&mut w, &mut at, 9000, 700, true));
            assert!(!play(&mut w, &mut at, 0, 17, true));
        }
        assert!(play(&mut w, &mut at, MENU, 100, true), "nor are the three minutes used up");
    }

    #[test]
    fn a_battery_lets_the_card_rest_and_a_desktop_is_no_battery() {
        let on = |mains, saving| Power { mains, saving, ..Power::default() };
        assert!(rests_on(on(0, 0)), "unplugged");
        assert!(rests_on(on(1, 1)), "saving, though plugged in");
        assert!(!rests_on(on(1, 0)));
        assert!(!rests_on(on(255, 0)), "Windows does not know");
        assert_eq!(size_of::<Power>(), 12);
        assert!(power().is_some());
    }

    /// The heaviest menu and the emptiest street of our logs.
    #[test]
    fn the_pause_menu_with_its_map_is_light_and_an_empty_street_is_not() {
        for (draws, light) in [(503, true), (631, true), (700, false)] {
            let (mut w, mut at) = (Watch::new(), Instant::now());
            assert_eq!(play(&mut w, &mut at, draws, 1000, true), light, "{draws} draws");
        }
    }

    #[test]
    fn nothing_is_read_or_said_without_the_drivers_low_latency_mode() {
        assert!(!asked(false, || panic!("the switch was read"), || panic!("the frame was looked at")));
        assert!(!asked(true, || false, || panic!("the frame was looked at")));
        assert!(asked(true, || true, || true));
        assert!(!asked(true, || true, || false));
    }

    /// Windows is not asked at every frame of the world.
    #[test]
    fn windows_is_asked_only_where_it_decides() {
        let (mut w, at) = (Watch::new(), Instant::now());
        for draws in [WORLD, MENU, MENU, MENU, WORLD] {
            assert!(!w.frame(draws, at, || panic!("asked at {draws} draws")));
        }
    }
}
