//! The advisor (`perf_alerts`): a word on the picture when something lasts that the player can do something about, the card's memory full, say. What it looks
//! at, when it speaks and its words are the usual engine's ([`crate::classic::advisor`]). A thread of its own looks once a second, while it is on.
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::time::{Duration, Instant};

use crate::classic::advisor::{Advisor, Mode, Seen, mode, set_mode};

const EVERY: Duration = Duration::from_secs(1);
/// Its thread is there.
static LOOKS: AtomicBool = AtomicBool::new(false);

/// 0 off, 1 what lasts and can be helped, 2 what holds the frame rate as well.
pub(crate) fn set(value: Option<f64>) {
    set_mode(Mode::from_setting(value));
    if mode() == Mode::Off || LOOKS.swap(true, AcqRel) {
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("pc-advisor".into()).spawn(looks) {
        LOOKS.store(false, Release);
        tracing::warn!("the advisor has no thread: {e}");
    }
}

fn looks() {
    let mut advisor = Advisor::new();
    let mut last = Instant::now();
    while mode() != Mode::Off {
        std::thread::sleep(EVERY);
        // (The game stood still, or the PC slept.)
        if last.elapsed() > 3 * EVERY {
            advisor.pause();
        }
        last = Instant::now();
        if let Some([head, text]) = advisor.second(&seen(), last).and_then(|lines| <[String; 2]>::try_from(lines).ok()) {
            crate::panels::notice(head, text);
        }
    }
    LOOKS.store(false, Release);
    // (It was turned on again just now.)
    if mode() != Mode::Off {
        set(Some(if mode() == Mode::Auto { 1.0 } else { 2.0 }));
    }
}

fn seen() -> Seen {
    let turned = |[used, room]: [u64; 2]| [room, used];
    let [card, beside] = super::figures::memory().map_or([None; 2], |both| both.map(|of| Some(turned(of))));
    let usual = super::frames::usual();
    let made = super::figures::made([0; 2]);
    Seen {
        fps: (!usual.is_zero()).then(|| 1.0 / usual.as_secs_f32()),
        cap: super::frames::most(),
        busy: super::card_busy(),
        card,
        beside,
        commit_left: super::limit::commit_left(),
        compiling: super::pipelines_waiting(),
        in_the_world: super::frames::world_drawn(),
        rays: made.reconstruction != super::rr::State::Off,
        generated: super::generate::makes(),
        upscaled: made.upscaler.is_some(),
    }
}
