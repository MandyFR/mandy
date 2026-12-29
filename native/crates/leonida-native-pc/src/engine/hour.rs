//! The hour of the game's day, read where the engine keeps its clock.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Where the clock is (nought: not known).
static CLOCK: AtomicUsize = AtomicUsize::new(0);

/// The part of the engine's clock that is read: the day of the week, the day, the month and the year, then the time.
#[repr(C)]
struct Clock {
    date: [i32; 4],
    hour: i32,
    minute: i32,
}

pub(super) fn install(base: usize) {
    if let Some(weather) = leonida_native_game::hooks::hooks(crate::title::BUILD).and_then(|h| h.weather) {
        CLOCK.store(base + weather.globals.clock, Ordering::Release);
    }
}

/// The hour, 13.5 at half past one in the afternoon; nothing before the game has a time.
pub(crate) fn now() -> Option<f32> {
    let at = CLOCK.load(Ordering::Acquire);
    if at == 0 {
        return None;
    }
    // SAFETY: a global of the program's image, which stays mapped. The game's threads write it: each part is read once, and one that is a moment older than
    // the other is an hour as good.
    let (year, hour, minute) = unsafe {
        let clock = at as *const Clock;
        ((&raw const (*clock).date[3]).read_volatile(), (&raw const (*clock).hour).read_volatile(), (&raw const (*clock).minute).read_volatile())
    };
    of(year, hour, minute)
}

fn of(year: i32, hour: i32, minute: i32) -> Option<f32> {
    ((1970..2600).contains(&year) && (0..24).contains(&hour) && (0..60).contains(&minute)).then(|| hour as f32 + minute as f32 / 60.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_nobody_has_set_has_no_hour() {
        assert_eq!(of(2026, 13, 30), Some(13.5));
        assert_eq!(of(2026, 0, 0), Some(0.0));
        for (year, hour, minute) in [(0, 0, 0), (2026, 24, 0), (2026, -1, 0), (2026, 3, 60)] {
            assert_eq!(of(year, hour, minute), None);
        }
        assert_eq!(std::mem::offset_of!(Clock, hour), 16);
    }
}
