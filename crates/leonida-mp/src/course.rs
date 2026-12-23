//! Where another player is **now**, from the places they gave a moment ago. Written for Leonida.
//!
//! The engine drew the others late on purpose, far enough behind for two of their places to be known around the moment
//! shown: 60 to 180 ms, and the way there besides. At 30 m/s that is a car four metres behind the one its driver has, and
//! two players who drive side by side each saw the other behind. Here the last place known is carried on to this very
//! moment, with its speed and with how that speed has been changing; what the next place proves wrong is not put right at
//! once but fades within a few frames. Only what would have to be foreseen too far is still shown late, and no more than
//! that ([`Reach::ahead_ms`]).
//!
//! Every place has the time its player's PC had when it was taken, turned into this PC's time by [`PeerClock`]: how long
//! the packet took, and that the one before took longer, does not move anybody.

use crate::math_core::{
    Quat, shortest_angle_delta_deg, vec3_add, vec3_len, vec3_scale, vec3_sub, wrap_angle_deg,
};
use crate::sync_math::{EvaluatedPose, PoseSnapshot, hermite_or_lerp_pos};

/// `a - b`, for clocks that begin again after 49 days.
#[inline]
fn since(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// What is left of a whole after `t`, when it goes to a third (1/e) in `over`.
fn fades(t: f32, over: f32) -> f32 {
    let x = (t / over.max(1.0)).clamp(0.0, 20.0);
    // e^-x: by halves, then its first terms.
    let mut h = x;
    let mut halvings = 0;
    while h > 0.25 {
        h *= 0.5;
        halvings += 1;
    }
    let mut left = 1.0 - h + h * h / 2.0 - h * h * h / 6.0 + h * h * h * h / 24.0;
    for _ in 0..halvings {
        left *= left;
    }
    left
}

/// How a kind of movement is foreseen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// The longest a place is carried on past the last one known, while packets come as they do: who is further away
    /// than that is shown late by the rest.
    pub ahead_ms: f32,
    /// The strongest change of speed believed, in m/s².
    pub pull: f32,
    /// What was foreseen wrong is down to a third after this.
    pub fade_ms: f32,
    /// Farther than this from where it is shown is a jump: there at once.
    pub jump_m: f32,
}

/// Somebody on foot stops and turns on the spot: what is foreseen too far slides.
pub const ON_FOOT: Reach = Reach {
    ahead_ms: 120.0,
    pull: 16.0,
    fade_ms: 80.0,
    jump_m: 6.0,
};
/// A vehicle changes its way slowly, and covers a lot of it.
pub const IN_VEHICLE: Reach = Reach {
    ahead_ms: 260.0,
    pull: 14.0,
    fade_ms: 130.0,
    jump_m: 12.0,
};

/// The places kept: half a second of a PC at 30 frames a second.
const KNOWN: usize = 16;
/// The most a player is shown late.
const LATE_MOST_MS: f32 = 350.0;
/// Past the time a packet was due, a player is believed to go on this much longer, and then to slow down over this.
const OVERDUE_MS: f32 = 40.0;
const SLOWS_MS: f32 = 80.0;
/// How far back the speed is looked at to see how it changes, in ms.
const PULL_OVER_MS: (i32, i32) = (45, 260);
/// How long a line that was slow is not trusted: so many spans of so many ms.
const TOOK_SPANS: usize = 4;
const TOOK_SPAN_MS: i32 = 700;
/// A speed that changes by more than this, in m/s, from one place to the next is a crash or a rescue, not a pull.
const CRASH_MPS: f32 = 9.0;

/// What a look at a player finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    /// Where to draw them. `extrapolated_ms`: how long the next packet has been overdue.
    pub pose: EvaluatedPose,
    /// The speed to add to theirs to be there at the next look too, while what was wrong fades.
    pub mends: [f32; 3],
}

/// The way of one player, or of their vehicle.
#[derive(Clone, Debug)]
pub struct Course {
    known: [PoseSnapshot; KNOWN],
    len: usize,
    /// How the speed of the last place has been changing, in m/s².
    pull: [f32; 3],
    /// What is shown less what is right, and still fades: metres, and degrees of heading, pitch and roll.
    off: [f32; 3],
    /// The part of it the last look left.
    left: f32,
    turned: [f32; 3],
    /// The moment of theirs shown last, and when that was.
    shown: Option<(u32, u32)>,
    /// How long their packets took at the most, in this span of time and each of those before it, and when it began.
    took_ms: [f32; TOOK_SPANS],
    span_ms: u32,
    /// How far apart their places are.
    every_ms: f32,
    /// How late they are shown.
    late_ms: f32,
    jumps: u32,
}

impl Default for Course {
    fn default() -> Self {
        Self::new()
    }
}

impl Course {
    pub const fn new() -> Self {
        const NOWHERE: PoseSnapshot = PoseSnapshot {
            stamp_ms: 0,
            pos: [0.0; 3],
            vel: [0.0; 3],
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            yaw_rate_deg_s: 0.0,
        };
        Self {
            known: [NOWHERE; KNOWN],
            len: 0,
            pull: [0.0; 3],
            off: [0.0; 3],
            left: 1.0,
            turned: [0.0; 3],
            shown: None,
            took_ms: [0.0; TOOK_SPANS],
            span_ms: 0,
            every_ms: 33.3,
            late_ms: 0.0,
            jumps: 0,
        }
    }

    /// Nothing is known of their way any more; how their packets come is.
    pub fn forget(&mut self) {
        *self = Self {
            took_ms: self.took_ms,
            span_ms: self.span_ms,
            every_ms: self.every_ms,
            late_ms: self.late_ms,
            jumps: self.jumps,
            ..Self::new()
        };
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The last place known.
    pub fn newest(&self) -> Option<&PoseSnapshot> {
        self.len.checked_sub(1).map(|last| &self.known[last])
    }

    /// How late they are shown on purpose.
    pub const fn late_ms(&self) -> f32 {
        self.late_ms
    }

    /// How old their last place is, at the most, when the next one comes as it should.
    fn due_ms(&self) -> f32 {
        self.took_ms.iter().copied().fold(0.0, f32::max) + 1.5 * self.every_ms
    }

    /// A packet took this long.
    fn note_took(&mut self, took: f32, came_ms: u32) {
        let over = since(came_ms, self.span_ms);
        if self.len == 0 && self.took_ms == [0.0; TOOK_SPANS] {
            self.span_ms = came_ms;
        } else if !(0..TOOK_SPAN_MS).contains(&over) {
            // (Silent for long: nothing is known of the line any more.)
            let spans = (over / TOOK_SPAN_MS).clamp(1, TOOK_SPANS as i32) as usize;
            self.took_ms.rotate_right(spans % TOOK_SPANS);
            self.took_ms[..spans].fill(0.0);
            self.span_ms = came_ms;
        }
        self.took_ms[0] = self.took_ms[0].max(took);
    }

    /// How often they were put somewhere else at once, since the last time this was asked.
    pub fn take_jumps(&mut self) -> u32 {
        core::mem::take(&mut self.jumps)
    }

    /// One of their places, with the time it was taken in this PC's time; it came at `came_ms`.
    pub fn hear(&mut self, place: PoseSnapshot, came_ms: u32, reach: &Reach) {
        let turned = [
            place.yaw_deg,
            place.pitch_deg,
            place.roll_deg,
            place.yaw_rate_deg_s,
        ];
        if !place
            .pos
            .iter()
            .chain(&place.vel)
            .chain(&turned)
            .all(|v| v.is_finite())
        {
            return;
        }
        let before = self.shown.and_then(|(at, _)| self.right_at(at));
        if let Some(last) = self.newest() {
            let step = since(place.stamp_ms, last.stamp_ms);
            if (5..=250).contains(&step) {
                self.every_ms += (step as f32 - self.every_ms) * 0.125;
            }
        }
        let took = since(came_ms, place.stamp_ms).clamp(0, 1_000) as f32;
        self.note_took(took, came_ms);
        if !self.keep(place) {
            return;
        }
        self.pull = self.pull_of_last(reach);
        let (Some((at, _)), Some(before)) = (self.shown, before) else {
            return;
        };
        let Some(right) = self.right_at(at) else {
            return;
        };
        self.off = vec3_add(self.off, vec3_sub(before.pos, right.pos));
        let turns = [
            (right.yaw_deg, before.yaw_deg),
            (right.pitch_deg, before.pitch_deg),
            (right.roll_deg, before.roll_deg),
        ];
        for (off, (right, before)) in self.turned.iter_mut().zip(turns) {
            *off = wrap_angle_deg(*off + shortest_angle_delta_deg(right, before));
        }
        if vec3_len(self.off) > reach.jump_m + 0.3 * vec3_len(place.vel) {
            (self.off, self.turned) = ([0.0; 3], [0.0; 3]);
            self.jumps = self.jumps.saturating_add(1);
        }
    }

    /// Puts a place among the known, by its time; false when it is too old to be of use, or known already.
    fn keep(&mut self, place: PoseSnapshot) -> bool {
        let after = (0..self.len)
            .rev()
            .find(|i| since(self.known[*i].stamp_ms, place.stamp_ms) <= 0);
        if after.is_some_and(|i| self.known[i].stamp_ms == place.stamp_ms) {
            return false;
        }
        let mut at = after.map_or(0, |i| i + 1);
        if self.len == KNOWN {
            if at == 0 {
                return false;
            }
            self.known.copy_within(1..KNOWN, 0);
            at -= 1;
        } else {
            self.known.copy_within(at..self.len, at + 1);
            self.len += 1;
        }
        self.known[at] = place;
        true
    }

    fn pull_of_last(&self, reach: &Reach) -> [f32; 3] {
        let Some(last) = self.newest() else {
            return [0.0; 3];
        };
        let (least, most) = PULL_OVER_MS;
        let before = self.known[..self.len - 1]
            .iter()
            .rev()
            .find(|p| since(last.stamp_ms, p.stamp_ms) >= least);
        let Some(before) = before.filter(|p| since(last.stamp_ms, p.stamp_ms) <= most) else {
            return [0.0; 3];
        };
        let change = vec3_sub(last.vel, before.vel);
        if vec3_len(change) > CRASH_MPS {
            return [0.0; 3];
        }
        let mut pull = vec3_scale(
            change,
            1000.0 / since(last.stamp_ms, before.stamp_ms) as f32,
        );
        // The start of a jump is no pull; the way down is.
        pull[2] = pull[2].clamp(-12.0, 5.0);
        let strong = vec3_len(pull);
        if strong > reach.pull {
            vec3_scale(pull, reach.pull / strong)
        } else {
            pull
        }
    }

    /// Where they were, or are, at `at` of this PC's time, as far as that is known.
    fn right_at(&self, at: u32) -> Option<EvaluatedPose> {
        let last = *self.newest()?;
        let ahead = since(at, last.stamp_ms);
        if ahead > 0 {
            return Some(self.foreseen(&last, ahead as f32));
        }
        let first = self.known[0];
        let pair = self.known[..self.len]
            .windows(2)
            .find(|w| since(at, w[1].stamp_ms) <= 0);
        let Some(&[a, b]) = pair.filter(|_| since(at, first.stamp_ms) > 0) else {
            return Some(pose(if ahead == 0 { &last } else { &first }));
        };
        let span = since(b.stamp_ms, a.stamp_ms).max(1) as f32;
        let t = since(at, a.stamp_ms) as f32 / span;
        let between = |a: f32, b: f32| wrap_angle_deg(a + shortest_angle_delta_deg(a, b) * t);
        Some(pose(&PoseSnapshot {
            pos: hermite_or_lerp_pos(a.pos, a.vel, b.pos, b.vel, span * 0.001, t),
            vel: vec3_add(a.vel, vec3_scale(vec3_sub(b.vel, a.vel), t)),
            yaw_deg: between(a.yaw_deg, b.yaw_deg),
            pitch_deg: between(a.pitch_deg, b.pitch_deg),
            roll_deg: between(a.roll_deg, b.roll_deg),
            ..a
        }))
    }

    /// `last`, carried on by `ahead` ms.
    fn foreseen(&self, last: &PoseSnapshot, ahead: f32) -> EvaluatedPose {
        // While the next packet is only as late as they are; then ever slower.
        let sure = self.due_ms() + OVERDUE_MS;
        let over = (ahead - sure).max(0.0);
        let goes_on = fades(over, SLOWS_MS);
        let s = (ahead.min(sure) + SLOWS_MS * (1.0 - goes_on)) * 0.001;
        // Who brakes stands at the end, and does not come back.
        let (v, a) = (last.vel, self.pull);
        let along = v[0] * a[0] + v[1] * a[1];
        let stops_s = if along < 0.0 {
            (v[0] * v[0] + v[1] * v[1]) / -along
        } else {
            f32::MAX
        };
        let flat_s = s.min(stops_s);
        let way = |axis: usize, s: f32| last.pos[axis] + v[axis] * s + 0.5 * a[axis] * s * s;
        let fast = |axis: usize, s: f32| (v[axis] + a[axis] * s) * goes_on;
        let stands = s > stops_s;
        let mut seen = pose(&PoseSnapshot {
            pos: [way(0, flat_s), way(1, flat_s), way(2, s)],
            vel: [
                if stands { 0.0 } else { fast(0, s) },
                if stands { 0.0 } else { fast(1, s) },
                fast(2, s),
            ],
            yaw_deg: wrap_angle_deg(last.yaw_deg + last.yaw_rate_deg_s * s),
            ..*last
        });
        seen.extrapolated_ms = (ahead - self.due_ms()).max(0.0) as u32;
        seen
    }

    /// Where to draw them at `now_ms`; call it once a frame. `least_late_ms`: how late they are shown at the least.
    pub fn look(&mut self, now_ms: u32, reach: &Reach, least_late_ms: f32) -> Option<Shown> {
        let first = self.shown.is_none();
        let dt = self
            .shown
            .map_or(16.0, |(_, was)| since(now_ms, was).clamp(0, 1_000) as f32);
        let want = (self.due_ms() - reach.ahead_ms)
            .max(least_late_ms)
            .clamp(0.0, LATE_MOST_MS);
        let turn = dt * if want > self.late_ms { 0.25 } else { 0.12 };
        self.late_ms = if first {
            want
        } else {
            self.late_ms + (want - self.late_ms).clamp(-turn, turn)
        };
        let at = now_ms.wrapping_sub(self.late_ms as u32);
        let right = self.right_at(at)?;
        self.shown = Some((at, now_ms));
        let left = fades(dt, reach.fade_ms);
        self.left = left;
        self.off = vec3_scale(self.off, left);
        self.turned = vec3_scale(self.turned, left);
        if vec3_len(self.off) < 0.001 {
            self.off = [0.0; 3];
        }
        let [yaw_deg, pitch_deg, roll_deg] = [
            wrap_angle_deg(right.yaw_deg + self.turned[0]),
            wrap_angle_deg(right.pitch_deg + self.turned[1]),
            wrap_angle_deg(right.roll_deg + self.turned[2]),
        ];
        let pose = EvaluatedPose {
            pos: vec3_add(right.pos, self.off),
            yaw_deg,
            pitch_deg,
            roll_deg,
            rot_quat: Quat::from_euler_zxy_deg(yaw_deg, pitch_deg, roll_deg),
            ..right
        };
        // (Of what is left now, this part goes until the next look.)
        let goes = if dt > 0.0 {
            -(1.0 - left) * 1000.0 / dt
        } else {
            0.0
        };
        Some(Shown {
            pose,
            mends: vec3_scale(self.off, goes),
        })
    }

    /// They were drawn at `pos` until the last look, and go from there to where they are: where they are now.
    pub fn goes_from(&mut self, pos: [f32; 3]) -> [f32; 3] {
        let right = self.shown.and_then(|(at, _)| self.right_at(at));
        let Some(right) = right else {
            return pos;
        };
        self.off = vec3_scale(vec3_sub(pos, right.pos), self.left);
        vec3_add(right.pos, self.off)
    }

    /// How far past the last place known they were shown last.
    pub fn ahead_ms(&self) -> u32 {
        let ahead = self
            .shown
            .zip(self.newest())
            .map(|((at, _), last)| since(at, last.stamp_ms));
        ahead.unwrap_or(0).max(0) as u32
    }
}

fn pose(p: &PoseSnapshot) -> EvaluatedPose {
    let turned = [
        wrap_angle_deg(p.yaw_deg),
        wrap_angle_deg(p.pitch_deg),
        wrap_angle_deg(p.roll_deg),
    ];
    EvaluatedPose {
        pos: p.pos,
        vel: p.vel,
        yaw_deg: turned[0],
        pitch_deg: turned[1],
        roll_deg: turned[2],
        rot_quat: Quat::from_euler_zxy_deg(turned[0], turned[1], turned[2]),
        extrapolated_ms: 0,
    }
}

/// How another player's clock goes beside this PC's: asked over and over, the answers that took the least time are
/// believed, for they had the least time to wait somewhere on one of the two ways.
#[derive(Clone, Debug, Default)]
pub struct PeerClock {
    /// (Their clock less ours, what the question and its answer took), the newest last.
    heard: [(u32, u32); PeerClock::HEARD],
    len: usize,
    /// What is used, brought to what is believed little by little.
    ahead: Option<u32>,
}

impl PeerClock {
    const HEARD: usize = 10;

    /// An answer: this PC asked at `asked`, theirs had it at `came` and answered at `left`, and it was here at `back`.
    /// Whether it is one that can be.
    pub fn hear(&mut self, asked: u32, came: u32, left: u32, back: u32) -> bool {
        let (whole, there) = (since(back, asked), since(left, came));
        if !(0..=5_000).contains(&whole) || !(0..=whole).contains(&there) {
            return false;
        }
        let took = whole - there;
        let ahead = came.wrapping_sub(asked).wrapping_sub((took / 2) as u32);
        if self.len == Self::HEARD {
            self.heard.copy_within(1.., 0);
            self.len -= 1;
        }
        self.heard[self.len] = (ahead, took as u32);
        self.len += 1;
        let best = self.best().map_or(ahead, |b| b.0);
        self.ahead = Some(match self.ahead {
            // Half of the way each time: who is drawn by it is not to feel it.
            Some(used) if since(best, used).abs() <= 60 => {
                let way = since(best, used);
                used.wrapping_add((way - way / 2) as u32)
            }
            _ => best,
        });
        true
    }

    fn best(&self) -> Option<(u32, u32)> {
        self.heard[..self.len].iter().min_by_key(|h| h.1).copied()
    }

    /// How many answers came.
    pub const fn answers(&self) -> usize {
        self.len
    }

    /// What a word takes to them and back at the best, in ms.
    pub fn rtt_ms(&self) -> Option<u32> {
        self.best().map(|b| b.1)
    }

    /// A moment of their clock in this PC's.
    pub fn ours(&self, theirs: u32) -> Option<u32> {
        self.ahead.map(|ahead| theirs.wrapping_sub(ahead))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math_core::vec3_dist;

    /// A car's place at `t` ms: from the origin at `v` m/s, pulled by `a`.
    fn at(t: u32, v: f32, a: f32) -> PoseSnapshot {
        let s = t as f32 * 0.001;
        PoseSnapshot {
            stamp_ms: t,
            pos: [v * s + a * s * s / 2.0, 0.0, 5.0],
            vel: [v + a * s, 0.0, 0.0],
            ..Default::default()
        }
    }

    #[test]
    fn what_fades_is_a_third_after_its_time() {
        for (t, left) in [
            (0.0, 1.0),
            (100.0, 0.367_88),
            (50.0, 0.606_53),
            (300.0, 0.049_79),
            (1e9, 0.0),
        ] {
            assert!(
                (fades(t, 100.0) - left).abs() < 1e-4,
                "{t}: {}",
                fades(t, 100.0)
            );
        }
    }

    #[test]
    fn a_car_that_drives_is_where_it_is_now() {
        // 30 m/s and speeding up; a place every 36 ms, 40 ms on the way and up to 30 more.
        let mut course = Course::new();
        let mut worst = 0.0f32;
        let (mut next, mut on_the_way) = (0u32, std::vec::Vec::new());
        for now in (0..4_000u32).step_by(28) {
            while next <= now {
                on_the_way.push((next + 40 + (next * 7) % 30, at(next, 30.0, 3.0)));
                next += 36;
            }
            on_the_way.retain(|(there, place)| {
                if *there <= now {
                    course.hear(*place, *there, &IN_VEHICLE);
                }
                *there > now
            });
            if let Some(seen) = course.look(now, &IN_VEHICLE, 0.0).filter(|_| now > 500) {
                worst = worst.max((seen.pose.pos[0] - at(now, 30.0, 3.0).pos[0]).abs());
                assert_eq!(course.late_ms(), 0.0);
            }
        }
        assert!(worst < 0.05, "{worst} m off at the worst");
    }

    #[test]
    fn a_wrong_guess_fades_and_nobody_jumps() {
        // It stops dead between two packets.
        let mut course = Course::new();
        for t in (0..=360u32).step_by(36) {
            course.hear(at(t, 20.0, 0.0), t + 20, &IN_VEHICLE);
        }
        let mut was = course.look(400, &IN_VEHICLE, 0.0).unwrap().pose.pos[0];
        let stands = PoseSnapshot {
            stamp_ms: 396,
            pos: [7.3, 0.0, 5.0],
            ..Default::default()
        };
        course.hear(stands, 420, &IN_VEHICLE);
        for now in (416..1_500).step_by(16) {
            let seen = course.look(now, &IN_VEHICLE, 0.0).unwrap();
            let step = seen.pose.pos[0] - was;
            assert!(step <= 0.001 && step > -0.15, "{step} m at {now}");
            was = seen.pose.pos[0];
            // What is given to go there is what is gone at the next look.
            assert!(seen.mends[0] <= 0.0);
        }
        assert!((was - 7.3).abs() < 0.01, "{was}");
        assert_eq!(course.take_jumps(), 0);
        // Far away is there at once.
        course.hear(
            PoseSnapshot {
                stamp_ms: 1_500,
                pos: [90.0, 0.0, 5.0],
                ..Default::default()
            },
            1_510,
            &IN_VEHICLE,
        );
        assert_eq!(
            course.look(1_520, &IN_VEHICLE, 0.0).unwrap().pose.pos[0],
            90.0
        );
        assert_eq!(course.take_jumps(), 1);
    }

    #[test]
    fn who_brakes_stands_and_does_not_come_back() {
        let mut course = Course::new();
        for t in (0..=720u32).step_by(36) {
            course.hear(at(t, 6.0, -8.0), t, &ON_FOOT);
        }
        // 0.24 m/s left at 720 ms: at a stand 30 ms later, at 2.25 m.
        for ahead in [30, 60, 90] {
            let seen = course.right_at(720 + ahead).unwrap();
            assert!((seen.pos[0] - 2.25).abs() < 0.01, "{:?}", seen.pos);
        }
    }

    #[test]
    fn a_silent_player_slows_down_and_holds() {
        let mut course = Course::new();
        for t in (0..=360u32).step_by(36) {
            course.hear(at(t, 30.0, 0.0), t + 10, &IN_VEHICLE);
        }
        let far = |t: u32| course.right_at(t).unwrap();
        // Due after 64 ms; from 104 on they slow down, 2.4 m further at the most.
        assert!((far(460).pos[0] - 30.0 * 0.46).abs() < 0.01);
        assert!(
            (far(5_000).pos[0] - 30.0 * (0.360 + 0.104 + 0.080)).abs() < 0.05,
            "{:?}",
            far(5_000).pos
        );
        assert!(vec3_len(far(5_000).vel) < 0.1);
        assert_eq!(far(420).extrapolated_ms, 0);
        assert!(far(700).extrapolated_ms > 250);
    }

    #[test]
    fn who_is_far_away_is_shown_late_by_the_rest_only_and_no_longer_than_needed() {
        let mut course = Course::new();
        let mut late = std::vec::Vec::new();
        for i in 0..600u32 {
            let t = i * 30;
            // 300 ms on the way for six seconds, then 20.
            let takes = if t < 6_000 { 300 } else { 20 };
            course.hear(at(t, 20.0, 0.0), t + takes, &IN_VEHICLE);
            course.look(t + takes, &IN_VEHICLE, 0.0);
            late.push(course.late_ms());
        }
        assert!(
            (late[190] - (300.0 + 45.0 - 260.0)).abs() < 2.0,
            "{} ms",
            late[190]
        );
        assert!(late[320] < 1.0, "{} ms, 3.6 s after it is good", late[320]);
    }

    #[test]
    fn packets_that_come_mixed_or_twice_change_nothing() {
        let (mut a, mut b) = (Course::new(), Course::new());
        for t in (0..900u32).step_by(30) {
            a.hear(at(t, 25.0, 2.0), t + 50, &IN_VEHICLE);
        }
        for t in [60u32, 0, 30, 60, 30, 120, 90, 90] {
            b.hear(at(t, 25.0, 2.0), t + 50, &IN_VEHICLE);
        }
        for t in (150..900u32).step_by(60) {
            b.hear(at((t + 30).min(870), 25.0, 2.0), t + 50, &IN_VEHICLE);
            b.hear(at(t, 25.0, 2.0), t + 50, &IN_VEHICLE);
        }
        let (a, b) = (a.right_at(900).unwrap(), b.right_at(900).unwrap());
        assert!(vec3_dist(a.pos, b.pos) < 0.01, "{:?} {:?}", a.pos, b.pos);
    }

    #[test]
    fn a_clock_is_read_by_the_answers_that_waited_least() {
        // Theirs shows 1,000,000 more; 40 ms each way, and one way waits more than the other at times.
        let mut clock = PeerClock::default();
        assert_eq!(clock.ours(5), None);
        for (i, waits) in [90, 0, 35, 60, 10, 80].into_iter().enumerate() {
            let asked = 5_000 + 1_000 * i as u32;
            let came = asked + 40 + waits + 1_000_000;
            assert!(clock.hear(asked, came, came + 20, came + 60 - 1_000_000));
        }
        let off = since(clock.ours(1_008_000).unwrap(), 8_000);
        assert!(off.abs() <= 3, "{off} ms off");
        assert_eq!(clock.rtt_ms(), Some(80));
        // Answers nobody can have given, and a clock that begins again.
        assert!(!clock.hear(9_000, 5, 6, 8_000) && !clock.hear(9_000, 0, 500, 9_100));
        let mut clock = PeerClock::default();
        assert!(clock.hear(u32::MAX - 5, 10, 12, 16));
        assert_eq!(
            clock.ours(30),
            Some(30u32.wrapping_sub(10u32.wrapping_sub(u32::MAX - 5).wrapping_sub(10)))
        );
    }

    #[test]
    fn no_number_gets_through() {
        let mut course = Course::new();
        course.hear(at(0, 1.0, 0.0), 0, &ON_FOOT);
        course.look(10, &ON_FOOT, 0.0);
        course.hear(
            PoseSnapshot {
                pos: [f32::NAN; 3],
                ..at(30, 1.0, 0.0)
            },
            30,
            &ON_FOOT,
        );
        course.hear(at(60, 1.0, 0.0), 60, &ON_FOOT);
        let seen = course.look(70, &ON_FOOT, 0.0).unwrap();
        assert!(
            seen.pose.pos.iter().all(|c| c.is_finite()),
            "{:?}",
            seen.pose.pos
        );
    }
}
