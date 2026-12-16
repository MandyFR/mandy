//! The turn of the camera that arrives after a frame read its input: what
//! Frame Warp turns the frame's picture by at the present.
//!
//! Adapted from skuza-oss/vodka (`framewarp.rs`, `926b76cb0`,
//! GPL-3.0-or-later). In there:
//! - the online axis calibrator and its trust gate come from
//!   `chasmlol/reflex2-framewarp-reshade`;
//! - the camera controls (orbit and stick pitch) come from `tomk134/vodka-fw`
//!   fw4 (`02792df`, GPL-3.0-or-later);
//! - the stick predictor (`cam_rate`, `stick_mean`), the mouse slow-pan
//!   smoother (`mouse_rate`), the timing normalisation (`span`), the slow-turn
//!   fade and the eased calibrator weight come from `tomk134/vodka-fw` Build 21
//!   (`0ede3b2`, GPL-3.0-or-later) by tomk134.
//!
//! Every estimate learnt from the camera is forgotten on a camera cut, a look
//! lock, a menu and a view or seat change. A present without a frame of the
//! title's is only not warped: nothing learnt is forgotten.

use std::collections::VecDeque;

use crate::dlssfg::View;

/// Stick integrals are kept as `deflection * seconds * STICK_SCALE`.
pub(super) const STICK_SCALE: f64 = 1_000_000.0;

/// How the camera is predicted: both parts scale the prediction only, the
/// calibration always learns from the whole observed motion. Both 0 by
/// default: moving the eye around the pivot uncovers a strip beside near
/// objects (the character first) that the warp cannot fill, and a stick
/// pushed sideways is rarely level, so its foretold pitch would push a band
/// without picture onto the top or bottom of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tuning {
    /// `LEONIDA_FRAME_WARP_ORBIT`, 0 to 1.
    pub(super) orbit: f64,
    /// `LEONIDA_FRAME_WARP_PITCH`, 0 to 1.
    pub(super) stick_pitch: f64,
}

impl Tuning {
    /// From the two variables' values: a finite number kept within 0 to 1;
    /// anything else 0.
    pub(super) fn parse(orbit: Option<&str>, stick_pitch: Option<&str>) -> Tuning {
        let part = |v: Option<&str>| {
            v.and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .map_or(0.0, |v| v.clamp(0.0, 1.0))
        };
        Tuning {
            orbit: part(orbit),
            stick_pitch: part(stick_pitch),
        }
    }
}

/// The input a frame was made from: totals of mouse counts and stick
/// integrals, and when each was last taken, read beside the frame's camera.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ConsumedInput {
    pub(super) mouse_ts: u64,
    pub(super) stick_ts: u64,
    /// Radians per mouse count the title used, right and up (a hint for the
    /// calibrator: its sign and size).
    pub(super) scale: [f64; 2],
    /// [`super::generation`] when read: a change between two frames is a cut.
    pub(super) generation: u64,
    pub(super) first: bool,
    pub(super) vehicle: bool,
    pub(super) frame_ns: u64,
    pub(super) mouse_x: i64,
    pub(super) mouse_y: i64,
    pub(super) stick_x: i64,
    pub(super) stick_y: i64,
}

impl ConsumedInput {
    /// Two frames of one continuous camera.
    pub(super) fn compatible(self, other: ConsumedInput) -> bool {
        self.generation == other.generation
            && self.first == other.first
            && self.vehicle == other.vehicle
    }
}

/// A round dead zone and a gentle curve for a stick, `-1..=1` each way.
pub(super) fn stick_curve(rx: f32, ry: f32) -> (f64, f64) {
    const DEAD: f64 = 0.12;
    let (x, y) = (f64::from(rx), f64::from(ry));
    let length = x.hypot(y);
    if !length.is_finite() || length <= DEAD {
        return (0.0, 0.0);
    }
    let along = ((length - DEAD) / (1.0 - DEAD)).min(1.0);
    let shaped = along * (0.45 + 0.55 * along);
    (x * shaped / length, y * shaped / length)
}

const WINDOW: usize = 15;
const MIN_SAMPLES: usize = 8;
const TRUST_MOST: i32 = 24;
const TRUST_ON: i32 = 10;
const TRUST_CUT: i32 = 3;

/// Learns the radians one mouse count turns the camera by, on one axis:
/// the median of the last frames' ratios, trusted once frames keep agreeing
/// with it (from `chasmlol/reflex2-framewarp-reshade`, through VODKA).
#[derive(Clone, Debug)]
pub(crate) struct AxisCalibrator {
    /// Signed: the axis' direction and an inverted look come with it.
    pub(super) per_unit: f64,
    pub(super) known: bool,
    window: [f64; WINDOW],
    count: usize,
    next: usize,
    trust: i32,
    /// The weight the scale is used at, 0 to 1: the trust's smoothstep, eased
    /// so a frame won or lost does not shake the prediction (Build 21).
    pub(super) eased: f64,
    min_delta: f64,
    max_delta: f64,
    min_abs_per_unit: f64,
}

impl AxisCalibrator {
    pub(super) fn new(min_delta: f64, max_delta: f64, min_abs_per_unit: f64) -> AxisCalibrator {
        AxisCalibrator {
            per_unit: 0.0,
            known: false,
            window: [0.0; WINDOW],
            count: 0,
            next: 0,
            trust: 0,
            eased: 0.0,
            min_delta,
            max_delta,
            min_abs_per_unit,
        }
    }

    pub(super) fn mouse() -> AxisCalibrator {
        AxisCalibrator::new(6.0, 4000.0, 2e-5)
    }

    #[cfg(test)]
    pub(super) fn is_trusted(&self) -> bool {
        self.known && self.trust >= TRUST_ON
    }

    #[cfg(test)]
    pub(super) fn trusted_per_unit(&self) -> f64 {
        if self.is_trusted() {
            self.per_unit
        } else {
            0.0
        }
    }

    pub(super) fn reset(&mut self) {
        *self = AxisCalibrator::new(self.min_delta, self.max_delta, self.min_abs_per_unit);
    }

    /// A frame's mouse `delta` counts turned the camera by `angle`; the title
    /// said a count is `scale` radians now and `old` the frame before. A new
    /// scale the title gives (zoom, sensitivity) restarts the calibration
    /// from it, part-trusted.
    pub(super) fn observe_mouse(&mut self, delta: f64, angle: f64, scale: f64, old: f64) {
        let usable = scale.is_finite() && scale.abs() >= self.min_abs_per_unit;
        let changed = !self.known || (scale - old).abs() > 0.04 * old.abs();
        if (delta != 0.0 || self.known) && usable && changed {
            self.reset();
            self.per_unit = scale;
            self.known = true;
            self.trust = 5;
        }
        self.measure(delta, angle);
    }

    /// The scale at its current weight; 0 while unknown.
    pub(super) fn weighted_scale(&self) -> f64 {
        if self.known {
            self.per_unit * self.eased
        } else {
            0.0
        }
    }

    /// One frame: `delta` input units and `angle` radians of camera turn.
    /// The weight then eases toward the trust's smoothstep, by half a step
    /// down and 35% of one up.
    pub(super) fn measure(&mut self, delta: f64, angle: f64) {
        self.judge(delta, angle);
        let w = (f64::from(self.trust) / f64::from(TRUST_ON)).clamp(0.0, 1.0);
        let w = w * w * (3.0 - 2.0 * w);
        let rate = if w < self.eased { 0.5 } else { 0.35 };
        self.eased += (w - self.eased) * rate;
    }

    fn judge(&mut self, delta: f64, angle: f64) {
        if delta.abs() < 1e-9 {
            // The camera turned by itself (a cutscene, auto-centring, a
            // vehicle, smoothing still running out).
            if angle.abs() > 0.01 {
                self.trust = (self.trust - TRUST_CUT).max(0);
            }
            return;
        }
        if self.known {
            let told = self.per_unit * delta;
            // Up to 1.5 counts' worth and a fifth of the turn: frame jitter
            // passes, a wrong sensitivity, a zoom or a lagging camera do not.
            let room = (1.5 * self.per_unit.abs()).min(0.0025) + 0.20 * told.abs();
            self.trust = if (angle - told).abs() <= room {
                (self.trust + 1).min(TRUST_MOST)
            } else {
                (self.trust - TRUST_CUT).max(0)
            };
        }
        if delta.abs() < self.min_delta || delta.abs() > self.max_delta {
            return;
        }
        self.window[self.next] = angle / delta;
        self.next = (self.next + 1) % WINDOW;
        self.count = (self.count + 1).min(WINDOW);
        if self.count < MIN_SAMPLES {
            return;
        }
        let mut sorted = self.window;
        let sorted = &mut sorted[..self.count];
        sorted.sort_by(f64::total_cmp);
        let median = sorted[self.count / 2];
        let agreeing = sorted
            .iter()
            .filter(|v| (**v - median).abs() <= 0.15 * median.abs())
            .count();
        if median.abs() < self.min_abs_per_unit || agreeing * 10 < self.count * 6 {
            return;
        }
        // A smoothed camera lags its input by frames: that transient may not
        // reverse a known mouse axis nor blow it up.
        if self.known && self.min_delta >= 1.0 && !(0.15..=3.0).contains(&(median / self.per_unit))
        {
            return;
        }
        self.per_unit = median;
        self.known = true;
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MouseSample {
    ts_ns: u64,
    x: i64,
    y: i64,
}

/// The pivot a third-person camera orbits around, from its recent motion:
/// position = pivot + radius * back.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Orbit {
    pub(super) radius: f64,
    pub(super) confidence: f64,
}

impl Orbit {
    pub(super) fn observe(&mut self, prev: &View, cur: &View, driven: bool) {
        let back: [f64; 3] = std::array::from_fn(|i| cur.to_world[2][i] - prev.to_world[2][i]);
        let moved: [f64; 3] = std::array::from_fn(|i| cur.to_world[3][i] - prev.to_world[3][i]);
        let turn = dot3(back, back);
        if !driven || turn < 0.003_f64.powi(2) {
            if dot3(moved, moved) > 0.0004 {
                self.confidence *= 0.65;
            }
            return;
        }
        let r = dot3(moved, back) / turn;
        let rest: [f64; 3] = std::array::from_fn(|i| moved[i] - r * back[i]);
        if !(0.45..=6.0).contains(&r) || dot3(rest, rest) > 0.12 * dot3(moved, moved) {
            self.confidence *= 0.55;
        } else if self.confidence < 0.05 {
            self.radius = r;
            self.confidence = 0.1;
        } else if (r - self.radius).abs() > 0.35 * self.radius {
            self.confidence *= 0.5;
        } else {
            self.radius += (r - self.radius) * 0.18;
            self.confidence = (self.confidence + 0.14).min(1.0);
        }
    }

    pub(super) fn effective(&self) -> f64 {
        self.radius * ((self.confidence - 0.25) / 0.75).clamp(0.0, 1.0)
    }
}

/// What [`PoseTracker::predict`] gives the warp.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Prediction {
    /// The frame does not follow the one before it (a cut, a lock, the first
    /// frame, a long one): nothing was predicted.
    pub(super) cut: bool,
    /// The player turned the camera, by the mouse or the stick, around or
    /// after this frame's input: without, there is no turn to add.
    pub(super) driven: bool,
    /// Right and up, radians, as applied.
    pub(super) turn: [f64; 2],
    pub(super) radius: f64,
    pub(super) age_ms: f64,
    pub(super) trusted: bool,
    /// The mouse is in use and its scale not known yet.
    pub(super) calibrating: bool,
    pub(super) observed: [f64; 2],
    pub(super) error: [f64; 2],
    /// Before the limits and smoothing.
    pub(super) raw: [f64; 2],
    pub(super) newer: bool,
}

/// The part of a turn of `speed` radians a second that is applied: none
/// under 1 deg/s, all from 4 deg/s, a smoothstep between. A lead that small
/// cannot be seen, and its unevenness can (Build 21).
pub(super) fn slow_fade(speed: f64) -> f64 {
    let t = ((speed.to_degrees() - 1.0) / 3.0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A knee at three quarters of `limit`, then an approach that never reaches it.
pub(super) fn soft_clamp(x: f64, limit: f64) -> f64 {
    if limit <= 0.0 {
        return 0.0;
    }
    let knee = 0.75 * limit;
    let a = x.abs();
    if a <= knee {
        return x;
    }
    let (over, room) = (a - knee, limit - knee);
    (knee + room * over / (over + room)).copysign(x)
}

/// [`soft_clamp`] on the length of a turn, its direction kept.
pub(super) fn radial_clamp(turn: [f64; 2], limit: f64) -> [f64; 2] {
    let length = turn[0].hypot(turn[1]);
    if !length.is_finite() || length < 1e-10 {
        return [0.0; 2];
    }
    turn.map(|v| v * soft_clamp(length, limit) / length)
}

pub(super) fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit3(v: [f64; 3]) -> [f64; 3] {
    let l = dot3(v, v).sqrt();
    if l > 1e-12 {
        v.map(|x| x / l)
    } else {
        [0.0; 3]
    }
}

/// `v` turned by `angle` radians about the unit axis `k` (Rodrigues).
fn rotate(v: [f64; 3], k: [f64; 3], angle: f64) -> [f64; 3] {
    let (s, c) = angle.sin_cos();
    let kv = cross3(k, v);
    let along = dot3(k, v) * (1.0 - c);
    std::array::from_fn(|i| v[i] * c + kv[i] * s + k[i] * along)
}

/// Row `row` of a camera's camera-to-world matrix.
pub(super) fn axis(v: &View, row: usize) -> [f64; 3] {
    std::array::from_fn(|i| v.to_world[row][i])
}

/// From `prev` to `cur`: the turn right about the world's Z, the change of
/// elevation up, and how far the eye moved.
pub(super) fn observed_camera_delta(prev: &View, cur: &View) -> (f64, f64, f64) {
    let (a, b) = (axis(prev, 2).map(|x| -x), axis(cur, 2).map(|x| -x));
    let yaw = (a[1] * b[0] - a[0] * b[1]).atan2(a[0] * b[0] + a[1] * b[1]);
    let elevation = |f: [f64; 3]| f[2].atan2(f[0].hypot(f[1]));
    let moved: [f64; 3] = std::array::from_fn(|i| cur.to_world[3][i] - prev.to_world[3][i]);
    (yaw, elevation(b) - elevation(a), dot3(moved, moved).sqrt())
}

/// `rendered` turned right by `yaw` and up by `pitch` (radians) about the
/// world's Z, the eye moved round a pivot `radius` behind it (at most 5 cm).
pub(super) fn orbit_view(rendered: &View, yaw: f64, pitch: f64, radius: f64) -> View {
    let up_world = [0.0, 0.0, 1.0];
    let back0 = axis(rendered, 2);
    let right1 = unit3(rotate(axis(rendered, 0), up_world, -yaw));
    let forward1 = unit3(rotate(back0.map(|x| -x), up_world, -yaw));
    let elevation = dot3(forward1, up_world).clamp(-1.0, 1.0).asin();
    let bound = 1.48_f64.max(elevation.abs());
    let lift = (elevation + pitch).clamp(-bound, bound) - elevation;
    let forward = unit3(rotate(forward1, right1, lift));
    let up = unit3(cross3(right1, forward));
    let right = unit3(cross3(forward, up));
    let back = forward.map(|x| -x);
    // The pivot stays where it is; a noisy radius on a fast turn still moves
    // the eye 5 cm at most.
    let shift: [f64; 3] = std::array::from_fn(|i| radius * (back[i] - back0[i]));
    let gain = 0.05 / dot3(shift, shift).sqrt().max(0.05);
    let at: [f64; 3] = std::array::from_fn(|i| rendered.to_world[3][i] + gain * shift[i]);
    View {
        to_world: [
            [right[0], right[1], right[2], 0.0],
            [up[0], up[1], up[2], 0.0],
            [back[0], back[1], back[2], 0.0],
            [at[0], at[1], at[2], 1.0],
        ],
        from_world: [
            [right[0], up[0], back[0], 0.0],
            [right[1], up[1], back[1], 0.0],
            [right[2], up[2], back[2], 0.0],
            [-dot3(at, right), -dot3(at, up), -dot3(at, back), 1.0],
        ],
        ..*rendered
    }
}

/// The input the predictor reads and what it learnt.
pub(crate) struct PoseTracker {
    pub(super) tuning: Tuning,
    /// The totals as last read by the title (the stick's are the live ones).
    pub(super) consumed: ConsumedInput,
    pub(super) live_mouse: (i64, i64),
    pub(super) live_stick: (i64, i64),
    pub(super) correction: [f64; 2],
    pub(super) orbit: Orbit,
    /// A newer camera the render thread validated, with its input.
    pub(super) latest: Option<(View, ConsumedInput)>,
    budget: f64,
    mouse_history: VecDeque<MouseSample>,
    pub(super) stick_last_ts_ns: u64,
    pub(super) stick_rx: f32,
    pub(super) stick_ry: f32,
    pub(super) mouse_yaw: AxisCalibrator,
    pub(super) mouse_pitch: AxisCalibrator,
    /// The title camera's own turn rate (radians a second, right and up),
    /// smoothed the more the slower it turns, and when it was measured: the
    /// stick is predicted from it, since the title eases and accelerates its
    /// stick camera in ways no fixed gain follows (Build 21).
    pub(super) cam_rate: [f64; 2],
    pub(super) cam_rate_ns: u64,
    /// Smoothed seconds between frames (0 before the first).
    pub(super) frame_s: f64,
    /// The stick's mean shaped deflection over the last frame.
    pub(super) stick_mean: [f64; 2],
    /// A stick reversed while the camera still carried the old direction:
    /// that direction's sign, held suppressed until the camera turns or the
    /// stick stops.
    suppressed: [f64; 2],
    /// Smoothed seconds from a frame's input to its warp (0 before the first).
    pub(super) span: f64,
    pub(super) prev_view: Option<View>,
    pub(super) prev_consumed: Option<ConsumedInput>,
}

impl PoseTracker {
    pub(crate) fn new(tuning: Tuning) -> PoseTracker {
        PoseTracker {
            tuning,
            consumed: ConsumedInput::default(),
            live_mouse: (0, 0),
            live_stick: (0, 0),
            correction: [0.0; 2],
            orbit: Orbit::default(),
            latest: None,
            budget: 0.7,
            mouse_history: VecDeque::with_capacity(512),
            stick_last_ts_ns: 0,
            stick_rx: 0.0,
            stick_ry: 0.0,
            mouse_yaw: AxisCalibrator::mouse(),
            mouse_pitch: AxisCalibrator::mouse(),
            cam_rate: [0.0; 2],
            cam_rate_ns: 0,
            frame_s: 0.0,
            stick_mean: [0.0; 2],
            suppressed: [0.0; 2],
            span: 0.0,
            prev_view: None,
            prev_consumed: None,
        }
    }

    pub(super) fn consume_mouse(&mut self, ts: u64) {
        (self.consumed.mouse_x, self.consumed.mouse_y) = self.live_mouse;
        self.consumed.mouse_ts = ts;
    }

    pub(super) fn push_mouse(&mut self, ts_ns: u64, x: i64, y: i64) {
        self.live_mouse = (x, y);
        if self.mouse_history.len() >= 512 {
            self.mouse_history.pop_front();
        }
        self.mouse_history.push_back(MouseSample { ts_ns, x, y });
    }

    #[cfg(test)]
    pub(super) fn mouse_history_is_empty(&self) -> bool {
        self.mouse_history.is_empty()
    }

    /// The mouse totals at `target`, never before those `base` consumed.
    pub(super) fn live_mouse_at(&self, target: u64, base: ConsumedInput) -> (i64, i64) {
        self.mouse_history
            .iter()
            .rev()
            .find(|s| s.ts_ns <= target && s.ts_ns > base.mouse_ts)
            .map_or((base.mouse_x, base.mouse_y), |s| (s.x, s.y))
    }

    /// A stick poll at `ts_ns`: the previous deflection held since the
    /// previous poll (at most 50 ms) is added to the integrals.
    pub(super) fn integrate_stick(&mut self, ts_ns: u64, rx: f32, ry: f32) -> (i64, i64) {
        let prev_ts = std::mem::replace(&mut self.stick_last_ts_ns, ts_ns);
        let (prx, pry) = (
            std::mem::replace(&mut self.stick_rx, rx),
            std::mem::replace(&mut self.stick_ry, ry),
        );
        if prev_ts != 0 && ts_ns > prev_ts {
            let dt = ((ts_ns - prev_ts) as f64 * 1e-9).min(0.05);
            let (sx, sy) = stick_curve(prx, pry);
            self.live_stick.0 += (sx * dt * STICK_SCALE).round() as i64;
            self.live_stick.1 += (sy * dt * STICK_SCALE).round() as i64;
        }
        self.live_stick
    }

    /// Forgets all that was learnt from the camera's recent motion, the
    /// stick rate, frame time and warp timing too, so a stale rate never
    /// leads the next frame.
    pub(super) fn reset_prediction(&mut self) {
        self.orbit = Orbit::default();
        self.correction = [0.0; 2];
        self.cam_rate = [0.0; 2];
        self.cam_rate_ns = 0;
        self.frame_s = 0.0;
        self.stick_mean = [0.0; 2];
        self.suppressed = [0.0; 2];
        self.span = 0.0;
        self.mouse_history.clear();
        self.mouse_yaw.reset();
        self.mouse_pitch.reset();
    }

    /// Everything forgotten, the cameras before too.
    #[cfg(test)]
    pub(super) fn missed_present(&mut self) {
        self.prev_view = None;
        self.prev_consumed = None;
        self.latest = None;
        self.reset_prediction();
    }

    /// The mouse's turn rate (radians a second) from its last reports up to
    /// `cutoff`: over as many as make 16 counts and at least 8 ms, back to
    /// 150 ms, so a slow pan reads as evenly as a fast one. None once the
    /// reports stopped (Build 21).
    pub(super) fn mouse_rate(&self, cutoff: u64) -> Option<[f64; 2]> {
        let mut older = self
            .mouse_history
            .iter()
            .rev()
            .skip_while(|s| s.ts_ns > cutoff);
        let last = older.next()?;
        let gap = cutoff.saturating_sub(last.ts_ns);
        if gap >= 80_000_000 {
            return None;
        }
        let (mut first, mut reports) = (last, 0u64);
        for s in older {
            let span = last.ts_ns.saturating_sub(s.ts_ns);
            if span > 150_000_000 {
                break;
            }
            first = s;
            reports += 1;
            if ((last.x - s.x) as f64).hypot((last.y - s.y) as f64) >= 16.0 && span >= 8_000_000 {
                break;
            }
        }
        let span = last.ts_ns.saturating_sub(first.ts_ns);
        // Stopped: nothing for three report intervals, 12 ms at least.
        if reports == 0 || span < 8_000_000 || gap > (3 * span / reports).max(12_000_000) {
            return None;
        }
        let counts = [(last.x - first.x) as f64, (last.y - first.y) as f64];
        if counts == [0.0; 2] {
            return None;
        }
        let seconds =
            span.max(cutoff.saturating_sub(first.ts_ns).saturating_sub(2_000_000)) as f64 * 1e-9;
        Some([
            self.mouse_yaw.weighted_scale() * counts[0] / seconds,
            self.mouse_pitch.weighted_scale() * counts[1] / seconds,
        ])
    }

    /// The stick's turn rate (radians a second): the camera's last measured
    /// rate, scaled on each axis by how the stick is held now against its
    /// mean over that frame, at most 1.25. An axis released, reversed or
    /// barely held gives none; so do a stick report 50 ms old and a camera
    /// rate 150 ms old.
    pub(super) fn stick_rate(&self, now: u64) -> [f64; 2] {
        if self.stick_last_ts_ns == 0
            || now.saturating_sub(self.stick_last_ts_ns) >= 50_000_000
            || self.cam_rate_ns == 0
            || now.saturating_sub(self.cam_rate_ns) >= 150_000_000
        {
            return [0.0; 2];
        }
        let (sx, sy) = stick_curve(self.stick_rx, self.stick_ry);
        let held = |now: f64, mean: f64| {
            if mean.abs() < 0.02 || now * mean <= 0.0 {
                0.0
            } else {
                (now / mean).min(1.25)
            }
        };
        let rate = [
            self.cam_rate[0] * held(sx, self.stick_mean[0]),
            self.cam_rate[1] * held(sy, self.stick_mean[1]) * self.tuning.stick_pitch,
        ];
        let part = slow_fade(rate[0].hypot(rate[1]));
        rate.map(|r| r * part)
    }

    /// The camera's own turn rate after a frame of `seconds` that turned it
    /// by `seen` radians a second, with the stick's new mean.
    fn follow_camera(&mut self, seen: [f64; 2], seconds: f64, now: u64, stick_mean: [f64; 2]) {
        let fresh = self.cam_rate_ns != 0 && now.saturating_sub(self.cam_rate_ns) < 150_000_000;
        // A slow pan is smoothed over about a quarter second, a fast turn over
        // about a frame: a slow rate's unevenness is all there is to see, a
        // fast turn's start and stop must be followed.
        let speed = seen[0]
            .hypot(seen[1])
            .max(self.cam_rate[0].hypot(self.cam_rate[1]))
            .to_degrees();
        let quick = ((speed - 4.0) / 36.0).clamp(0.0, 1.0);
        let follow = if fresh {
            1.0 - (-seconds / (0.27 - 0.233 * quick)).exp()
        } else {
            1.0
        };
        for i in 0..2 {
            let reversed = self.stick_mean[i] * stick_mean[i] < 0.0;
            if self.suppressed[i] != 0.0 {
                if stick_mean[i].abs() < 0.02 || reversed {
                    self.suppressed[i] = 0.0;
                } else if seen[i] * self.suppressed[i] > 0.0 {
                    // The camera's inertia still turns the old way.
                    self.cam_rate[i] = 0.0;
                    continue;
                } else {
                    self.suppressed[i] = 0.0;
                    self.cam_rate[i] = seen[i];
                    continue;
                }
            }
            if self.cam_rate[i] * seen[i] < 0.0 {
                // The camera reversed: take its new direction at once.
                self.cam_rate[i] = seen[i];
            } else if reversed {
                // The stick reversed, the camera not yet: hold the old
                // direction off until the camera turns.
                let old = if self.cam_rate[i] != 0.0 {
                    self.cam_rate[i]
                } else {
                    seen[i]
                };
                self.suppressed[i] = if old == 0.0 { 0.0 } else { old.signum() };
                self.cam_rate[i] = 0.0;
            } else {
                self.cam_rate[i] += (seen[i] - self.cam_rate[i]) * follow;
            }
        }
        self.cam_rate_ns = now;
        self.stick_mean = stick_mean;
    }

    /// The turn to warp the frame of camera `view` and input `c` by, at
    /// `now`, reading the mouse `delay` ns back; `reset`: the camera is cut.
    pub(crate) fn predict(
        &mut self,
        view: &View,
        c: ConsumedInput,
        now: u64,
        delay: u64,
        reset: bool,
    ) -> Prediction {
        let prev = self.prev_view.zip(self.prev_consumed);
        self.prev_view = Some(*view);
        self.prev_consumed = Some(c);
        let cut = Prediction {
            cut: true,
            ..Default::default()
        };
        let Some((v, p)) = prev else { return cut };
        let (yaw, pitch, jump) = observed_camera_delta(&v, view);
        let dt = c.frame_ns.saturating_sub(p.frame_ns);
        if reset
            || !c.compatible(p)
            || dt == 0
            || dt > 120_000_000
            || yaw.hypot(pitch) > 0.61
            || jump > 6.0
            || (v.fov - view.fov).abs() > 0.12
            || dot3(axis(&v, 1), axis(view, 1)) < 0.9
        {
            self.reset_prediction();
            return cut;
        }
        let mouse = [
            (c.mouse_x - p.mouse_x) as f64,
            (c.mouse_y - p.mouse_y) as f64,
        ];
        let stick = [
            (c.stick_x - p.stick_x) as f64 / STICK_SCALE,
            (c.stick_y - p.stick_y) as f64 / STICK_SCALE,
        ];
        let observed = [yaw, pitch];
        let error = [yaw - self.correction[0], pitch - self.correction[1]];
        if stick == [0.0; 2] {
            self.mouse_yaw
                .observe_mouse(mouse[0], yaw, c.scale[0], p.scale[0]);
            self.mouse_pitch
                .observe_mouse(mouse[1], pitch, c.scale[1], p.scale[1]);
        }
        let seconds = dt as f64 * 1e-9;
        self.frame_s = if self.frame_s == 0.0 {
            seconds
        } else {
            self.frame_s + (seconds - self.frame_s) * 0.1
        };
        let frame_s = self.frame_s.max(1e-4);
        self.follow_camera(
            [yaw / frame_s, pitch / frame_s],
            seconds,
            now,
            [stick[0] / seconds, stick[1] / seconds],
        );
        if !c.first && !c.vehicle {
            self.orbit
                .observe(&v, view, mouse != [0.0; 2] || stick != [0.0; 2]);
        }
        // A newer camera the render thread validated goes first; its input
        // replaces this frame's for what is left.
        let newer = self.latest.filter(|(n, b)| {
            let (x, y, d) = observed_camera_delta(view, n);
            delay == 0
                && b.compatible(c)
                && b.frame_ns > c.frame_ns
                && b.frame_ns <= now
                && b.frame_ns - c.frame_ns < 55_000_000
                && (n.fov - view.fov).abs() < 0.015
                && (b.mouse_x, b.mouse_y, b.stick_x, b.stick_y)
                    != (c.mouse_x, c.mouse_y, c.stick_x, c.stick_y)
                && x.hypot(y) < 0.15
                && d < 0.6
                && dot3(axis(n, 1), axis(view, 1)) > 0.99
        });
        let (base, b) = newer.unwrap_or((*view, c));
        let (lx, ly, _) = observed_camera_delta(view, &base);
        let (mx, my) = if delay == 0 {
            self.live_mouse
        } else {
            self.live_mouse_at(now.saturating_sub(delay), b)
        };
        let remaining = [(mx - b.mouse_x) as f64, (my - b.mouse_y) as f64];
        // Polls not consumed yet and the held stick carried on: whether the
        // stick still drives the camera, not how far.
        let mut pad = [
            (self.consumed.stick_x - b.stick_x) as f64 / STICK_SCALE,
            (self.consumed.stick_y - b.stick_y) as f64 / STICK_SCALE,
        ];
        let since_poll = now.saturating_sub(self.stick_last_ts_ns);
        if self.stick_last_ts_ns != 0 && since_poll < 50_000_000 {
            let (sx, sy) = stick_curve(self.stick_rx, self.stick_ry);
            let held = since_poll.min(35_000_000) as f64 * 1e-9;
            pad[0] += sx * held;
            pad[1] += sy * held;
        }
        let use_mouse = remaining != [0.0; 2]
            || (pad == [0.0; 2]
                && (mouse != [0.0; 2] || (stick == [0.0; 2] && b.mouse_ts >= b.stick_ts)));
        let ts = if use_mouse { b.mouse_ts } else { b.stick_ts };
        // From one frame to the next the warp runs a few milliseconds earlier
        // or later after its input while frames are shown at an even pace:
        // the turn is predicted over the smoothed, even time.
        let consumed = if use_mouse { c.mouse_ts } else { c.stick_ts };
        let span = now.saturating_sub(consumed) as f64 * 1e-9;
        let mut even = 1.0;
        if consumed > 0 && span > 0.002 && span < 0.1 {
            self.span = if self.span == 0.0 {
                span
            } else {
                self.span + (span - self.span) * 0.08
            };
            even = (self.span / span).clamp(0.6, 1.6);
        }
        let mut raw = [lx, ly];
        if ts > 0 && now.saturating_sub(ts) < 100_000_000 {
            let whole = if self.span > 0.0 {
                self.span
            } else {
                span.min(0.1)
            };
            let reach = if span > 0.0 {
                whole * (now.saturating_sub(ts) as f64 * 1e-9 / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let turn = if use_mouse {
                // Many counts are the turn itself; a few are a count more or
                // less from frame to frame, much of a slow pan's step: there
                // the turn is the mouse's rate over the even time.
                let rate = self
                    .mouse_rate(now.saturating_sub(delay))
                    .unwrap_or([0.0; 2]);
                let exact = ((remaining[0].hypot(remaining[1]) - 2.0) / 6.0).clamp(0.0, 1.0);
                let scale = [
                    self.mouse_yaw.weighted_scale(),
                    self.mouse_pitch.weighted_scale(),
                ];
                let turn: [f64; 2] = std::array::from_fn(|i| {
                    exact * scale[i] * remaining[i] * even + (1.0 - exact) * rate[i] * reach
                });
                let part = if reach > 0.0 {
                    slow_fade(turn[0].hypot(turn[1]) / reach)
                } else {
                    1.0
                };
                turn.map(|t| t * part)
            } else if pad != [0.0; 2] {
                self.stick_rate(now).map(|r| r * reach)
            } else {
                [0.0; 2]
            };
            raw = [raw[0] + turn[0], raw[1] + turn[1]];
        }
        // Less reach at longer frames; the correction is smoothed, never the
        // camera the title rendered.
        let response = if c.first {
            0.006
        } else if c.vehicle {
            0.022
        } else {
            0.013
        };
        let alpha = 1.0 - (-seconds / response).exp();
        self.budget += ((0.0167 / seconds).clamp(0.45, 1.0) - self.budget) * 0.2;
        let profile = if c.first {
            1.0
        } else if c.vehicle {
            0.36
        } else {
            0.68
        };
        let zoom = (f64::from(view.fov) / 0.95).clamp(0.45, 1.0);
        let limit = f64::from(super::reach_degrees()).to_radians() * profile * self.budget * zoom;
        let goal = radial_clamp(raw, limit);
        for (correction, goal) in self.correction.iter_mut().zip(goal) {
            let weight = if *correction * goal < 0.0 || goal == 0.0 {
                alpha.max(0.88)
            } else {
                alpha
            };
            *correction += (goal - *correction) * weight;
        }
        let length = self.correction[0].hypot(self.correction[1]);
        if length > limit {
            self.correction = self.correction.map(|x| x * limit / length);
        }
        // The stick needs no calibration; the mouse does until its scale is
        // known and held.
        let trusted = newer.is_some()
            || !use_mouse
            || [&self.mouse_yaw, &self.mouse_pitch]
                .iter()
                .any(|a| a.known && a.eased > 0.05);
        Prediction {
            cut: false,
            driven: newer.is_some()
                || remaining != [0.0; 2]
                || mouse != [0.0; 2]
                || pad != [0.0; 2],
            turn: self.correction,
            radius: self.orbit.effective() * self.tuning.orbit,
            trusted,
            // Only a mouse that ever moved can be calibrating.
            calibrating: !trusted && !self.mouse_history.is_empty(),
            age_ms: if ts == 0 {
                0.0
            } else {
                (now.saturating_sub(ts) as f64 * 1e-6).min(100.0)
            },
            observed,
            error,
            raw,
            newer: newer.is_some(),
        }
    }
}

#[cfg(test)]
#[path = "camera_tests.rs"]
mod camera_tests;

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A camera at `pos` looking down +Y, turned right and up.
    pub(crate) fn test_view(pos: [f64; 3], yaw_right: f64, pitch_up: f64) -> View {
        let base = View {
            to_world: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0, 0.0],
                [pos[0], pos[1], pos[2], 1.0],
            ],
            from_world: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [-pos[0], -pos[2], pos[1], 1.0],
            ],
            to_clip: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.777_777_8, 0.0, 0.0],
                [0.0, 0.0, 0.0001, -1.0],
                [0.0, 0.0, 0.1, 0.0],
            ],
            from_clip: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.5625, 0.0, 0.0],
                [0.0, 0.0, 0.0, 10.0],
                [0.0, 0.0, -1.0, 0.001],
            ],
            near: 0.1,
            far: 1000.0,
            fov: 1.0,
            aspect: 16.0 / 9.0,
        };
        if yaw_right == 0.0 && pitch_up == 0.0 {
            base
        } else {
            orbit_view(&base, yaw_right, pitch_up, 0.0)
        }
    }

    #[test]
    fn slow_turns_fade_out_and_visible_ones_stay() {
        let deg = |d: f64| d.to_radians();
        assert_eq!(slow_fade(0.0), 0.0);
        assert_eq!(slow_fade(deg(1.0)), 0.0);
        assert!((slow_fade(deg(2.5)) - 0.5).abs() < 1e-9);
        assert_eq!(slow_fade(deg(4.0)), 1.0);
        assert_eq!(slow_fade(deg(90.0)), 1.0);
        let mut last = 0.0;
        for d in 0..=50 {
            let f = slow_fade(deg(f64::from(d) * 0.1));
            assert!(f >= last);
            last = f;
        }
    }

    #[test]
    fn the_calibrator_learns_a_scale_and_its_weight_eases_both_ways() {
        let mut cal = AxisCalibrator::mouse();
        assert!(!cal.is_trusted());
        let scale = 0.001;
        let mut last = 0.0;
        for _ in 0..40 {
            cal.measure(20.0, 20.0 * scale);
            let w = cal.weighted_scale() / scale;
            assert!(
                w >= last - 1e-12 && w - last <= 0.35 + 1e-9,
                "{last} -> {w}"
            );
            last = w;
        }
        assert!(cal.is_trusted() && last > 0.99);
        assert!((cal.trusted_per_unit() - scale).abs() < 1e-9);
        let mut fell = false;
        for _ in 0..24 {
            cal.measure(20.0, -20.0 * scale);
            let w = cal.weighted_scale() / scale;
            assert!(w >= 0.5 * last - 1e-12, "{last} -> {w}");
            fell |= w < last;
            last = w;
        }
        assert!(fell && last < 0.01 && !cal.is_trusted());
        cal.reset();
        assert_eq!(cal.eased, 0.0);
    }

    #[test]
    fn a_new_scale_from_the_title_restarts_the_calibration_part_trusted() {
        let mut a = AxisCalibrator::mouse();
        a.observe_mouse(10.0, 0.01, 0.001, 0.0);
        assert!(a.weighted_scale() > 0.0 && a.weighted_scale() < 0.001);
        a.observe_mouse(10.0, -0.005, -0.0005, 0.001);
        assert!(a.weighted_scale() < 0.0 && a.weighted_scale() > -0.0005);
    }

    #[test]
    fn a_turned_view_reads_back_as_the_same_turn_even_at_steep_pitch() {
        let v0 = test_view([10.0, 20.0, 1.8], 0.0, 0.0);
        let (yaw, pitch, moved) = observed_camera_delta(&v0, &orbit_view(&v0, 0.03, 0.015, 0.0));
        assert!((yaw - 0.03).abs() < 1e-5 && (pitch - 0.015).abs() < 1e-5 && moved < 1e-9);
        let v = test_view([0.0; 3], 3.13, -1.16);
        let (yaw, pitch, _) = observed_camera_delta(&v, &orbit_view(&v, 0.04, -0.01, 0.0));
        assert!((yaw - 0.04).abs() < 1e-8 && (pitch + 0.01).abs() < 1e-8);
    }

    #[test]
    fn a_diagonal_turn_is_clamped_by_its_length() {
        let limit = 1.9_f64.to_radians();
        let [x, y] = radial_clamp([0.2, -0.1], limit);
        assert!(x.hypot(y) < limit && x.hypot(y) > 0.95 * limit);
        assert!((x + 2.0 * y).abs() < 1e-10);
        assert_eq!(radial_clamp([f64::NAN, 0.0], limit), [0.0; 2]);
        assert!((soft_clamp(0.01, limit) - 0.01).abs() < 1e-9);
        assert!(soft_clamp(0.5, limit) < limit && soft_clamp(-0.5, limit) > -limit);
    }

    #[test]
    fn the_orbit_keeps_its_pivot_and_drops_unrelated_moves() {
        let mut v = test_view([15.0, 10.0, 2.0], 0.0, 0.0);
        let mut orbit = Orbit::default();
        for _ in 0..12 {
            let next = orbit_view(&v, 0.01, 0.003, 3.0);
            for i in 0..3 {
                let pivot = |v: &View| v.to_world[3][i] - 3.0 * v.to_world[2][i];
                assert!((pivot(&v) - pivot(&next)).abs() < 1e-9);
                assert!(
                    (dot3(axis(&next, 3), axis(&next, i)) + next.from_world[3][i]).abs() < 1e-9
                );
            }
            orbit.observe(&v, &next, true);
            v = next;
        }
        assert!((orbit.effective() - 3.0).abs() < 1e-8);
        let mut bad = orbit_view(&v, 0.01, 0.0, 0.0);
        bad.to_world[3][2] += 0.5;
        for _ in 0..3 {
            orbit.observe(&v, &bad, true);
        }
        assert_eq!(orbit.effective(), 0.0);
        assert!(observed_camera_delta(&v, &orbit_view(&v, 0.2, 0.1, 5.5)).2 <= 0.050001);
    }

    #[test]
    fn delayed_input_never_goes_back_past_what_was_consumed() {
        let mut t = PoseTracker::new(Tuning::parse(None, None));
        t.push_mouse(10, 3, 5);
        t.consume_mouse(11);
        let base = t.consumed;
        t.push_mouse(12, 10, 20);
        t.push_mouse(13, 20, 30);
        assert_eq!(t.live_mouse_at(5, base), (3, 5));
        assert_eq!(t.live_mouse_at(12, base), (10, 20));
        assert_eq!(t.live_mouse_at(14, base), (20, 30));
    }

    #[test]
    fn a_missed_present_forgets_everything_learnt() {
        let mut t = PoseTracker::new(Tuning::parse(None, None));
        let v = test_view([0.0; 3], 0.0, 0.0);
        let c = ConsumedInput {
            first: true,
            frame_ns: 10_000_000,
            ..Default::default()
        };
        t.predict(&v, c, c.frame_ns, 0, false);
        t.correction = [0.01, -0.02];
        t.latest = Some((v, c));
        t.cam_rate = [0.4, -0.1];
        t.cam_rate_ns = c.frame_ns;
        t.stick_mean = [0.5, 0.2];
        t.frame_s = 0.02;
        t.span = 0.008;
        t.missed_present();
        assert!(t.prev_view.is_none() && t.prev_consumed.is_none() && t.latest.is_none());
        assert_eq!(
            (t.correction, t.cam_rate, t.cam_rate_ns),
            ([0.0; 2], [0.0; 2], 0)
        );
        assert_eq!((t.stick_mean, t.frame_s, t.span), ([0.0; 2], 0.0, 0.0));
        let c2 = ConsumedInput {
            frame_ns: 30_000_000,
            mouse_x: 10,
            ..c
        };
        let p = t.predict(&orbit_view(&v, 0.01, 0.0, 0.0), c2, c2.frame_ns, 0, false);
        assert_eq!((p.observed, p.turn), ([0.0; 2], [0.0; 2]));
    }

    #[test]
    fn a_newer_view_leads_once_and_a_cut_clears_the_prediction() {
        let mut t = PoseTracker::new(Tuning::parse(None, None));
        let v = test_view([0.0; 3], 0.0, 0.0);
        let c = ConsumedInput {
            first: true,
            frame_ns: 10_000_000,
            mouse_ts: 9_000_000,
            scale: [0.001, -0.001],
            ..Default::default()
        };
        t.predict(&v, c, c.frame_ns, 0, false);
        let c2 = ConsumedInput {
            frame_ns: 30_000_000,
            mouse_ts: 29_000_000,
            mouse_x: 10,
            ..c
        };
        let c3 = ConsumedInput {
            frame_ns: 50_000_000,
            mouse_ts: 49_000_000,
            mouse_x: 20,
            ..c
        };
        t.latest = Some((orbit_view(&v, 0.02, 0.0, 0.0), c3));
        t.push_mouse(48_000_000, 20, 0);
        let pred = t.predict(&orbit_view(&v, 0.01, 0.0, 0.0), c2, 51_000_000, 0, false);
        assert!(pred.newer && (pred.raw[0] - 0.01).abs() < 1e-8);
        assert!(pred.turn[0] > 0.0 && pred.radius == 0.0);
        assert_eq!(t.predict(&v, c3, 52_000_000, 0, true).turn, [0.0; 2]);
    }
}
