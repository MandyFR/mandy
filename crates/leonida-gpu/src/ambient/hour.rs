//! The hour of the title's day, read where the title keeps its clock.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Where the clock is (nought: not known).
static CLOCK: AtomicUsize = AtomicUsize::new(0);

/// The part of the title's clock that is read: the day of the week, the day, the month and the year, then the time.
#[repr(C)]
struct Clock {
    date: [i32; 4],
    hour: i32,
    minute: i32,
}

/// The title's clock is at `at`.
///
/// # Safety
/// `at` is the clock of the title's image, which stays mapped for the run.
pub unsafe fn title_clock_at(at: usize) {
    CLOCK.store(at, Ordering::Release);
}

/// The hour, 13.5 at half past one in the afternoon; nothing before the title has a time.
pub(super) fn now() -> Option<f32> {
    let at = CLOCK.load(Ordering::Acquire);
    if at == 0 {
        return None;
    }
    // SAFETY: by [`title_clock_at`]. The title's threads write it: each part is read once, and one that is a moment older
    // than the other is an hour as good.
    let (year, hour, minute) = unsafe {
        let clock = at as *const Clock;
        ((&raw const (*clock).date[3]).read_volatile(), (&raw const (*clock).hour).read_volatile(), (&raw const (*clock).minute).read_volatile())
    };
    of(year, hour, minute)
}

/// For the report of a lost card: the title's time of day (by night other shadows are drawn than by day).
pub(crate) fn said() -> String {
    told(now())
}

fn told(hour: Option<f32>) -> String {
    let minutes = hour.map(|h| (h * 60.0).round() as u32 % (24 * 60));
    minutes.map_or("the game's time of day is not known".to_owned(), |m| format!("it was {:02}:{:02} in the game", m / 60, m % 60))
}

fn of(year: i32, hour: i32, minute: i32) -> Option<f32> {
    ((1970..2600).contains(&year) && (0..24).contains(&hour) && (0..60).contains(&minute)).then(|| hour as f32 + minute as f32 / 60.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_nobody_has_set_has_no_hour() {
        assert_eq!(now(), None, "no title's clock in the tests");
        assert_eq!(of(2026, 13, 30), Some(13.5));
        assert_eq!(of(2026, 0, 0), Some(0.0));
        for (year, hour, minute) in [(0, 0, 0), (2026, 24, 0), (2026, -1, 0), (2026, 3, 60)] {
            assert_eq!(of(year, hour, minute), None);
        }
        assert_eq!(std::mem::offset_of!(Clock, hour), 16);
    }

    #[test]
    fn the_report_of_a_lost_card_has_the_hour_and_the_minute() {
        for (hour, minute, text) in [(23, 5, "23:05"), (0, 0, "00:00"), (13, 59, "13:59"), (7, 20, "07:20")] {
            assert_eq!(told(of(2026, hour, minute)), format!("it was {text} in the game"));
        }
        assert_eq!(told(None), "the game's time of day is not known");
        assert_eq!(said(), told(None), "no title's clock in the tests");
    }
}
