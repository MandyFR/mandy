//! What F1's "Measure in the game" (`leonida_hle::settings::tune`) has to know of the frames while it measures: how long
//! each of the title's own took and what it drew, whether a change is in force, and the place on the screen for its two
//! lines. Nothing is counted while nobody measures: a present costs one look at a flag then.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

/// Pipelines the driver compiled in the last two seconds from which on a measure is one of them.
const COMPILES: u64 = 4;

/// The frames since the last look.
struct Frames {
    last: Option<Instant>,
    drawn: u64,
    times: Vec<f32>,
    draws: u64,
}

impl Frames {
    const fn new() -> Frames {
        Frames { last: None, drawn: 0, times: Vec::new(), draws: 0 }
    }

    fn one(&mut self, now: Instant, drawn: u64) {
        let before = std::mem::replace(&mut self.drawn, drawn);
        // (The first only begins the count.)
        if let Some(last) = self.last.replace(now) {
            self.times.push(now.saturating_duration_since(last).as_secs_f32() * 1000.0);
            self.draws += drawn.saturating_sub(before);
        }
    }

    fn take(&mut self) -> (Vec<f32>, u64) {
        (std::mem::take(&mut self.times), std::mem::take(&mut self.draws))
    }
}

static LISTENS: AtomicBool = AtomicBool::new(false);
static FRAMES: Mutex<Frames> = Mutex::new(Frames::new());
/// The lines of the measuring are on the screen: no other notice takes the place.
static SHOWN: AtomicBool = AtomicBool::new(false);

fn frames() -> std::sync::MutexGuard<'static, Frames> {
    FRAMES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title presented a frame; `drawn`: all its draws so far.
pub(crate) fn presented(drawn: u64) {
    if LISTENS.load(Relaxed) {
        frames().one(Instant::now(), drawn);
    }
}

/// Counts the title's frames from now on, or no more.
pub fn listen(on: bool) {
    *frames() = Frames::new();
    LISTENS.store(on, Relaxed);
}

/// What there was since the last look.
pub struct Look {
    /// In ms, and the draws of them all.
    pub frames: Vec<f32>,
    pub draws: u64,
    /// The driver compiles pipelines.
    pub making: bool,
    /// The upscaler or its mode is not yet what is asked for.
    pub changing: bool,
    /// It waits for the next start: the card has no room for it.
    pub refused: bool,
    /// The card's memory in use and its budget, in bytes.
    pub memory: Option<(u64, u64)>,
}

pub fn look() -> Look {
    let (frames, draws) = frames().take();
    let (changing, refused) = crate::dlss::change_waits();
    let memory = crate::host::host_if_initialized().and_then(|h| h.video_memory()).map(|[budget, used, ..]| (used, budget));
    Look { frames, draws, making: crate::pipeline::compiling() >= COMPILES, changing, refused, memory }
}

/// An upscaler of ours answers: its mode is there to be changed.
pub fn upscales() -> bool {
    crate::dlss::on()
}

/// The title's game runs and shows none of its own menus.
pub fn plays() -> bool {
    crate::pipeline::in_play() && leonida_menu::knobs::title_menu() == Some(false)
}

/// The frames a second the title is held to; none where nothing does.
pub fn cap() -> Option<f64> {
    let fps = crate::frame::paced_fps();
    (fps < 1000.0).then_some(fps)
}

/// Puts these lines where the notices are; none: takes them away.
pub fn say(lines: &[&str]) {
    SHOWN.store(!lines.is_empty(), Relaxed);
    crate::low_commit::show(if lines.is_empty() { Vec::new() } else { crate::low_commit::boxed(lines) });
}

pub(crate) fn on_screen() -> bool {
    SHOWN.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_frame_is_from_present_to_present_with_its_draws() {
        let (mut f, t) = (Frames::new(), Instant::now());
        f.one(t, 1000);
        assert_eq!(f.take(), (vec![], 0), "what was drawn before the count is not of it");
        f.one(t + Duration::from_millis(20), 1500);
        f.one(t + Duration::from_millis(50), 2100);
        let (times, draws) = f.take();
        assert!(times.len() == 2 && (times[0] - 20.0).abs() < 0.01 && (times[1] - 30.0).abs() < 0.01, "{times:?}");
        assert_eq!(draws, 1100);
        assert_eq!(f.take(), (vec![], 0));
    }
}
