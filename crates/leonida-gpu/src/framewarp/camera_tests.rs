//! The predictor's camera tests. Adapted from skuza-oss/vodka
//! (`framewarp/camera_tests.rs`, `926b76cb0`, GPL-3.0-or-later).

use super::tests::test_view;
use super::*;

fn turned(view: &View, yaw: f64, pitch: f64) -> View {
    orbit_view(view, yaw, pitch, 0.0)
}

#[test]
fn the_camera_controls_default_to_a_pure_turn_and_refuse_odd_values() {
    let none = Tuning {
        orbit: 0.0,
        stick_pitch: 0.0,
    };
    assert_eq!(Tuning::parse(None, None), none);
    for odd in ["", "bad", "NaN", "inf", "-inf", "1e999"] {
        assert_eq!(Tuning::parse(Some(odd), Some(odd)), none);
    }
    assert_eq!(
        Tuning::parse(Some(" -0.4 "), Some("2")),
        Tuning {
            orbit: 0.0,
            stick_pitch: 1.0
        }
    );
    assert_eq!(
        Tuning::parse(Some(" 0.25 "), Some("-1")),
        Tuning {
            orbit: 0.25,
            stick_pitch: 0.0
        }
    );
}

const NOW: u64 = 33_000_000;
/// The pose's frame: 10 ms to 30 ms.
const POSE_FRAME_S: f64 = 0.02;

/// The stick integrals of `(rx, ry)` held for `seconds`.
fn held(rx: f32, ry: f32, seconds: f64) -> [i64; 2] {
    let (sx, sy) = stick_curve(rx, ry);
    [
        (sx * seconds * STICK_SCALE).round() as i64,
        (sy * seconds * STICK_SCALE).round() as i64,
    ]
}

/// A level, still view, a calibrated mouse and a stick held at (0.5, 0.5)
/// over the last frame while the camera turned right and down; polls not
/// consumed yet and the held stick say the stick drives the camera.
fn pose(orbit: Option<&str>, pitch: Option<&str>) -> (PoseTracker, View, ConsumedInput) {
    let mut t = PoseTracker::new(Tuning::parse(orbit, pitch));
    let view = test_view([5.0, 2.0, 1.0], 0.0, 0.0);
    let [stick_x, stick_y] = held(0.5, 0.5, POSE_FRAME_S);
    let c = ConsumedInput {
        frame_ns: 30_000_000,
        mouse_ts: 29_000_000,
        stick_ts: 29_000_000,
        stick_x,
        stick_y,
        ..Default::default()
    };
    let prev = ConsumedInput {
        frame_ns: 10_000_000,
        stick_x: 0,
        stick_y: 0,
        ..c
    };
    t.predict(&view, prev, prev.frame_ns, 0, false);
    for _ in 0..24 {
        t.mouse_yaw.measure(10.0, 0.01);
        t.mouse_pitch.measure(10.0, -0.01);
    }
    t.consumed.stick_x = stick_x + 1_000;
    t.consumed.stick_y = stick_y + 500;
    t.stick_last_ts_ns = NOW - 1_000_000;
    t.stick_rx = 0.5;
    t.stick_ry = 0.5;
    t.cam_rate = [0.5, -0.25];
    t.cam_rate_ns = prev.frame_ns;
    t.orbit = Orbit {
        radius: 3.0,
        confidence: 1.0,
    };
    (t, view, c)
}

#[test]
fn pitch_scales_the_stick_pitch_before_smoothing() {
    let predict = |pitch| {
        let (mut t, view, c) = pose(None, pitch);
        t.predict(&view, c, NOW, 0, false)
    };
    let full = predict(Some("1"));
    let half = predict(Some("0.5"));
    let flat = predict(Some("0"));
    assert!(full.trusted && !full.calibrating);
    assert!(
        full.raw[0] > 0.001 && full.raw[1] < -0.0005,
        "{:?}",
        full.raw
    );
    assert_eq!(half.raw[1], full.raw[1] * 0.5);
    assert_eq!(flat.raw, [full.raw[0], 0.0]);
    assert_eq!(
        predict(None).raw,
        flat.raw,
        "a level stick prediction by default"
    );
    assert!(flat.turn[0] > 0.0 && flat.turn[1] == 0.0);
    assert!(full.turn[1] < half.turn[1] && half.turn[1] < 0.0);
}

#[test]
fn a_vertical_stick_alone_with_pitch_off_moves_nothing_and_is_not_calibrating() {
    let (mut t, view, c) = pose(None, Some("0"));
    t.mouse_yaw.reset();
    t.mouse_pitch.reset();
    // The horizontal axis is let go after the snapshot.
    t.consumed.stick_x = c.stick_x;
    t.stick_rx = 0.0;
    let pred = t.predict(&view, c, NOW, 0, false);
    assert!(pred.trusted && !pred.calibrating);
    assert_eq!((pred.raw, pred.turn), ([0.0; 2], [0.0; 2]));
}

#[test]
fn pitch_off_keeps_a_newer_views_pitch_and_the_mouse_first() {
    let (mut t, view, c) = pose(None, Some("0"));
    let next = ConsumedInput {
        frame_ns: NOW - 1_000_000,
        stick_y: c.stick_y + 100,
        ..c
    };
    t.latest = Some((turned(&view, 0.0, 0.001), next));
    let pred = t.predict(&view, c, NOW, 0, false);
    assert!(pred.newer && (pred.raw[1] - 0.001).abs() < 1e-12 && pred.turn[1] > 0.0);

    // A flick, alone or with the stick held, is the same exact turn.
    let mouse = |pitch, mixed: bool| {
        let (mut t, view, c) = pose(None, pitch);
        if !mixed {
            t.stick_last_ts_ns = 0;
            t.consumed = c;
        }
        t.push_mouse(NOW, 10, -10);
        t.predict(&view, c, NOW, 0, false)
    };
    let pure = mouse(Some("1"), false);
    assert!(pure.turn[0] > 0.0 && pure.turn[1] > 0.0 && pure.trusted && !pure.calibrating);
    assert_eq!(mouse(Some("0"), false).turn, pure.turn);
    assert_eq!(mouse(Some("0"), true).turn, pure.turn);
}

#[test]
fn orbit_scales_the_eyes_move_and_leaves_the_turn() {
    let target = |orbit| {
        let (mut t, view, c) = pose(orbit, None);
        let pred = t.predict(&view, c, NOW, 0, false);
        assert_eq!(t.orbit.effective(), 3.0);
        observed_camera_delta(
            &view,
            &orbit_view(&view, pred.turn[0], pred.turn[1], pred.radius),
        )
    };
    let (yaw, pitch, shift) = target(Some("1"));
    assert!(yaw > 0.0 && shift > 0.0 && shift < 0.05);
    assert_eq!(target(Some("0")), (yaw, pitch, 0.0));
    assert_eq!(target(None), (yaw, pitch, 0.0), "a pure turn by default");
    let (half_yaw, half_pitch, half_shift) = target(Some("0.5"));
    assert_eq!((half_yaw, half_pitch), (yaw, pitch));
    assert!((half_shift - shift * 0.5).abs() < 1e-12);
}

// The stick predictor against a simulated title whose stick camera eases.

const FRAME_NS: u64 = 33_000_000;
const POLLS: u64 = 8;
/// From a frame's input to its warp.
const WARP_NS: u64 = 8_000_000;

struct Pan {
    t: PoseTracker,
    view: View,
    now: u64,
    acc: [i64; 2],
    frame_ns: u64,
}

impl Pan {
    fn new() -> Pan {
        Pan::every(FRAME_NS)
    }

    fn every(frame_ns: u64) -> Pan {
        let mut t = PoseTracker::new(Tuning::parse(None, None));
        let view = test_view([0.0, 0.0, 1.5], 0.0, 0.0);
        let now = 100_000_000;
        let c = ConsumedInput {
            first: true,
            frame_ns: now,
            stick_ts: now,
            ..Default::default()
        };
        t.predict(&view, c, now + WARP_NS, 0, false);
        Pan {
            t,
            view,
            now,
            acc: [0; 2],
            frame_ns,
        }
    }

    /// One frame: the stick held at `rx` through it (8 polls), the camera
    /// turning right at `rate` radians a second, then the stick moved to
    /// `live` after the snapshot and the frame warped.
    fn frame_then(&mut self, rx: f32, rate: f64, live: f32) -> Prediction {
        let step = self.frame_ns / POLLS;
        for k in 1..=POLLS {
            let [dx, dy] = held(rx, 0.0, step as f64 * 1e-9);
            self.acc[0] += dx;
            self.acc[1] += dy;
            self.t.stick_last_ts_ns = self.now + k * step;
        }
        self.now += self.frame_ns;
        self.view = turned(&self.view, rate * self.frame_ns as f64 * 1e-9, 0.0);
        let c = ConsumedInput {
            first: true,
            frame_ns: self.now,
            stick_ts: self.now,
            stick_x: self.acc[0],
            stick_y: self.acc[1],
            ..Default::default()
        };
        self.t.consumed = c;
        self.t.stick_rx = live;
        self.t.stick_ry = 0.0;
        if live != rx {
            self.t.stick_last_ts_ns = self.now + WARP_NS / 2;
        }
        self.t.predict(&self.view, c, self.now + WARP_NS, 0, false)
    }

    fn frame(&mut self, rx: f32, rate: f64) -> Prediction {
        self.frame_then(rx, rate, rx)
    }
}

fn deg(d: f64) -> f64 {
    d.to_radians()
}

#[test]
fn steady_stick_pans_stay_trusted_and_lead_by_the_cameras_rate() {
    for (rx, rate) in [(0.3, deg(10.0)), (0.6, deg(30.0)), (1.0, deg(90.0))] {
        let mut pan = Pan::new();
        for n in 0..40 {
            let pred = pan.frame(rx, rate);
            assert!(pred.trusted && !pred.calibrating, "frame {n} at {rate}");
            if n >= 2 {
                assert!(pred.turn[0] > 0.0, "no warp on frame {n} at {rate}");
            }
            if n >= 20 {
                let want = rate * WARP_NS as f64 * 1e-9;
                assert!(
                    (pred.raw[0] - want).abs() < 0.1 * want,
                    "frame {n}: {} vs {want}",
                    pred.raw[0]
                );
                assert_eq!(pred.raw[1], 0.0);
            }
        }
    }
}

#[test]
fn an_eased_stick_ramp_leads_smoothly_without_gaps() {
    let mut pan = Pan::new();
    let top = deg(60.0);
    let mut last = 0.0;
    for n in 0..24 {
        // The title eases its camera in while the stick is already full.
        let t = (f64::from(n) / 12.0).min(1.0);
        let rate = top * t * t * (3.0 - 2.0 * t);
        let pred = pan.frame(0.8, rate);
        assert!(pred.trusted && !pred.calibrating, "frame {n}");
        assert!(
            pred.raw[0] >= last - 1e-12,
            "frame {n}: {} after {last}",
            pred.raw[0]
        );
        if rate > deg(5.0) {
            assert!(pred.turn[0] > 0.0, "frame {n}");
        }
        last = pred.raw[0];
    }
    assert!(last > 0.8 * top * WARP_NS as f64 * 1e-9);
}

#[test]
fn letting_go_or_reversing_the_stick_stops_the_lead_at_once() {
    for live in [0.0, -0.8] {
        let mut pan = Pan::new();
        for _ in 0..20 {
            pan.frame(0.8, deg(60.0));
        }
        let before = pan.frame(0.8, deg(60.0));
        assert!(before.turn[0] > 0.0);
        // The camera still turns on this frame; the stick no longer does.
        let after = pan.frame_then(0.8, deg(60.0), live);
        assert_eq!(after.raw, [0.0; 2], "live {live}");
        assert!(
            after.turn[0].abs() <= 0.12 * before.turn[0] + 1e-12,
            "live {live}: {:?}",
            after.turn
        );
        assert!(after.trusted && !after.calibrating);
    }
    // Let go for a whole frame: the mean is zero.
    let mut pan = Pan::new();
    for _ in 0..20 {
        pan.frame(0.8, deg(60.0));
    }
    assert_eq!(pan.frame(0.0, deg(20.0)).raw, [0.0; 2]);
}

#[test]
fn a_whole_frame_stick_reversal_never_warps_the_old_way() {
    // 60 fps: unguarded smoothing would still lead at +16 deg/s when the
    // stick goes from +60 deg/s to -60.
    let frame = 16_666_667;
    let mut pan = Pan::every(frame);
    for _ in 0..30 {
        pan.frame(0.8, deg(60.0));
    }
    let reversed = pan.frame(-0.8, deg(-60.0));
    assert!(reversed.raw[0] < 0.0, "{:?}", reversed.raw);
    assert!(pan.t.cam_rate[0] < 0.0, "{}", pan.t.cam_rate[0]);

    // The camera's inertia carries +20 then +10 deg/s after the stick
    // reversed, then turns to -30.
    let mut pan = Pan::every(frame);
    for _ in 0..30 {
        pan.frame(0.8, deg(60.0));
    }
    assert_eq!(pan.frame(-0.8, deg(20.0)).raw, [0.0; 2]);
    assert_eq!(pan.frame(-0.8, deg(10.0)).raw, [0.0; 2]);
    assert!(pan.frame(-0.8, deg(-30.0)).raw[0] < 0.0);
}

/// A calibrated mouse panning right a count every 4 ms, consumed at 100 ms.
fn mouse_pan() -> (PoseTracker, View, ConsumedInput) {
    let mut t = PoseTracker::new(Tuning::parse(None, None));
    for _ in 0..40 {
        t.mouse_yaw.measure(10.0, 0.01);
    }
    let v0 = test_view([0.0; 3], 0.0, 0.0);
    for ts in 1..=25u64 {
        t.push_mouse(ts * 4_000_000, ts as i64, 0);
    }
    let prev = ConsumedInput {
        first: true,
        frame_ns: 70_000_000,
        mouse_ts: 70_000_000,
        mouse_x: 17,
        ..Default::default()
    };
    t.predict(&v0, prev, prev.frame_ns, 0, false);
    let c = ConsumedInput {
        frame_ns: 100_000_000,
        mouse_ts: 100_000_000,
        mouse_x: 25,
        ..prev
    };
    // The camera turned by the counts consumed over the frame.
    let view = turned(&v0, 0.001 * 8.0, 0.0);
    t.consumed = c;
    (t, view, c)
}

#[test]
fn a_delayed_mouse_and_a_reset_leave_no_mouse_rate() {
    // A flick wholly inside a 20 ms delay gives no warp, exact or by rate.
    let mut t = PoseTracker::new(Tuning::parse(None, None));
    for _ in 0..40 {
        t.mouse_yaw.measure(10.0, 0.01);
    }
    let v0 = test_view([0.0; 3], 0.0, 0.0);
    let prev = ConsumedInput {
        first: true,
        frame_ns: 70_000_000,
        mouse_ts: 70_000_000,
        ..Default::default()
    };
    t.predict(&v0, prev, prev.frame_ns, 0, false);
    let c = ConsumedInput {
        frame_ns: 100_000_000,
        mouse_ts: 100_000_000,
        ..prev
    };
    t.consumed = c;
    for step in 1..=4u64 {
        t.push_mouse(92_000_000 + step * 3_000_000, (step * 10) as i64, 0);
    }
    assert_eq!(
        t.predict(&v0, c, 106_000_000, 20_000_000, false).raw,
        [0.0; 2]
    );

    let (mut t, _, _) = mouse_pan();
    assert!(t.mouse_rate(104_000_000).is_some());
    t.missed_present();
    assert!(t.mouse_rate(104_000_000).is_none());
}

#[test]
fn stale_stick_reports_and_stale_camera_rates_predict_nothing() {
    let mut pan = Pan::new();
    for _ in 0..20 {
        pan.frame(0.8, deg(60.0));
    }
    let t = &mut pan.t;
    let polled = t.stick_last_ts_ns;
    assert!(t.stick_rate(polled + 49_000_000)[0] > 0.0);
    assert_eq!(t.stick_rate(polled + 50_000_000), [0.0; 2]);
    // A fresh stick report does not revive a camera rate 150 ms old.
    let rated = t.cam_rate_ns;
    t.stick_last_ts_ns = rated + 140_000_000;
    assert!(t.stick_rate(rated + 149_000_000)[0] > 0.0);
    assert_eq!(t.stick_rate(rated + 150_000_000), [0.0; 2]);
    t.stick_last_ts_ns = 0;
    assert_eq!(t.stick_rate(rated + 1), [0.0; 2]);
}

#[test]
fn after_a_missed_present_the_camera_rate_starts_again_from_the_next_frames() {
    let mut pan = Pan::new();
    for _ in 0..20 {
        pan.frame(0.8, deg(60.0));
    }
    assert!(pan.t.cam_rate[0] > deg(50.0));
    pan.t.missed_present();
    assert_eq!(
        (pan.t.cam_rate, pan.t.cam_rate_ns, pan.t.stick_mean),
        ([0.0; 2], 0, [0.0; 2])
    );
    assert_eq!((pan.t.frame_s, pan.t.span), (0.0, 0.0));
    // The first frame after the miss has no camera before it.
    let first = pan.frame(0.8, deg(10.0));
    assert_eq!((first.turn, pan.t.cam_rate), ([0.0; 2], [0.0; 2]));
    // The next takes the measured rate as it is instead of easing from 60.
    pan.frame(0.8, deg(10.0));
    assert!(
        (pan.t.cam_rate[0] - deg(10.0)).abs() < 1e-9,
        "{}",
        pan.t.cam_rate[0]
    );
}

#[test]
fn a_slow_mouse_pan_leads_by_its_rate_and_a_flick_by_its_counts() {
    // Slow: one count since the snapshot; its rate is the lead.
    let (mut t, view, c) = mouse_pan();
    t.push_mouse(104_000_000, 26, 0);
    let slow = t.predict(&view, c, 106_000_000, 0, false);
    let rate = t.mouse_yaw.weighted_scale() * 16.0 / 0.064;
    assert!(slow.trusted && !slow.calibrating);
    assert!(
        (slow.raw[0] - rate * 0.006).abs() < 1e-9,
        "{} vs {}",
        slow.raw[0],
        rate * 0.006
    );

    // A flick: forty counts since the snapshot are the turn itself.
    let (mut t, view, c) = mouse_pan();
    t.push_mouse(104_000_000, 65, 0);
    let flick = t.predict(&view, c, 106_000_000, 0, false);
    let exact = t.mouse_yaw.weighted_scale() * 40.0;
    assert!(
        (flick.raw[0] - exact).abs() < 1e-9,
        "{} vs {exact}",
        flick.raw[0]
    );

    // Stopped: no report for 20 ms, a count left; nothing is predicted.
    let (mut t, view, c) = mouse_pan();
    t.push_mouse(101_000_000, 26, 0);
    assert_eq!(t.predict(&view, c, 121_000_000, 0, false).raw, [0.0; 2]);
}

#[test]
fn an_uncalibrated_mouse_says_calibrating_only_once_it_moved() {
    let mut t = PoseTracker::new(Tuning::parse(None, None));
    let v = test_view([0.0; 3], 0.0, 0.0);
    let c0 = ConsumedInput {
        first: true,
        frame_ns: 10_000_000,
        ..Default::default()
    };
    t.predict(&v, c0, c0.frame_ns, 0, false);
    let idle = t.predict(
        &v,
        ConsumedInput {
            frame_ns: 30_000_000,
            ..c0
        },
        31_000_000,
        0,
        false,
    );
    assert!(!idle.trusted && !idle.calibrating && t.mouse_history_is_empty());
    t.push_mouse(32_000_000, 3, 0);
    let moved = t.predict(
        &v,
        ConsumedInput {
            frame_ns: 50_000_000,
            ..c0
        },
        51_000_000,
        0,
        false,
    );
    assert!(!moved.trusted && moved.calibrating);
}
