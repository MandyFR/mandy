//! The gas of a key at the wheel comes and goes over a time the player chooses (F1, Controls), instead of all at once: the usual engine's rule
//! (`crates/leonida-hle`, `gameinput/mouse.rs`). None is chosen by itself: then a key is all of the gas.
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Instant;

/// In milliseconds: to all of it, and back to none.
static RISES: AtomicU32 = AtomicU32::new(0);
static FALLS: AtomicU32 = AtomicU32::new(FALL);
const FALL: u32 = 250;
const MOST: u32 = 5000;

/// The gas of the last frame was one that comes and goes.
static EASES: AtomicBool = AtomicBool::new(false);
static RAMP: Mutex<Ramp> = Mutex::new(Ramp { level: 0.0, last: None });

struct Ramp {
    level: f32,
    last: Option<Instant>,
}

impl Ramp {
    fn step(&mut self, now: Instant, target: f32, rises: u32, falls: u32) -> f32 {
        // (A frame that took long is no reason for a jump.)
        let ms = self.last.replace(now).map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32().min(0.1) * 1000.0);
        self.level = match target > self.level {
            true => (self.level + ms / rises.max(1) as f32).min(target),
            false if falls == 0 => target,
            false => (self.level - ms / falls as f32).max(target),
        };
        self.level
    }
}

/// The two lines of `controls.ini`; what is no such number is the default.
pub(crate) fn follow(lines: &HashMap<String, String>) {
    let time = |line: &str, usual| lines.get(line).and_then(|v| v.trim().parse().ok()).filter(|ms| *ms <= MOST).unwrap_or(usual);
    RISES.store(time("gas_rise_ms", 0), Relaxed);
    FALLS.store(time("gas_fall_ms", FALL), Relaxed);
}

/// The gas for what the keys at the wheel ask for now; nothing: they are not at the wheel.
pub(crate) fn eased(target: Option<f32>) -> f32 {
    let rises = RISES.load(Relaxed);
    let eases = target.is_some() && rises > 0;
    EASES.store(eases, Relaxed);
    if rises == 0 {
        return target.unwrap_or(0.0);
    }
    let mut ramp = crate::lock(&RAMP);
    match target {
        Some(target) => ramp.step(Instant::now(), target, rises, FALLS.load(Relaxed)),
        None => {
            *ramp = Ramp { level: 0.0, last: None };
            0.0
        }
    }
}

/// Whether the keys' gas is one that comes and goes: a pad pressed further then counts.
pub(crate) fn eases() -> bool {
    EASES.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn it_comes_over_its_time_and_a_tap_stays_light() {
        let (mut ramp, begin) = (Ramp { level: 0.0, last: None }, Instant::now());
        let mut at = |ms: u64, target: f32| ramp.step(begin + Duration::from_millis(ms), target, 500, 250);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(near(at(0, 1.0), 0.0) && near(at(50, 1.0), 0.1) && near(at(100, 1.0), 0.2));
        assert!(near(at(125, 0.0), 0.1) && near(at(200, 0.0), 0.0));
        // (A second without a frame counts as a tenth.)
        assert!(near(at(1200, 1.0), 0.2));
        (1..=9).for_each(|n| _ = at(1200 + 50 * n, 1.0));
        assert!(near(at(2000, 1.0), 1.0));
    }
}
