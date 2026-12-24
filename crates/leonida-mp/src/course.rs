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
    Quat, shortest_angle_delta_deg, sqrtf, vec3_add, vec3_len, vec3_scale, vec3_sub, wrap_angle_deg,
};
use crate::sync_math::{EvaluatedPose, PoseSnapshot, hermite_or_lerp_pos};

/// `a - b`, for clocks that begin again after 49 days.
#[inline]
fn since(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// What is left of a whole after `t`, when it goes to a third (1/e) in `over`.
pub(crate) fn fades(t: f32, over: f32) -> f32 {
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
    /// How hard it may be steered back: its speed changes by no more than `hardest`, in m/s², nor its step from one frame
    /// to the next by more than `jolt_m`, which is seen as a jump. What it takes to be right again is spread over as many
    /// frames as that needs.
    pub hardest: f32,
    pub jolt_m: f32,
    /// Farther than this from where it is shown is a jump: there at once.
    pub jump_m: f32,
    /// The same of its heading: its turning speed changes by no more than this, in degrees/s². 0: what was foreseen wrong
    /// of it only fades, and nothing is foreseen of how its turning changes.
    pub hardest_turn: f32,
    /// Who is not heard of any more slows down to a third in this time, once that is late: what comes next is as a rule
    /// that they went on, for it was their game that stood still, or the line, and not they. 0: as before, they stand when
    /// their game does.
    pub slows_ms: f32,
}

/// Somebody on foot stops and turns on the spot: what is foreseen too far slides.
pub const ON_FOOT: Reach = Reach {
    ahead_ms: 120.0,
    pull: 16.0,
    fade_ms: 80.0,
    hardest: 120.0,
    jolt_m: 0.09,
    jump_m: 6.0,
    hardest_turn: 0.0,
    slows_ms: 160.0,
};
/// A vehicle changes its way slowly, and covers a lot of it.
pub const IN_VEHICLE: Reach = Reach {
    ahead_ms: 260.0,
    pull: 14.0,
    fade_ms: 130.0,
    hardest: 70.0,
    jolt_m: 0.06,
    jump_m: 12.0,
    hardest_turn: 2_500.0,
    slows_ms: 300.0,
};

/// The places kept: half a second of a PC at 30 frames a second.
const KNOWN: usize = 16;
/// The most a player is shown late.
const LATE_MOST_MS: f32 = 350.0;
/// Past the time a packet was due, a player is believed to go on this much longer, and then to slow down.
const OVERDUE_MS: f32 = 40.0;
const SLOWED_MS: f32 = 80.0;
/// A game that stands still says that its player stands, where it will have them next. Faster than this, in m/s, they do
/// not, from one word to the next at least this much later, in ms: they were going, and will be again.
const HALTS_FROM: f32 = 2.0;
const HALT_AFTER_MS: i32 = 45;
/// It says so again after a quarter of a second. Said again sooner than this, in ms, it is by a game that goes on.
const HALT_AGAIN_MS: i32 = 180;
/// After this long it is a loading, and nobody goes anywhere: they are shown where they will be.
const LONG_HALT_MS: i32 = 600;
/// What was shown too far of one whose game stood still is made good over this, for so long after, in ms: they stopped dead
/// in the middle of the street for it, and set off again.
const RESUMES_OVER_MS: f32 = 300.0;
const RESUMED_FOR_MS: i32 = 1_500;
/// How far back the speed is looked at to see how it changes, in ms.
const PULL_OVER_MS: (i32, i32) = (45, 260);
/// How far back it is looked at how fast one turns, and before that how fast they did, in ms.
const TURN_OVER_MS: i32 = 35;
const TURN_BEFORE_MS: i32 = 100;
/// The strongest change of turning believed, in degrees/s².
const TWIST: f32 = 1_200.0;
/// How stiff the damper of a heading is, per second: two thirds of what was wrong are gone after two of these.
const TURN_DAMPER: f32 = 14.0;
/// Farther off than this a heading is put right at once, in degrees.
const TURN_JUMP_DEG: f32 = 100.0;
/// How long a line that was slow is not trusted: so many spans of so many ms.
const TOOK_SPANS: usize = 4;
const TOOK_SPAN_MS: i32 = 700;
/// Longer than this between two looks nothing was on the screen of this PC.
const UNSEEN_MS: f32 = 400.0;
/// A speed that changes by more than this, in m/s, from one place to the next is a crash or a rescue, not a pull.
const CRASH_MPS: f32 = 9.0;
/// For so long after one they are steered back this hard, in m/s².
const CRASH_MS: i32 = 400;
const CRASH_MPSS: f32 = 250.0;

/// What a look at a player finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    /// Where to draw them. `extrapolated_ms`: how long the next packet has been overdue.
    pub pose: EvaluatedPose,
    /// The speed to add to theirs to be there at the next look too, while what was wrong fades.
    pub mends: [f32; 3],
    /// How fast it turns as shown, in degrees a second, if that is foreseen ([`Reach::hardest_turn`]).
    pub turns: Option<f32>,
}

/// The way of one player, or of their vehicle.
#[derive(Clone, Debug)]
pub struct Course {
    known: [PoseSnapshot; KNOWN],
    len: usize,
    /// How the speed of the last place has been changing, in m/s².
    pull: [f32; 3],
    /// How fast they turned there, in degrees a second, and how that has been changing.
    turning: (f32, f32),
    /// The heading they were drawn at last, and how fast that turned.
    nose: (f32, f32),
    /// Where they were drawn last and how fast, and how long before that the look before it was.
    drawn: ([f32; 3], [f32; 3]),
    step_ms: f32,
    /// What is shown less what is right, and still fades: degrees of heading, pitch and roll.
    turned: [f32; 3],
    /// They ran into something at this moment of theirs: that is no wrong guess to be made good gently.
    crashed: Option<u32>,
    /// Their game stands still: where it will have them next, when it said so first, and last.
    halted: Option<([f32; 3], u32, u32)>,
    /// The first place after a silence.
    resumed: Option<u32>,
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
            turning: (0.0, 0.0),
            nose: (0.0, 0.0),
            drawn: ([0.0; 3], [0.0; 3]),
            step_ms: 0.0,
            turned: [0.0; 3],
            crashed: None,
            halted: None,
            resumed: None,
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
        if reach.slows_ms > 0.0 && self.is_of_a_halt(&place) {
            let first = self.halted.map_or(place.stamp_ms, |h| h.1);
            self.halted = Some((place.pos, first, place.stamp_ms));
            return;
        }
        let before = self.shown.and_then(|(at, _)| self.foreseen_at(at, reach));
        // (For the first place that is newer: one that was late is none.)
        if self.newest().is_none_or(|last| since(place.stamp_ms, last.stamp_ms) > 0) {
            let silent = self.newest().map_or(0, |last| since(place.stamp_ms, last.stamp_ms)) as f32;
            let goes = place.vel != [0.0; 3];
            let halted = self.halted.take().is_some();
            // (Who stood is heard of seldom: that is no silence.)
            let went = self.newest().is_some_and(|last| vec3_len(last.vel) > HALTS_FROM);
            if halted || went && reach.slows_ms > 0.0 && silent > self.due_ms() + OVERDUE_MS {
                self.resumed = goes.then_some(place.stamp_ms);
            }
            // (Their game goes on, and they stand: it was a wall.)
            if halted && !goes && self.newest().is_some_and(|last| vec3_len(last.vel) > CRASH_MPS) {
                self.crashed = Some(place.stamp_ms);
            }
        }
        if let Some(last) = self.newest() {
            let step = since(place.stamp_ms, last.stamp_ms);
            // (Who stands says so less often: it says nothing of how far apart their places are when they go.)
            if (5..=250).contains(&step) && vec3_len(last.vel) > 0.1 {
                self.every_ms += (step as f32 - self.every_ms) * 0.125;
            }
        }
        let took = since(came_ms, place.stamp_ms).clamp(0, 1_000) as f32;
        self.note_took(took, came_ms);
        if !self.keep(place) {
            return;
        }
        self.pull = self.pull_of_last(reach);
        self.turning = self.turning_of_last(reach);
        // (No speed at all, from one place to the next, is a game that stands still, and then one that goes on.)
        let known = &self.known[..self.len];
        if let [.., last, now] = known
            && now.vel != [0.0; 3]
            && last.vel != [0.0; 3]
            && vec3_len(vec3_sub(now.vel, last.vel)) > CRASH_MPS
        {
            self.crashed = Some(now.stamp_ms);
        }
        let (Some((at, _)), Some(before)) = (self.shown, before) else {
            return;
        };
        let Some(right) = self.foreseen_at(at, reach) else {
            return;
        };
        let turns = [
            (right.yaw_deg, before.yaw_deg),
            (right.pitch_deg, before.pitch_deg),
            (right.roll_deg, before.roll_deg),
        ];
        for (off, (right, before)) in self.turned.iter_mut().zip(turns) {
            *off = wrap_angle_deg(*off + shortest_angle_delta_deg(right, before));
        }
        if reach.hardest_turn > 0.0 {
            // (Its heading goes there by itself: `goes_on_turning`; one put right at once - an aircraft over the top of a
            // loop looks the other way, and stands on its head - has the rest of it at once as well.)
            self.turned = if self.turned[0].abs() > TURN_JUMP_DEG { [0.0; 3] } else { [0.0, self.turned[1], self.turned[2]] };
        }
    }

    /// Whether `place` is the word of a game that stands still, and not of a player who does.
    fn is_of_a_halt(&self, place: &PoseSnapshot) -> bool {
        if place.vel != [0.0; 3] || place.yaw_rate_deg_s != 0.0 {
            return false;
        }
        let goes = |last: &PoseSnapshot| {
            vec3_len(last.vel) > HALTS_FROM && since(place.stamp_ms, last.stamp_ms) >= HALT_AFTER_MS
        };
        let again = |h: ([f32; 3], u32, u32)| (0..HALT_AGAIN_MS).contains(&since(place.stamp_ms, h.2));
        self.newest().is_some_and(goes) && !self.halted.is_some_and(again)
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
            // (Those before it move up, and not those after it, if it came late.)
            self.known.copy_within(1..at, 0);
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

    /// How fast they turn at the last place, and how that changes. One place says it by two pictures of their game, and so
    /// up to a third wrong: it is the mean of those of the last moment, carried on to the last.
    fn turning_of_last(&self, reach: &Reach) -> (f32, f32) {
        let Some(last) = self.newest() else {
            return (0.0, 0.0);
        };
        if reach.hardest_turn <= 0.0 {
            return (last.yaw_rate_deg_s, 0.0);
        }
        // (The mean turning speed of those places, and how long ago that was.)
        let mean = |from: i32, to: i32| {
            let (mut n, mut rate, mut ago) = (0.0f32, 0.0f32, 0.0f32);
            for p in &self.known[..self.len] {
                let was = since(last.stamp_ms, p.stamp_ms);
                if (from..to).contains(&was) {
                    n += 1.0;
                    rate += p.yaw_rate_deg_s;
                    ago += was as f32 * 0.001;
                }
            }
            (n > 0.0).then(|| (rate / n, ago / n))
        };
        let Some((now, ago)) = mean(0, TURN_OVER_MS) else {
            return (last.yaw_rate_deg_s, 0.0);
        };
        let Some((then, before)) = mean(TURN_OVER_MS, TURN_BEFORE_MS) else {
            return (now, 0.0);
        };
        let twist = ((now - then) / (before - ago).max(0.02)).clamp(-TWIST, TWIST);
        let rate = now + twist * ago;
        // (Who comes out of a turn does not go into the other by that.)
        (if rate * now < 0.0 { 0.0 } else { rate }, twist)
    }

    /// Where they were, or are, at `at` of this PC's time, as far as that is known.
    fn foreseen_at(&self, at: u32, reach: &Reach) -> Option<EvaluatedPose> {
        self.right_and_turning_at(at, reach).map(|r| r.0)
    }

    /// The same, and how fast they turn, in degrees a second, and how that changes.
    fn right_and_turning_at(&self, at: u32, reach: &Reach) -> Option<(EvaluatedPose, (f32, f32))> {
        let last = *self.newest()?;
        let ahead = since(at, last.stamp_ms);
        if let Some((pos, first, _)) = self.halted
            && since(at, first) > LONG_HALT_MS
        {
            return Some((pose(&PoseSnapshot { pos, vel: [0.0; 3], ..last }), (0.0, 0.0)));
        }
        if ahead > 0 {
            return Some(self.foreseen(&last, ahead as f32, reach.slows_ms));
        }
        let first = self.known[0];
        let pair = self.known[..self.len]
            .windows(2)
            .find(|w| since(at, w[1].stamp_ms) <= 0);
        let Some(&[a, b]) = pair.filter(|_| since(at, first.stamp_ms) > 0) else {
            let one = if ahead == 0 { &last } else { &first };
            return Some((pose(one), (one.yaw_rate_deg_s, 0.0)));
        };
        let span = since(b.stamp_ms, a.stamp_ms).max(1) as f32;
        let t = since(at, a.stamp_ms) as f32 / span;
        let between = |a: f32, b: f32| wrap_angle_deg(a + shortest_angle_delta_deg(a, b) * t);
        let turns = shortest_angle_delta_deg(a.yaw_deg, b.yaw_deg) * 1000.0 / span;
        let place = PoseSnapshot {
            pos: hermite_or_lerp_pos(a.pos, a.vel, b.pos, b.vel, span * 0.001, t),
            vel: vec3_add(a.vel, vec3_scale(vec3_sub(b.vel, a.vel), t)),
            yaw_deg: between(a.yaw_deg, b.yaw_deg),
            pitch_deg: between(a.pitch_deg, b.pitch_deg),
            roll_deg: between(a.roll_deg, b.roll_deg),
            ..a
        };
        Some((pose(&place), (turns, 0.0)))
    }

    /// `last`, carried on by `ahead` ms, and how fast it turns there.
    fn foreseen(&self, last: &PoseSnapshot, ahead: f32, slows_ms: f32) -> (EvaluatedPose, (f32, f32)) {
        // While the next packet is only as late as they are; then ever slower.
        let slows_ms = if slows_ms > 0.0 { slows_ms } else { SLOWED_MS };
        let sure = self.due_ms() + OVERDUE_MS;
        let over = (ahead - sure).max(0.0);
        let goes_on = fades(over, slows_ms);
        let s = (ahead.min(sure) + slows_ms * (1.0 - goes_on)) * 0.001;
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
        let (rate, twist) = self.turning;
        // Who stops turning stands at the end, and does not turn back.
        let turned_s = if rate * twist < 0.0 { s.min(-rate / twist) } else { s };
        let mut seen = pose(&PoseSnapshot {
            pos: [way(0, flat_s), way(1, flat_s), way(2, s)],
            vel: [
                if stands { 0.0 } else { fast(0, s) },
                if stands { 0.0 } else { fast(1, s) },
                fast(2, s),
            ],
            yaw_deg: wrap_angle_deg(last.yaw_deg + rate * turned_s + 0.5 * twist * turned_s * turned_s),
            ..*last
        });
        let turns = if turned_s < s { (0.0, 0.0) } else { ((rate + twist * s) * goes_on, twist * goes_on) };
        seen.extrapolated_ms = (ahead - self.due_ms()).max(0.0) as u32;
        (seen, turns)
    }

    /// Where to draw them at `now_ms`; call it once a frame. `least_late_ms`: how late they are shown at the least.
    pub fn look(&mut self, now_ms: u32, reach: &Reach, least_late_ms: f32) -> Option<Shown> {
        let dt = self
            .shown
            .map(|(_, was)| since(now_ms, was).clamp(0, 1_000) as f32);
        let want = (self.due_ms() - reach.ahead_ms)
            .max(least_late_ms)
            .clamp(0.0, LATE_MOST_MS);
        self.late_ms = dt.map_or(want, |dt| {
            let turn = dt * if want > self.late_ms { 0.25 } else { 0.12 };
            self.late_ms + (want - self.late_ms).clamp(-turn, turn)
        });
        let at = now_ms.wrapping_sub(self.late_ms as u32);
        let (right, turns) = self.right_and_turning_at(at, reach)?;
        self.shown = Some((at, now_ms));
        self.step_ms = dt.unwrap_or(0.0);
        let was = self.drawn;
        self.drawn = match dt {
            // (Not looked at for long: this PC's own game stood still, and nothing was seen meanwhile.)
            Some(dt) if dt < UNSEEN_MS => {
                let crashed = self.crashed.is_some_and(|t| since(at, t) < CRASH_MS);
                let hardest = if crashed { CRASH_MPSS } else { reach.hardest };
                let resumes = !crashed && self.resumed.is_some_and(|t| since(at, t) < RESUMED_FOR_MS);
                let fade_ms = if resumes { RESUMES_OVER_MS.max(reach.fade_ms) } else { reach.fade_ms };
                let next = goes_on(was, &right, dt, &Reach { hardest, fade_ms, ..*reach });
                self.jumps += u32::from(next.is_none());
                next.unwrap_or((right.pos, right.vel))
            }
            _ => (right.pos, right.vel),
        };
        self.turned = vec3_scale(self.turned, fades(self.step_ms, reach.fade_ms));
        let as_theirs = (right.yaw_deg, turns.0);
        self.nose = match dt {
            Some(dt) if dt < UNSEEN_MS => {
                goes_on_turning(self.nose, (right.yaw_deg, turns.0, turns.1), dt, reach).unwrap_or(as_theirs)
            }
            _ => as_theirs,
        };
        let [mut yaw_deg, pitch_deg, roll_deg] = [
            wrap_angle_deg(right.yaw_deg + self.turned[0]),
            wrap_angle_deg(right.pitch_deg + self.turned[1]),
            wrap_angle_deg(right.roll_deg + self.turned[2]),
        ];
        let foreseen = reach.hardest_turn > 0.0;
        if foreseen {
            yaw_deg = self.nose.0;
        }
        let pose = EvaluatedPose {
            pos: self.drawn.0,
            yaw_deg,
            pitch_deg,
            roll_deg,
            rot_quat: Quat::from_euler_zxy_deg(yaw_deg, pitch_deg, roll_deg),
            ..right
        };
        Some(Shown {
            pose,
            mends: vec3_sub(self.drawn.1, right.vel),
            turns: foreseen.then_some(self.nose.1),
        })
    }

    /// They were held at `pos` until the last look, and go from there to where they are: where they are drawn now, and
    /// the speed to add to theirs ([`Shown::mends`]).
    pub fn goes_from(&mut self, pos: [f32; 3], reach: &Reach) -> ([f32; 3], [f32; 3]) {
        let right = self.shown.and_then(|(at, _)| self.foreseen_at(at, reach));
        let Some(right) = right else {
            return (pos, [0.0; 3]);
        };
        let held = (pos, [0.0; 3]);
        self.drawn = goes_on(held, &right, self.step_ms, reach).unwrap_or((right.pos, right.vel));
        (self.drawn.0, vec3_sub(self.drawn.1, right.vel))
    }

    /// How fast they turned at the last place known, by what they said, in degrees a second.
    pub const fn turned_at(&self) -> f32 {
        self.turning.0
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

/// The next place of what was drawn at `pos` with `vel`, `dt` ms later, when it should be at `right`: as fast as they go,
/// and faster or slower by what makes up for the rest, never changing its speed by more in a frame than is seen as going.
/// `None`: too far away for that.
fn goes_on(
    (pos, vel): ([f32; 3], [f32; 3]),
    right: &EvaluatedPose,
    dt: f32,
    reach: &Reach,
) -> Option<([f32; 3], [f32; 3])> {
    if dt < 0.5 {
        return Some((pos, vel));
    }
    let s = dt * 0.001;
    // What is missing, if both went on as they should.
    let off = vec3_sub(vec3_sub(right.pos, vec3_scale(right.vel, s)), pos);
    let far = vec3_len(off);
    if far > reach.jump_m + 0.3 * vec3_len(right.vel) {
        return None;
    }
    let hardest = if reach.hardest >= CRASH_MPSS {
        reach.hardest
    } else {
        // (A game of less than 15 frames a second cannot be held to it: they would never get there.)
        let s = s.min(1.0 / 15.0);
        (reach.jolt_m / (s * s)).min(reach.hardest)
    };
    // As fast as it can still be stopped from: `v² = 2 a s`.
    let gain = (1.0 - fades(dt, reach.fade_ms)) / s;
    let makes_up = (gain * far).min(0.8 * sqrtf(2.0 * hardest * far));
    let wanted = if far > 0.001 {
        vec3_add(right.vel, vec3_scale(off, makes_up / far))
    } else {
        right.vel
    };
    let change = vec3_sub(wanted, vel);
    let hard = vec3_len(change);
    let most = hardest * s;
    let vel = if hard > most {
        vec3_add(vel, vec3_scale(change, most / hard))
    } else {
        wanted
    };
    Some((vec3_add(pos, vec3_scale(vel, s)), vel))
}

/// The same of a heading, in degrees, drawn at `nose` and turning at `rate`, that should be at `right`, turn at `turns` and
/// change that by `twist`: the next one, and how fast it turns then. What a packet says otherwise than foreseen is not made
/// good at once with a jerk of the turning, but as a door closes that has a good damper; what is foreseen of its turning
/// costs no delay by that.
fn goes_on_turning(
    (nose, rate): (f32, f32),
    (right, turns, twist): (f32, f32, f32),
    dt: f32,
    reach: &Reach,
) -> Option<(f32, f32)> {
    if dt < 0.5 {
        return Some((nose, rate));
    }
    let s = dt * 0.001;
    // How far off it was at the last look, from where it should have been then, and how much slower it turned.
    let off = shortest_angle_delta_deg(nose, wrap_angle_deg(right - turns * s + 0.5 * twist * s * s));
    if off.abs() > TURN_JUMP_DEG {
        return None;
    }
    let slower = turns - twist * s - rate;
    let left = fades(dt, 1000.0 / TURN_DAMPER);
    let by = slower + TURN_DAMPER * off;
    let next = turns - (slower - TURN_DAMPER * by * s) * left;
    let most = reach.hardest_turn * s;
    let hard = next - rate;
    if hard.abs() > most {
        let rate = rate + hard.clamp(-most, most);
        return Some((wrap_angle_deg(nose + rate * s), rate));
    }
    Some((wrap_angle_deg(right - (off + by * s) * left), next))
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
    /// When the last answer was here.
    last: u32,
}

impl PeerClock {
    const HEARD: usize = 10;
    /// Who has not answered for so long is not known to be as far as they were.
    const SILENT_MS: i32 = 6_000;

    /// An answer: this PC asked at `asked`, theirs had it at `came` and answered at `left`, and it was here at `back`.
    /// Whether it is one that can be.
    pub fn hear(&mut self, asked: u32, came: u32, left: u32, back: u32) -> bool {
        let (whole, there) = (since(back, asked), since(left, came));
        if !(0..=5_000).contains(&whole) || !(0..=whole).contains(&there) {
            return false;
        }
        let took = whole - there;
        self.last = back;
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

    /// What it took lately, at `now`: the middle of the last five answers, and by how much one differed from the next. None of
    /// who does not answer, or no more.
    pub fn lately(&self, now: u32) -> Option<(u32, u32)> {
        const OF: usize = 5;
        if self.len == 0 || since(now, self.last) > Self::SILENT_MS {
            return None;
        }
        let last = &self.heard[self.len.saturating_sub(OF)..self.len];
        let mut took = [u32::MAX; OF];
        last.iter().zip(&mut took).for_each(|(h, t)| *t = h.1);
        took.sort_unstable();
        let varies: u32 = last.windows(2).map(|w| w[0].1.abs_diff(w[1].1)).sum();
        Some((took[last.len() / 2], varies / (last.len() as u32 - 1).max(1)))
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

    /// A half turn on the handbrake: its heading and how fast it turns, `t` ms after it was pulled.
    fn half_turn(t: f32) -> (f32, f32) {
        const TWIST: f32 = 950.0;
        const FAST: f32 = 190.0;
        let (ramp, held) = (FAST / TWIST, 0.75);
        let s = t * 0.001;
        if s <= 0.0 {
            (0.0, 0.0)
        } else if s < ramp {
            (0.5 * TWIST * s * s, TWIST * s)
        } else if s < ramp + held {
            (0.5 * FAST * ramp + FAST * (s - ramp), FAST)
        } else {
            let left = (2.0 * ramp + held - s).max(0.0);
            (FAST * (ramp + held) - 0.5 * TWIST * left * left, TWIST * left)
        }
    }

    /// Seen 60 times a second, told as often, 13 ms on the way and up to 8 more: how far off its heading is at the worst, how
    /// far past the end it turns, and the hardest change of its turning from one look to the next.
    fn half_turn_seen(reach: &Reach) -> (f32, f32, f32) {
        let mut course = Course::new();
        let mut on_the_way = std::vec::Vec::new();
        let (mut worst, mut past, mut hard) = (0.0f32, 0.0f32, 0.0f32);
        let mut were = (0.0f32, 0.0f32);
        for i in 0..240u32 {
            let now = 1_000 + i * 17;
            let (yaw_deg, yaw_rate_deg_s) = half_turn(now as f32 - 2_000.0);
            let place = PoseSnapshot { stamp_ms: now, yaw_deg, yaw_rate_deg_s, ..Default::default() };
            on_the_way.push((now + 13 + (i * 5) % 9, place));
            on_the_way.retain(|(there, place)| {
                if *there <= now {
                    course.hear(*place, *there, reach);
                }
                *there > now
            });
            let Some(seen) = course.look(now, reach, 0.0) else { continue };
            let yaw = seen.pose.yaw_deg;
            let turns = shortest_angle_delta_deg(were.0, yaw) / 0.017;
            if i > 30 {
                worst = worst.max(shortest_angle_delta_deg(yaw_deg, yaw).abs());
                past = past.max(yaw.rem_euclid(360.0) - half_turn(1e9).0);
                hard = hard.max((turns - were.1).abs());
            }
            were = (yaw, turns);
        }
        (worst, if past > 100.0 { 0.0 } else { past }, hard)
    }

    #[test]
    fn a_half_turn_is_seen_as_it_is_and_ends_where_it_does() {
        let (worst, past, hard) = half_turn_seen(&IN_VEHICLE);
        // It was carried on as fast as last heard, and what that was off by came at once: no farther off, but with a jerk.
        let before = half_turn_seen(&Reach { hardest_turn: 0.0, ..IN_VEHICLE });
        // (The car's own turning changes by 16 degrees a second from one look to the next.)
        assert!(worst < 5.0 && past < 2.0 && hard < 32.0, "{worst} off, {past} too far, {hard} at once; {before:?} before");
        assert!(before.2 > 1.2 * hard, "{before:?} before, {:?}", (worst, past, hard));
    }

    #[test]
    fn a_heading_that_is_far_off_is_put_right_at_once_and_one_that_is_right_stays() {
        let to = |nose, right| goes_on_turning(nose, right, 16.0, &IN_VEHICLE);
        assert_eq!(to((0.0, 0.0), (150.0, 0.0, 0.0)), None);
        let (nose, rate) = to((100.0, 90.0), (100.0 + 90.0 * 0.016, 90.0, 0.0)).unwrap();
        assert!((nose - 101.44).abs() < 0.01 && (rate - 90.0).abs() < 0.1, "{nose} {rate}");
        // Over the seam of the circle, the short way.
        let (nose, rate) = to((179.0, 0.0), (-179.0, 0.0, 0.0)).unwrap();
        assert!(rate > 0.0 && (nose > 179.0 || nose < -179.0), "{nose} {rate}");
    }

    #[test]
    fn a_wrong_guess_is_made_good_and_nobody_jumps() {
        // It stops dead between two packets: its game stands still, or it ran into something.
        let mut course = Course::new();
        for (halts, vel, jolt, most) in [(false, 0.1, 0.07, 9.5), (true, 0.0, 0.02, 11.5)] {
            course = Course::new();
            for t in (0..=360u32).step_by(36) {
                course.hear(at(t, 20.0, 0.0), t + 20, &IN_VEHICLE);
            }
            let mut was = course.look(400, &IN_VEHICLE, 0.0).unwrap().pose.pos[0];
            let stands = PoseSnapshot {
                stamp_ms: 396,
                pos: [7.3, 0.0, 5.0],
                vel: [vel, 0.0, 0.0],
                ..Default::default()
            };
            course.hear(stands, 420, &IN_VEHICLE);
            let (mut went, mut far) = (20.0 * 0.016, 0.0f32);
            for now in (416..2_200).step_by(16) {
                let seen = course.look(now, &IN_VEHICLE, 0.0).unwrap();
                let step = seen.pose.pos[0] - was;
                assert!(
                    (step - went).abs() < jolt,
                    "{went} m, then {step} m at {now}, {halts}"
                );
                // The speed it is given is the one that brings it there.
                assert!((seen.mends[0] + seen.pose.vel[0] - step / 0.016).abs() < 0.01);
                (was, went, far) = (seen.pose.pos[0], step, far.max(seen.pose.pos[0]));
            }
            assert!(
                (was - 7.3).abs() < 0.05 && far < most,
                "{was} m, {far} m at the most, {halts}"
            );
            assert_eq!(course.take_jumps(), 0);
        }
        // Far away is there at once.
        course.hear(
            PoseSnapshot {
                stamp_ms: 2_200,
                pos: [90.0, 0.0, 5.0],
                ..Default::default()
            },
            2_210,
            &IN_VEHICLE,
        );
        assert_eq!(
            course.look(2_220, &IN_VEHICLE, 0.0).unwrap().pose.pos[0],
            90.0
        );
        assert_eq!(course.take_jumps(), 1);
    }

    /// The game of who drives stands still for a quarter of a second, says so, and goes on from there.
    #[test]
    fn a_hitch_of_another_pc_is_no_jolt_here() {
        let drives = |t: u32| at(t.min(720) + t.max(970) - 970, 22.0, 0.0);
        let mut packets = std::vec::Vec::new();
        for t in (0..=720u32).chain(970..3_000).filter(|t| t % 36 == 0) {
            packets.push(PoseSnapshot {
                stamp_ms: t,
                ..drives(t)
            });
        }
        packets.push(PoseSnapshot {
            stamp_ms: 800,
            vel: [0.0; 3],
            ..drives(720)
        });
        packets.sort_by_key(|p| p.stamp_ms);
        for (every, jolt) in [(16u32, 0.03), (36, 0.065), (66, 0.065)] {
            let mut slowest = 22.0f32;
            let mut course = Course::new();
            let (mut was, mut went) = (None, None::<f32>);
            for now in (0..3_000u32).step_by(every as usize) {
                let came = now.saturating_sub(every)..now;
                for p in packets.iter().filter(|p| came.contains(&(p.stamp_ms + 40))) {
                    course.hear(*p, p.stamp_ms + 40, &IN_VEHICLE);
                }
                let Some(seen) = course.look(now, &IN_VEHICLE, 0.0).filter(|_| now > 400) else {
                    continue;
                };
                let x = seen.pose.pos[0];
                let step = was.map(|was: f32| x - was);
                if let (Some(step), Some(went)) = (step, went) {
                    assert!(
                        (step - went).abs() <= jolt,
                        "{went} m, then {step} m at {now} of {every}"
                    );
                    assert!(
                        step > -0.05,
                        "it goes backwards: {step} m at {now} of {every}"
                    );
                }
                (was, went) = (Some(x), step);
                slowest = slowest.min(step.map_or(22.0, |s| s * 1_000.0 / every as f32));
                if now > 2_500 {
                    assert!(
                        (x - drives(now).pos[0]).abs() < 0.15,
                        "{x} m at {now} of {every}"
                    );
                }
            }
            // (It stood still in the middle of the street, and set off again as from a light.)
            assert!(slowest > 8.0, "{slowest} m/s at the slowest, of 22");
            assert_eq!(course.take_jumps(), 0);
        }
    }

    /// Who is in a loading is shown where they will be; and who stands at last, and says so again and again, stands.
    #[test]
    fn a_long_halt_and_a_true_stop_end_where_they_do() {
        for (every, ends) in [(250u32, 22.0 * 0.82), (33, 22.0 * 0.82)] {
            let mut course = Course::new();
            for t in (0..=720u32).step_by(36) {
                course.hear(at(t, 22.0, 0.0), t + 20, &IN_VEHICLE);
                course.look(t + 20, &IN_VEHICLE, 0.0);
            }
            let stands = PoseSnapshot { vel: [0.0; 3], ..at(820, 22.0, 0.0) };
            let mut x = 0.0;
            for now in (740..5_000u32).step_by(16) {
                if now >= 840 && (now - 840) % every < 16 {
                    course.hear(PoseSnapshot { stamp_ms: now - 20, ..stands }, now, &IN_VEHICLE);
                }
                x = course.look(now, &IN_VEHICLE, 0.0).unwrap().pose.pos[0];
                if every == 33 && now > 1_400 {
                    assert!((x - ends).abs() < 0.1, "{x} m at {now}, and they stand at {ends}");
                }
            }
            assert!((x - ends).abs() < 0.05, "{x} m, and they are at {ends}");
        }
    }

    #[test]
    fn who_brakes_stands_and_does_not_come_back() {
        let mut course = Course::new();
        for t in (0..=720u32).step_by(36) {
            course.hear(at(t, 6.0, -8.0), t, &ON_FOOT);
        }
        // 0.24 m/s left at 720 ms: at a stand 30 ms later, at 2.25 m.
        for ahead in [30, 60, 90] {
            let seen = course.foreseen_at(720 + ahead, &IN_VEHICLE).unwrap();
            assert!((seen.pos[0] - 2.25).abs() < 0.01, "{:?}", seen.pos);
        }
    }

    #[test]
    fn a_silent_player_slows_down_and_holds() {
        let mut course = Course::new();
        for t in (0..=360u32).step_by(36) {
            course.hear(at(t, 30.0, 0.0), t + 10, &IN_VEHICLE);
        }
        let far = |t: u32| course.foreseen_at(t, &IN_VEHICLE).unwrap();
        // Due after 64 ms; from 104 on they slow down, 9 m further at the most.
        assert!((far(460).pos[0] - 30.0 * 0.46).abs() < 0.01);
        assert!(
            (far(5_000).pos[0] - 30.0 * (0.360 + 0.104 + 0.300)).abs() < 0.05,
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
        let (a, b) = (a.foreseen_at(900, &IN_VEHICLE).unwrap(), b.foreseen_at(900, &IN_VEHICLE).unwrap());
        assert!(vec3_dist(a.pos, b.pos) < 0.01, "{:?} {:?}", a.pos, b.pos);
    }

    /// A word that comes after a newer one, when no more are kept, took the newer one's place.
    #[test]
    fn a_late_word_takes_no_newer_ones_place() {
        let mut course = Course::new();
        let words = (KNOWN as u32 + 4) * 20;
        for t in (0..words).step_by(20).filter(|t| *t != words - 40) {
            course.hear(at(t, 20.0, 0.0), t + 15, &IN_VEHICLE);
        }
        course.hear(at(words - 40, 20.0, 0.0), words, &IN_VEHICLE);
        let last: std::vec::Vec<u32> = course.known.iter().rev().take(4).map(|p| p.stamp_ms).collect();
        assert_eq!(last, [words - 20, words - 40, words - 60, words - 80]);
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

    /// The line gets longer: what it takes is known within three answers, though the best of ten is as it was; and nothing is
    /// known any more of who does not answer.
    #[test]
    fn how_long_a_word_takes_is_what_it_took_lately() {
        let mut clock = PeerClock::default();
        assert_eq!(clock.lately(1_000), None);
        let mut answers = |from: u32, took: &[u32]| {
            for (i, took) in took.iter().enumerate() {
                let asked = from + 1_000 * i as u32;
                assert!(clock.hear(asked, asked + took / 2, asked + took / 2, asked + took));
            }
            clock.clone()
        };
        assert_eq!(answers(1_000, &[40]).lately(1_100), Some((40, 0)));
        assert_eq!(answers(2_000, &[44, 40, 90, 42]).lately(5_100), Some((42, 26)));
        let after = answers(6_000, &[250, 254, 250]);
        assert_eq!((after.lately(8_300).unwrap().0, after.rtt_ms()), (250, Some(40)));
        assert!(after.lately(14_200).is_some() && after.lately(14_300).is_none());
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
