//! The loading screen does not hold up what it is there for.
//!
//! While the title loads, one thread draws the loading screen and goes on with the load in
//! between. Before each picture it asks whether it is time for one, and the title's answer waits:
//! two milliseconds asleep where more than that is left, and all of the rest awake. So the load
//! stands for most of a frame's time at every picture. Ours says at once that it is too early, and
//! the load goes on; the screen has its 60 pictures a second.
//!
//! Only the call of the loading screen's own update is changed (`title+0x4fd1b20`, which nobody
//! gets past while no loading screen is there). (Origin: native/NOTICE.md.)

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// From one picture of the loading screen to the next.
const PICTURE: Duration = Duration::from_micros(16_600);
/// Asleep before it is asked again: the threads that read and unpack want the processor.
const PAUSE: Duration = Duration::from_micros(100);

/// Whether it is too early for a picture that comes `now`, after the one at `last`.
fn early(last: &mut Option<Instant>, now: Instant) -> bool {
    let early = last.is_some_and(|last| now.saturating_duration_since(last) < PICTURE);
    if !early {
        *last = Some(now);
    }
    early
}

/// In place of the call of the title's limiter (`title+0x120530`): 1, there is no picture yet.
pub(crate) extern "win64" fn too_early() -> u8 {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let early = early(
        &mut LAST.lock().unwrap_or_else(|e| e.into_inner()),
        Instant::now(),
    );
    if early {
        std::thread::sleep(PAUSE);
    }
    u8::from(early)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_comes_sixty_times_a_second_and_nothing_waits_for_it() {
        let begin = Instant::now();
        let mut last = None;
        let pictures = (0..10_000)
            .filter(|&n| !early(&mut last, begin + Duration::from_micros(100 * n)))
            .count();
        assert!((59..=61).contains(&pictures), "{pictures} in a second");
        let asked = Instant::now();
        (0..10).for_each(|_| {
            too_early();
        });
        assert!(asked.elapsed() < Duration::from_millis(500));
    }
}
