//! A Steam Controller of 2026 turned in the hands while the left trigger is held: the camera turns as far. (Origin:
//! NOTICE.md.)
//!
//! SDL's thread adds up the angles, the camera takes them once a tick (`mouselook.rs`): angles, not a stick's speed, so that no frame rate and no
//! setting of the game's changes them.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

use super::{Api, Gamepad};
use crate::options::{self, ControllerOption};
use crate::vehicle::{Seat, seat};

/// `SDL_SensorType`.
const ACCEL: i32 = 1;
const GYRO: i32 = 2;
/// The left trigger counts as held from a fifth of its way.
const HELD: i16 = 6553;
/// No tick turns the camera further.
const MOST: f32 = 0.25;

static THERE: AtomicBool = AtomicBool::new(false);
static ALLOWED: AtomicBool = AtomicBool::new(false);
static TURNED: Mutex<[f32; 2]> = Mutex::new([0.0; 2]);

/// Whether such a controller is there and is to turn the camera.
pub(crate) fn is_there() -> bool {
    THERE.load(Relaxed)
}

/// Once a frame of the game's: whether its input is the game's. The driver's left trigger brakes and turns nothing.
pub(crate) fn allow(on: bool) {
    let on = on && is_there() && matches!(seat(), Seat::None | Seat::Passenger);
    if ALLOWED.swap(on, Relaxed) && !on {
        take();
    }
}

/// What was turned since the last call: left and up, in radians.
pub(crate) fn take() -> [f32; 2] {
    std::mem::take(&mut *super::lock(&TURNED))
}

/// The turning of one controller.
pub(super) struct Motion {
    /// The sensors were switched on, and which of them are.
    on: bool,
    gyro: bool,
    accel: bool,
    /// Where up is for the controller, of its Y and Z.
    up: [f32; 2],
    smooth: [f32; 2],
    last: Instant,
    aiming: bool,
}

impl Motion {
    pub(super) fn new() -> Self {
        Self { on: false, gyro: false, accel: false, up: [1.0, 0.0], smooth: [0.0; 2], last: Instant::now(), aiming: false }
    }

    /// The sensors on or off, as the row of the menu has it.
    fn switch(&mut self, api: &Api, pad: Gamepad, on: bool) {
        if self.on == on {
            return;
        }
        // SAFETY: SDL's thread, with the pad open.
        let (gyro, accel) = unsafe { ((api.set_sensor)(pad, GYRO, on), (api.set_sensor)(pad, ACCEL, on)) };
        (self.on, self.gyro, self.accel) = (on, on && gyro, on && accel);
        THERE.store(self.gyro, Relaxed);
        if !on {
            tracing::info!("pads: the Steam Controller turns the camera no more");
        } else if gyro {
            tracing::info!(accel, "pads: the Steam Controller turns the camera while the left trigger is held");
        } else {
            tracing::warn!("pads: SDL does not switch the Steam Controller's gyro on: {}", api.error());
        }
    }

    pub(super) fn read(&mut self, api: &Api, pad: Gamepad, left_trigger: i16) {
        let gain = gain();
        self.switch(api, pad, gain != 0.0);
        if self.gyro {
            // (Another one may have gone.)
            THERE.store(true, Relaxed);
        }
        let now = Instant::now();
        let dt = now.duration_since(std::mem::replace(&mut self.last, now)).as_secs_f32();
        let read = |sensor| {
            let mut v = [0.0f32; 3];
            // SAFETY: SDL's thread, with the pad open, and room for the three.
            let ok = unsafe { (api.sensor_data)(pad, sensor, v.as_mut_ptr(), 3) };
            (ok && v.iter().all(|n| n.is_finite())).then_some(v)
        };
        let held = self.gyro && ALLOWED.load(Relaxed) && crate::frame::is_the_games() && left_trigger >= HELD && dt <= 0.05;
        let Some([x, y, z]) = held.then(|| read(GYRO)).flatten() else {
            if std::mem::take(&mut self.aiming) {
                take();
                self.smooth = [0.0; 2];
            }
            return;
        };
        // However far it leans towards the player, a turn to the side is one round what is up.
        if self.accel
            && let Some([_, ay, az]) = read(ACCEL)
            && let len = ay.hypot(az)
            && (4.0..=14.0).contains(&len)
        {
            let blend = if self.aiming { 1.0 - (-dt / 0.08).exp() } else { 1.0 };
            for (axis, value) in self.up.iter_mut().zip([ay, az]) {
                *axis += blend * (value / len - *axis);
            }
        }
        self.aiming = true;
        let by = turn(&mut self.smooth, [y * self.up[0] + z * self.up[1], x], dt, gain);
        for (sum, by) in super::lock(&TURNED).iter_mut().zip(by) {
            *sum = (*sum + by).clamp(-MOST, MOST);
        }
    }
}

impl Drop for Motion {
    fn drop(&mut self) {
        THERE.store(false, Relaxed);
        take();
    }
}

/// Times how far the controller turns; 0, until the player asks for it: the camera stays as it is.
fn gain() -> f32 {
    options::chosen(ControllerOption::GyroAim).unwrap_or(0.0)
}

/// How far `dt` seconds at `speeds` (radians a second) turn: smoothed over 10 ms, nothing below half a degree a second, all of it from 3 on, or a
/// controller that is held still would drift.
fn turn(smooth: &mut [f32; 2], speeds: [f32; 2], dt: f32, gain: f32) -> [f32; 2] {
    let alpha = 1.0 - (-dt / 0.010).exp();
    std::array::from_fn(|i| {
        smooth[i] += alpha * (speeds[i] - smooth[i]);
        smooth[i] * ((smooth[i].abs().to_degrees() - 0.5) / 2.5).clamp(0.0, 1.0) * dt * gain
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_turns_nothing_until_the_player_asks_for_it() {
        assert_eq!(gain(), 0.0);
        assert!(crate::dualsense::number_is("sc_gyro", Some(1.5)));
        assert_eq!(gain(), 1.5);
        assert!(crate::dualsense::number_is("sc_gyro", None));
        assert_eq!(gain(), 0.0);
    }

    #[test]
    fn a_still_hand_turns_nothing() {
        assert_eq!(turn(&mut [0.0; 2], [0.006, -0.006], 0.02, 1.0), [0.0; 2]);
    }

    #[test]
    fn a_turn_is_as_far_at_any_rate_of_readings() {
        for hz in [125, 250, 1000] {
            let mut smooth = [1.0, -0.5];
            let mut all = [0.0; 2];
            for _ in 0..hz {
                let by = turn(&mut smooth, [1.0, -0.5], 1.0 / hz as f32, 1.5);
                (all[0], all[1]) = (all[0] + by[0], all[1] + by[1]);
            }
            assert!((all[0] - 1.5).abs() < 0.001 && (all[1] + 0.75).abs() < 0.001, "{hz}: {all:?}");
        }
    }
}
