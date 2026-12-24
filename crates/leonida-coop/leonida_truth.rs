// How far another player was drawn from where they truly were: included into `coop.rs`. Written for Leonida.
//
// The log said how far from the last place they gave they are drawn. That is no fault: at 30 m/s one is a metre and a half on
// before the next word is there, and has to be drawn so. What was wrong of it is known a moment later, when they say where
// they were at that very moment: here it is held against where the title had their body then, this PC's physics and all.

/// The pictures kept: over half a second of the quickest PC.
const DRAWN_KEPT: usize = 80;
/// The most said of one player between two lines of the log.
const TRUTHS_KEPT: usize = 700;
/// From one picture to the next no vehicle changes its speed by more than this, in m/s², but in a crash; and by less than
/// this, in m/s, nobody sees it.
const JOLT_MPSS: f32 = 60.0;
const JOLT_SEEN: f32 = 1.5;

/// One place of theirs against what was drawn of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Truth {
    pub(crate) off_m: f32,
    /// How long ago they were where they were drawn, in ms (less than 0: they were drawn ahead), and how far beside their
    /// way that was; of one who goes.
    pub(crate) behind: Option<(f32, f32)>,
}

/// Where a player's body was drawn here, by this PC's clock.
#[derive(Clone, Debug, Default)]
struct DrawnWay {
    was: std::collections::VecDeque<(u32, [f32; 3])>,
    in_vehicle: bool,
    truths: Vec<Truth>,
    jolts: u32,
}

impl DrawnWay {
    /// The title has their body at `pos` now.
    fn is_at(&mut self, now_ms: u32, pos: [f32; 3], in_vehicle: bool) {
        if self.in_vehicle != in_vehicle || self.was.back().is_some_and(|w| dist3(w.1, pos) > ELSEWHERE_M) {
            self.was.clear();
            self.in_vehicle = in_vehicle;
        }
        if self.was.back().is_some_and(|w| w.0 == now_ms) {
            return;
        }
        if self.was.len() >= DRAWN_KEPT {
            self.was.pop_front();
        }
        self.was.push_back((now_ms, pos));
        let n = self.was.len();
        let goes = |i: usize| -> Option<([f32; 3], f32)> {
            let ((a, from), (b, to)) = (self.was[i - 1], self.was[i]);
            let s = b.wrapping_sub(a) as f32 * 0.001;
            (0.004..0.2).contains(&s).then(|| (std::array::from_fn(|c| (to[c] - from[c]) / s), s))
        };
        if n >= 3
            && let (Some((v, _)), Some((is, s))) = (goes(n - 2), goes(n - 1))
        {
            let by = dist3(v, is);
            self.jolts += u32::from(by > JOLT_SEEN && by > JOLT_MPSS * s);
        }
    }

    /// They were at `pos`, and went at `vel`, at `at_ms`.
    fn truly(&mut self, at_ms: u32, pos: [f32; 3], vel: [f32; 3], in_vehicle: bool) {
        if self.in_vehicle != in_vehicle || self.truths.len() >= TRUTHS_KEPT {
            return;
        }
        let after = self.was.iter().position(|w| w.0.wrapping_sub(at_ms) as i32 >= 0);
        let Some(i) = after.filter(|i| *i > 0) else { return };
        let ((a, from), (b, to)) = (self.was[i - 1], self.was[i]);
        let part = at_ms.wrapping_sub(a) as f32 / b.wrapping_sub(a).max(1) as f32;
        let off: [f32; 3] = std::array::from_fn(|c| from[c] + (to[c] - from[c]) * part - pos[c]);
        let speed = dist3(vel, [0.0; 3]);
        let behind = (speed > 3.0).then(|| {
            let along = (0..3).map(|c| off[c] * vel[c]).sum::<f32>() / speed;
            let beside = std::array::from_fn(|c| off[c] - along * vel[c] / speed);
            (-1_000.0 * along / speed, dist3(beside, [0.0; 3]))
        });
        self.truths.push(Truth { off_m: dist3(off, [0.0; 3]), behind });
    }

    /// What was found since this was asked last, for the log.
    fn take(&mut self) -> (Vec<Truth>, u32) {
        (std::mem::take(&mut self.truths), std::mem::take(&mut self.jolts))
    }
}

#[cfg(test)]
mod leonida_truth_tests {
    use super::*;

    #[test]
    fn what_was_drawn_is_held_against_where_they_were_then() {
        let mut way = DrawnWay::default();
        // 20 m/s north, drawn 50 ms behind and 30 cm beside it, and once two metres on at once.
        let true_at = |ms: u32| [100.0, 0.02 * ms as f32, 5.0];
        for ms in (0..1_000u32).step_by(16) {
            let y = 0.02 * (ms as f32 - 50.0) + if ms > 800 { 2.0 } else { 0.0 };
            way.is_at(ms, [100.3, y, 5.0], true);
        }
        for ms in (300..700).step_by(33) {
            way.truly(ms, true_at(ms), [0.0, 20.0, 0.0], true);
        }
        // Not on foot, nor of a moment not drawn yet or not kept any more.
        way.truly(500, true_at(500), [0.0, 20.0, 0.0], false);
        way.truly(2_000, true_at(2_000), [0.0, 20.0, 0.0], true);
        let (truths, jolts) = way.take();
        assert_eq!(truths.len(), 13);
        for t in &truths {
            let (behind_ms, beside_m) = t.behind.unwrap();
            assert!((behind_ms - 50.0).abs() < 0.5 && (beside_m - 0.3).abs() < 0.01, "{t:?}");
            assert!((t.off_m - 1.0f32.hypot(0.3)).abs() < 0.02, "{t:?}");
        }
        assert_eq!(jolts, 2, "there, and as it goes on from there");
        assert_eq!(way.take(), (Vec::new(), 0));
    }
}
