//! Where one of the host's cars, people or aircraft was a moment ago, on the way it truly took. Written for Leonida.
//!
//! The players are shown where they are *now* ([`course`](crate::course)): one meets them, shoots at them, drives beside
//! them, and what is not known yet is foreseen from how they go. The host's streets were as well, and for them that is the
//! worse choice: there are a hundred of them, they brake at every light and turn at every corner, and each time the copy went
//! straight on for as long as the word took and was fetched back.
//!
//! Nobody shoots at a car by where it is at the host's. So these are shown late, by about as long as it takes until the next
//! two words of them are there (a tenth of a second or less), and between two places that were both said: no guess, and
//! nothing to fetch back. How late follows what the line does ([`TruePath::least_late_ms`]), little by little, for it is made up by
//! their going a little slower or faster. Only when nothing came for longer than that are they carried on, and then ever
//! slower: it is the host's game that stands still, or the line, and not the whole street. What was wrong of it is made good
//! as a door with a damper closes, its speed and its place without a step.

use crate::course::fades;
use crate::math_core::{shortest_angle_delta_deg, sqrtf, vec3_add, vec3_len, vec3_scale, vec3_sub, wrap_angle_deg};

/// A place that was said, and when it was so, by this PC's clock.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub stamp_ms: u32,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub yaw_deg: f32,
}

/// One that is known: how much later than was said it is taken to have been, in ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Known {
    said: Place,
    later_ms: f32,
}

impl core::ops::Deref for Known {
    type Target = Place;
    fn deref(&self) -> &Place {
        &self.said
    }
}

/// Where it is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub yaw_deg: f32,
    pub turns_deg_s: f32,
    /// For how long it has been carried on past the last place known, in ms.
    pub guessed_ms: u32,
    /// It is somewhere else than a moment ago, and did not go there: a teleport, a new one by the same number.
    pub put: bool,
}

/// The time a place is said with is off by a millisecond or three: of two places 33 ms apart that is a tenth of the speed,
/// to and fro at each of them. And what this PC takes the host's clock for is put right now and then, by ten at once. How long
/// it was from the one place to the other is told better by how far they are apart and how fast it went; what that differs by,
/// up to so much in ms, is made good by this part at each place. Never more than so much in all.
const TIME_IS_OFF_MS: f32 = 35.0;
const TIME_MENDS: f32 = 0.05;
const TIME_STRAYS_MS: f32 = 60.0;
/// Slower than this, in m/s, a way says nothing of a time.
const TELLS: f32 = 0.3;
/// And of two places less than so many ms apart the way does not say that it went much faster than the host said.
const TELLS_FROM_MS: f32 = 25.0;
/// The speeds are held against the way: of the last dozen words or so. Off by less than this part, they are right. So little
/// of the way said by them, and they say nothing: something that is moved and has no speed of its own.
const SPEEDS_KEPT: f32 = 0.93;
const SPEEDS_RIGHT: f32 = 0.15;
const SPEEDS_MUTE: f32 = 0.15;
/// It takes so much of a way, in metres, to say so.
const SPEEDS_TOLD_BY_M: f32 = 0.3;
/// The places kept: over half a second of a host that says one at each of 60 pictures.
const KNOWN: usize = 40;
/// So many of the last gaps say how late it is to be shown.
const WAITS: usize = 16;
/// Slower than this, in m/s, one stands.
const STANDS: f32 = 0.2;
/// One that stood sets off this long before the first place that says so, at the least: the host says it at its next turn.
const SETS_OFF_MS: f32 = 50.0;
/// Before the line is known.
const FIRST_LATE_MS: f32 = 110.0;
const LEAST_LATE_MS: f32 = 50.0;
const MOST_LATE_MS: f32 = 900.0;
/// A gap that much longer than the usual one was the line's, or the host's game that stood still: one is not shown later
/// from then on for that.
const GAP_OUT: f32 = 2.6;
/// How fast it becomes later, and less late, as a part of the time that passes: a car at 50 km/h goes at 43, or at 52.
const LATER: f32 = 0.15;
const SOONER: f32 = 0.04;
/// The same when it is to be where it is now, for somebody is about to touch it.
const AT_ONCE: f32 = 0.25;
/// How fast that itself changes, a second: at 50 km/h that is felt as 8 m/s², and as 28 before somebody touches it.
const EASES: f32 = 0.3;
const EASES_AT_ONCE: f32 = 2.0;
/// Off by less than this, in ms, it is late enough, or not too late: it does not go to and fro with each word.
const LATE_ENOUGH_MS: f32 = 8.0;
const TOO_LATE_MS: f32 = 15.0;
/// So much of the longest wait is guessed and not waited for.
const GUESSES_MS: f32 = 60.0;
/// It is carried on as it went for this long, and then ever slower, to a third in that time: as the players are
/// (`course.rs`).
const GOES_ON_MS: f32 = 60.0;
const SLOWS_MS: f32 = 300.0;
/// The same of one that is shown where it is now: that is all guessed.
const GOES_ON_AT_ONCE_MS: f32 = 160.0;
/// How stiff the damper is by which what was guessed wrong is made good, per second: most of it is after three of these.
const MENDS: f32 = 14.0;
/// And after a silence, when much of it was: it is not to stand meanwhile.
const MENDS_AFTER: f32 = 4.0;
const SILENCE_MS: f32 = 120.0;
const AFTER_MS: i32 = 1_500;
/// The host says that all of its streets stand when its own game does, from a quarter of a second on. Said of one that went
/// faster than this, in m/s, so long after the word before it, in ms, that is what it is: who brakes says so before.
const HALTS_FROM: f32 = 0.5;
const HALT_AFTER_MS: i32 = 180;
/// Or it says nothing, and goes on from there: longer than this from one place to the next, in ms, by whose speeds it went
/// for less than this part of that.
/// And its first word after that has the time of now: the next is by its way so much later than it says, in ms, or more.
const LATE_BY_MS: f32 = 20.0;
const HUNG_MS: f32 = 90.0;
const HUNG_PART: f32 = 0.8;
/// After so long it is no hitch, and they stand where they were said to.
const LONG_HALT_MS: i32 = 600;
/// Farther than this, in metres, and than it goes in a third of a second, it is not made good but put.
const PUT_M: f32 = 8.0;
/// The hardest that anything brakes or pulls, in m/s².
const PULL: f32 = 9.0;

fn since(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

/// Between two places, or past the last.
#[derive(Clone, Copy, Debug, Default)]
struct Found {
    pos: [f32; 3],
    vel: [f32; 3],
    yaw_deg: f32,
    turns_deg_s: f32,
    guessed_ms: f32,
}

#[derive(Clone, Debug)]
pub struct TruePath {
    /// By their time, the newest last.
    known: [Known; KNOWN],
    len: usize,
    waits: [f32; WAITS],
    waited: usize,
    late_ms: f32,
    /// By how much of the time that passes it becomes later now.
    pace: f32,
    looked_ms: Option<u32>,
    /// How late it is to be shown.
    want_ms: f32,
    at_once: bool,
    off: Off,
    /// The first place after a silence, and that it was put since it was looked at last.
    silent: Option<u32>,
    put: bool,
    /// The host's game stands still: its word for this one, when it said so first, by this PC's clock, and last, by theirs.
    halted: Option<(Place, u32, u32)>,
    /// Its way lately, in metres, and what that would be by its speeds; and the last of those, as it was said.
    went: (f32, f32),
    said_vel: [f32; 3],
}

/// What is drawn besides the path, for it was guessed wrong: how far off, and how fast that changes; and the heading.
#[derive(Clone, Copy, Debug, Default)]
struct Off {
    at: [f32; 3],
    goes: [f32; 3],
    yaw_deg: f32,
    turns: f32,
}

impl Off {
    const NONE: Self = Self { at: [0.0; 3], goes: [0.0; 3], yaw_deg: 0.0, turns: 0.0 };

    /// `s` seconds later, by a damper of `stiff`: neither its place nor its speed makes a step.
    fn goes_on(&mut self, stiff: f32, s: f32) {
        let left = fades(s * 1_000.0, 1_000.0 / stiff);
        let next = |x: f32, v: f32| {
            let c = v + stiff * x;
            ((x + c * s) * left, (v - stiff * c * s) * left)
        };
        for i in 0..3 {
            (self.at[i], self.goes[i]) = next(self.at[i], self.goes[i]);
        }
        (self.yaw_deg, self.turns) = next(self.yaw_deg, self.turns);
    }
}

impl TruePath {
    pub const fn new() -> Self {
        const NOWHERE: Known = Known {
            said: Place { stamp_ms: 0, pos: [0.0; 3], vel: [0.0; 3], yaw_deg: 0.0 },
            later_ms: 0.0,
        };
        Self {
            known: [NOWHERE; KNOWN],
            len: 0,
            waits: [0.0; WAITS],
            waited: 0,
            late_ms: FIRST_LATE_MS,
            pace: 0.0,
            looked_ms: None,
            want_ms: FIRST_LATE_MS,
            at_once: false,
            off: Off::NONE,
            silent: None,
            put: false,
            halted: None,
            went: (0.0, 0.0),
            said_vel: [0.0; 3],
        }
    }

    fn all(&self) -> &[Known] {
        &self.known[..self.len]
    }

    pub fn newest(&self) -> Option<Place> {
        self.all().last().map(|k| k.said)
    }

    /// How much later than was said `place` is taken to have been, which comes after `last`.
    fn later_than_said(last: Option<&Known>, place: &Place) -> f32 {
        let Some(last) = last.filter(|l| !is_elsewhere(l, place)) else { return 0.0 };
        let speeds = (vec3_len(last.vel), vec3_len(place.vel));
        let took = since(place.stamp_ms, last.stamp_ms) as f32;
        if speeds.0.min(speeds.1) < TELLS || took > 200.0 {
            return 0.0;
        }
        let by_the_way = 2_000.0 * vec3_len(vec3_sub(place.pos, last.pos)) / (speeds.0 + speeds.1);
        let off = by_the_way - took;
        // (Another way than its speed has it: that is no fault of the clock.)
        let off = if off.abs() > TIME_IS_OFF_MS { 0.0 } else { off };
        ((last.later_ms + off) * (1.0 - TIME_MENDS)).clamp(-TIME_STRAYS_MS, TIME_STRAYS_MS)
    }

    /// How late it is shown.
    pub const fn late_ms(&self) -> f32 {
        self.late_ms
    }

    /// The places that are known, by their time, and when each is taken to have been.
    pub fn places(&self) -> impl Iterator<Item = (u32, &Place)> {
        self.all().iter().map(|k| (k.stamp_ms.wrapping_add_signed(k.later_ms as i32), &k.said))
    }

    /// Where it was at the host's, as came at `now_ms`. In whatever order they come.
    pub fn hear(&mut self, place: Place, now_ms: u32) {
        if !place.pos.iter().chain(&place.vel).all(|v| v.is_finite()) || !place.yaw_deg.is_finite() {
            return;
        }
        let said_vel = place.vel;
        if self.is_of_a_halt(&place) {
            let first = self.halted.map_or(now_ms, |h| h.1);
            self.halted = Some((place, first, place.stamp_ms));
            return;
        }
        let newer = self.newest().is_none_or(|last| since(place.stamp_ms, last.stamp_ms) > 0);
        let place = if newer { Place { vel: self.speed_by_its_way(&place), ..place } } else { place };
        if newer {
            self.said_vel = said_vel;
        }
        let halted = newer && self.halted.take().is_some() && vec3_len(place.vel) > STANDS;
        let resumes = halted || newer && (self.hung_before(&place) || self.was_said_late(&place));
        if resumes {
            self.silent = Some(now_ms);
        }
        self.keep(place, now_ms, resumes);
    }

    /// How fast it goes at `place`, the newest: as is said, unless its way says otherwise all along.
    fn speed_by_its_way(&mut self, place: &Place) -> [f32; 3] {
        let Some(last) = self.newest().filter(|last| !is_elsewhere(last, place)) else { return place.vel };
        let took = since(place.stamp_ms, last.stamp_ms) as f32;
        let step = vec3_sub(place.pos, last.pos);
        // (Not over a hitch, nor between two words of one moment.)
        if (8.0..80.0).contains(&took) {
            let by_speed = 0.5 * (vec3_len(self.said_vel) + vec3_len(place.vel)) * took * 0.001;
            self.went = (self.went.0 * SPEEDS_KEPT + vec3_len(step), self.went.1 * SPEEDS_KEPT + by_speed);
        }
        let (way, said) = self.went;
        if way.max(said) < SPEEDS_TOLD_BY_M {
            return place.vel;
        }
        if said < SPEEDS_MUTE * way {
            let now = if took >= 8.0 { vec3_scale(step, 1_000.0 / took) } else { last.vel };
            return vec3_scale(vec3_add(last.vel, now), 0.5);
        }
        let part = way / said;
        if (part - 1.0).abs() < SPEEDS_RIGHT { place.vel } else { vec3_scale(place.vel, part.clamp(0.0, 5.0)) }
    }

    /// Whether the host's game stood still between the last place and `place`: it went on by a part of that time alone.
    fn hung_before(&self, place: &Place) -> bool {
        let Some(last) = self.newest() else { return false };
        let took = since(place.stamp_ms, last.stamp_ms) as f32;
        let (a, b) = (vec3_len(last.vel), vec3_len(place.vel));
        let by_the_way = 2_000.0 * vec3_len(vec3_sub(place.pos, last.pos)) / (a + b).max(0.1);
        a.min(b) > HALTS_FROM && took > HUNG_MS && by_the_way < HUNG_PART * took && !is_elsewhere(&last, place)
    }

    /// Whether the last place was said with a time that was not its own: the first one after a hitch is, with that of the
    /// picture that is over at last, and the next one comes at the same time, a tenth of a second further on its way; or, if
    /// that is lost, the one after it.
    fn was_said_late(&self, place: &Place) -> bool {
        let Some(last) = self.newest() else { return false };
        let took = since(place.stamp_ms, last.stamp_ms) as f32;
        let speed = 0.5 * (vec3_len(last.vel) + vec3_len(place.vel));
        let way = vec3_len(vec3_sub(place.pos, last.pos));
        // (Or nearly at the same time, for whatever reason: nothing goes that fast.)
        let first = self.len == 1 && self.silent.is_some() || took < 0.5 * LATE_BY_MS && 1_000.0 * way / speed.max(TELLS) > TIME_IS_OFF_MS;
        speed > TELLS && first && (LATE_BY_MS..400.0).contains(&(1_000.0 * way / speed - took))
    }

    /// Whether `place` is the word of a host whose game stands still, and not of one who does.
    fn is_of_a_halt(&self, place: &Place) -> bool {
        let goes = |last: Place| vec3_len(last.vel) > HALTS_FROM && since(place.stamp_ms, last.stamp_ms) >= HALT_AFTER_MS;
        let again = |h: (Place, u32, u32)| (0..HALT_AFTER_MS).contains(&since(place.stamp_ms, h.2));
        // (Of something that never has a speed it says nothing.)
        let speaks = self.said_vel != [0.0; 3];
        speaks && vec3_len(place.vel) == 0.0 && self.newest().is_some_and(goes) && !self.halted.is_some_and(again)
    }

    /// `resumes`: its game goes on. That it stood until then is not shown: what is before this place is as it goes there.
    fn keep(&mut self, place: Place, now_ms: u32, resumes: bool) {
        let at = self.all().iter().rposition(|p| since(p.stamp_ms, place.stamp_ms) <= 0);
        if at.is_some_and(|i| self.known[i].stamp_ms == place.stamp_ms) || at.is_none() && self.len == KNOWN {
            return;
        }
        self.note_wait(&place, now_ms);
        // (What is drawn does not leap for what is known better now.)
        let drawn = self.looked_ms.and_then(|looked| self.at(looked, self.late_ms));
        let mut at = at.map_or(0, |i| i + 1);
        if resumes {
            (self.len, at) = (0, 0);
        }
        if self.len == KNOWN {
            // (The oldest goes: those before it move up, and not those after it, if it came late.)
            self.known.copy_within(1..at, 0);
            at -= 1;
        } else {
            self.known.copy_within(at..self.len, at + 1);
            self.len += 1;
        }
        self.known[at].said = place;
        // (And of those after it, if it came late.)
        for i in at..self.len {
            let place = self.known[i].said;
            self.known[i].later_ms = Self::later_than_said(i.checked_sub(1).map(|i| &self.known[i]), &place);
        }
        let better = self.looked_ms.and_then(|looked| self.at(looked, self.late_ms));
        if let Some((was, is)) = drawn.zip(better) {
            self.off.at = vec3_add(self.off.at, vec3_sub(was.pos, is.pos));
            self.off.goes = vec3_add(self.off.goes, vec3_sub(was.vel, is.vel));
            self.off.yaw_deg = wrap_angle_deg(self.off.yaw_deg + shortest_angle_delta_deg(is.yaw_deg, was.yaw_deg));
            self.off.turns += was.turns_deg_s - is.turns_deg_s;
            if was.guessed_ms > SILENCE_MS {
                self.silent = Some(now_ms);
            }
            if vec3_len(self.off.at) > PUT_M + 0.33 * vec3_len(is.vel) {
                (self.off, self.put) = (Off::NONE, true);
            }
        }
    }

    /// How long this PC had nothing newer of it, until now: so late it would have had to be shown to be on its path. Not of
    /// one that stood: nothing is said of it for seconds.
    fn note_wait(&mut self, place: &Place, now_ms: u32) {
        let waited = match self.newest() {
            Some(last) if since(place.stamp_ms, last.stamp_ms) <= 0 => return,
            Some(last) if vec3_len(last.vel) > STANDS => since(now_ms, last.stamp_ms),
            _ => since(now_ms, place.stamp_ms) + SETS_OFF_MS as i32,
        };
        self.waits[self.waited % WAITS] = (waited.clamp(0, 5_000)) as f32;
        self.waited += 1;
    }

    /// How late it is to be shown so that the next place is there in time, one lost now and then included.
    fn least_late_ms(&self, frame_ms: f32) -> f32 {
        let n = self.waited.min(WAITS);
        if n == 0 {
            return FIRST_LATE_MS;
        }
        let mut waits = self.waits;
        let waits = &mut waits[..n];
        waits.sort_unstable_by(f32::total_cmp);
        let usual = waits[n / 2];
        let longest = waits.iter().rev().copied().find(|w| *w <= GAP_OUT * usual + 20.0).unwrap_or(usual);
        // (Half a picture of this game, for it looks only so often. And for the longest it need not wait to the end: carried
        // on for a few hundredths of a second it is as good as there.)
        let waits = usual.max(longest - GUESSES_MS);
        (waits + 0.5 * frame_ms.min(60.0) + 5.0).clamp(LEAST_LATE_MS, MOST_LATE_MS)
    }

    /// Goes on to be `want` ms late, for `ms`: neither faster than it may nor beginning or ending at once.
    fn follow(&mut self, want: f32, ms: f32) {
        let (sooner, eases) = if self.at_once { (AT_ONCE, EASES_AT_ONCE) } else { (SOONER, EASES) };
        let off = want - self.late_ms;
        // (As fast as it can still end in time.)
        let ends = sqrtf(2.0 * eases * off.abs() * 0.001);
        let to = if off < 0.0 { -ends.min(sooner) } else { ends.min(LATER) };
        let step = eases * ms * 0.001;
        self.pace += (to - self.pace).clamp(-step, step);
        let next = self.late_ms + self.pace * ms;
        if off * (want - next) <= 0.0 && off.abs() < 1.0 {
            (self.late_ms, self.pace) = (want, 0.0);
        } else {
            self.late_ms = next.max(0.0);
        }
    }

    /// Where it is shown at `now_ms`. `at_once`: where it is by now, as well as that can be told, for somebody is about to
    /// touch it.
    pub fn look(&mut self, now_ms: u32, at_once: bool) -> Option<Seen> {
        self.newest()?;
        if let Some((place, first, _)) = self.halted
            && since(now_ms, first) > LONG_HALT_MS
        {
            self.halted = None;
            self.keep(place, now_ms, false);
        }
        let passed = self.looked_ms.map(|was| since(now_ms, was).clamp(0, 250) as f32);
        let least = self.least_late_ms(passed.unwrap_or(16.0));
        if passed.is_none() || least > self.want_ms + LATE_ENOUGH_MS || least < self.want_ms - TOO_LATE_MS {
            self.want_ms = least;
        }
        let want = if at_once { 0.0 } else { self.want_ms };
        let was_late = self.late_ms;
        self.at_once = at_once;
        match passed {
            Some(ms) => self.follow(want, ms),
            None => self.late_ms = want,
        }
        let mut put = core::mem::take(&mut self.put);
        if let Some(was) = self.looked_ms {
            let there = |now: u32, late: f32, p: &Known| since(now, p.stamp_ms) as f32 - p.later_ms >= late;
            put |= self.all().windows(2).any(|w| {
                !there(was, was_late, &w[1]) && there(now_ms, self.late_ms, &w[1]) && is_elsewhere(&w[0], &w[1])
            });
        }
        self.looked_ms = Some(now_ms);
        let found = self.at(now_ms, self.late_ms)?;
        let after = self.silent.is_some_and(|at| since(now_ms, at) < AFTER_MS);
        if put {
            self.off = Off::NONE;
        } else {
            self.off.goes_on(if after { MENDS_AFTER } else { MENDS }, passed.unwrap_or(0.0) * 0.001);
        }
        // (How fast it goes as shown: the time of the path goes a little slower or faster while it becomes later or less.)
        let pace = 1.0 - self.pace;
        Some(Seen {
            pos: vec3_add(found.pos, self.off.at),
            vel: vec3_add(vec3_scale(found.vel, pace), self.off.goes),
            yaw_deg: wrap_angle_deg(found.yaw_deg + self.off.yaw_deg),
            turns_deg_s: found.turns_deg_s * pace + self.off.turns,
            guessed_ms: found.guessed_ms as u32,
            put,
        })
    }

    /// Where it was `late_ms` before `now_ms`.
    fn at(&self, now_ms: u32, late_ms: f32) -> Option<Found> {
        let all = self.all();
        let first = all.first()?;
        // How long after each place that was.
        let after = |p: &Known| since(now_ms, p.stamp_ms) as f32 - p.later_ms - late_ms;
        let Some(i) = all.iter().rposition(|p| after(p) >= 0.0) else {
            // (Not on the way yet that is known of it: as it came.)
            let ago = after(first).max(-250.0) * 0.001;
            return Some(Found { pos: vec3_add(first.pos, vec3_scale(first.vel, ago)), vel: first.vel, yaw_deg: first.yaw_deg, ..Found::default() });
        };
        let a = &all[i];
        let Some(b) = all.get(i + 1) else { return Some(self.carried_on(i, after(a))) };
        if is_elsewhere(a, b) {
            return Some(self.carried_on(i, after(a)));
        }
        Some(self.between(i, a, b, after(a)))
    }

    /// Past place `i`, by `ms`.
    fn carried_on(&self, i: usize, ms: f32) -> Found {
        let last = &self.all()[i];
        let before = i.checked_sub(1).map(|i| &self.all()[i]).filter(|b| !is_elsewhere(b, last));
        let goes_on = if self.at_once { GOES_ON_AT_ONCE_MS } else { GOES_ON_MS };
        let over = (ms - goes_on).max(0.0);
        let left = fades(over, SLOWS_MS);
        let s = (ms.min(goes_on) + SLOWS_MS * (1.0 - left)) * 0.001;
        let speed = vec3_len(last.vel);
        let mut found = Found { pos: last.pos, yaw_deg: last.yaw_deg, guessed_ms: ms, ..Found::default() };
        if speed <= STANDS {
            return found;
        }
        // As its speed was changing: who brakes is not carried past where they stand.
        let mut pull = [0.0; 3];
        let mut turns = 0.0;
        if let Some(b) = before {
            let gap = since(last.stamp_ms, b.stamp_ms) as f32 * 0.001;
            if (0.015..0.3).contains(&gap) {
                pull = vec3_scale(vec3_sub(last.vel, b.vel), 1.0 / gap);
                let hard = vec3_len(pull);
                if hard > PULL {
                    pull = vec3_scale(pull, PULL / hard);
                }
                turns = (shortest_angle_delta_deg(b.yaw_deg, last.yaw_deg) / gap).clamp(-120.0, 120.0);
            }
        }
        let along = (0..3).map(|c| pull[c] * last.vel[c]).sum::<f32>() / speed;
        let stands_after = if along < 0.0 { speed / -along } else { f32::MAX };
        let s = s.min(stands_after);
        let vel = vec3_add(last.vel, vec3_scale(pull, s));
        found.pos = vec3_add(last.pos, vec3_scale(vec3_add(last.vel, vel), 0.5 * s));
        found.vel = vec3_scale(vel, left);
        found.yaw_deg = wrap_angle_deg(last.yaw_deg + turns * s);
        found.turns_deg_s = turns * left;
        found
    }

    /// Between places `a`, number `i`, and `b`, `ms` after the first.
    fn between(&self, i: usize, a: &Known, b: &Known, ms: f32) -> Found {
        let span = (since(b.stamp_ms, a.stamp_ms) as f32 + b.later_ms - a.later_ms).max(1.0);
        let way = vec3_sub(b.pos, a.pos);
        let far = vec3_len(way);
        let (va, vb) = (vec3_len(a.vel), vec3_len(b.vel));
        // One that stood until it set off, or came to a stand and stood: how long it truly went, for nothing was said of the
        // rest. (From rest, or to it, a way takes twice as long as at the speed at its other end.)
        let took = |v: f32| (2_000.0 * far / v.max(0.1)).clamp(SETS_OFF_MS.min(span), span);
        let (starts, goes) = match (va <= STANDS, vb <= STANDS) {
            (true, true) => (span - span.min(200.0), span.min(200.0)),
            (true, false) => (span - took(vb), took(vb)),
            (false, true) => (0.0, took(va)),
            (false, false) => (0.0, span),
        };
        let u = ((ms - starts) / goes).clamp(0.0, 1.0);
        let s = goes * 0.001;
        // (At either end it goes as it does there: taken for one that stands, it was thrown on by what that seemed to be off.)
        let moves = ms >= starts && ms <= starts + goes;
        // The curve that leaves the one as it goes there and comes to the other as it goes there; unless the speeds do not
        // say how it went (a car that is not in the title's physics): then how it goes on before and after.
        let (mut from, mut to) = (vec3_scale(a.vel, s), vec3_scale(b.vel, s));
        let odd = vec3_len(vec3_sub(way, vec3_scale(vec3_add(from, to), 0.5)));
        if odd > 0.3 * far + 0.12 {
            let all = self.all();
            let whole = |x: Option<&Known>, y: Option<&Known>| {
                let (x, y) = x.zip(y)?;
                let ms = since(y.stamp_ms, x.stamp_ms) as f32;
                (ms > 1.0 && ms < 4.0 * span && !is_elsewhere(x, y)).then(|| vec3_scale(vec3_sub(y.pos, x.pos), goes / ms))
            };
            from = whole(i.checked_sub(1).map(|i| &all[i]), Some(b)).unwrap_or(way);
            to = whole(Some(a), all.get(i + 2)).unwrap_or(way);
        }
        let (u2, u3) = (u * u, u * u * u);
        let mut found = Found::default();
        for c in 0..3 {
            found.pos[c] = a.pos[c] + (u3 - 2.0 * u2 + u) * from[c] + (3.0 * u2 - 2.0 * u3) * way[c] + (u3 - u2) * to[c];
            let speed = (3.0 * u2 - 4.0 * u + 1.0) * from[c] + (6.0 * u - 6.0 * u2) * way[c] + (3.0 * u2 - 2.0 * u) * to[c];
            found.vel[c] = if moves { speed / s } else { 0.0 };
        }
        // (The first word after a hitch has the time of the picture that is over at last, and the next one comes a millisecond
        // after that: the hand's breadth between the two was gone at 30 m/s, by who braked and nearly stood.)
        let (speed, most) = (vec3_len(found.vel), 1.5 * va.max(vb) + 1.0);
        if goes < TELLS_FROM_MS && speed > most {
            found.vel = vec3_scale(found.vel, most / speed);
        }
        let turned = shortest_angle_delta_deg(a.yaw_deg, b.yaw_deg);
        let (left, comes) = (self.turning_at(i, turned, goes), self.turning_at(i + 1, turned, goes));
        let yaw = (u3 - 2.0 * u2 + u) * left + (3.0 * u2 - 2.0 * u3) * turned + (u3 - u2) * comes;
        found.yaw_deg = wrap_angle_deg(a.yaw_deg + yaw);
        let turns = (3.0 * u2 - 4.0 * u + 1.0) * left + (6.0 * u - 6.0 * u2) * turned + (3.0 * u2 - 2.0 * u) * comes;
        found.turns_deg_s = if moves { turns / s } else { 0.0 };
        found
    }

    /// How far it turns in `span_ms` as it does at place `i`: the mean of before and after, none where it turns back, and no
    /// more than three times `turned`, what it turns on the way looked at.
    fn turning_at(&self, i: usize, turned: f32, span_ms: f32) -> f32 {
        let all = self.all();
        let part = |x: Option<&Known>, y: Option<&Known>| {
            let (x, y) = x.zip(y)?;
            let ms = since(y.stamp_ms, x.stamp_ms) as f32;
            (ms > 1.0 && ms < 4.0 * span_ms).then(|| shortest_angle_delta_deg(x.yaw_deg, y.yaw_deg) * span_ms / ms)
        };
        let before = part(i.checked_sub(1).map(|i| &all[i]), all.get(i));
        let after = part(all.get(i), all.get(i + 1));
        let mean = match (before, after) {
            (Some(b), Some(a)) if a * b > 0.0 => 0.5 * (a + b),
            (Some(_), Some(_)) => 0.0,
            _ => turned,
        };
        if mean * turned <= 0.0 { 0.0 } else { mean.clamp(-3.0 * turned.abs(), 3.0 * turned.abs()) }
    }
}

impl Default for TruePath {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether nothing drives from `a` to `b` in that time: it was put there.
fn is_elsewhere(a: &Place, b: &Place) -> bool {
    let s = since(b.stamp_ms, a.stamp_ms).max(0) as f32 * 0.001;
    let fast = vec3_len(a.vel).max(vec3_len(b.vel));
    let far = vec3_len(vec3_sub(b.pos, a.pos));
    // (One that stood may have gone for all of a silence of seconds: as far as it could from rest.)
    far > 4.0 + 1.6 * fast * s + 6.0 * s.min(2.0) * s.min(2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// Where something is after `s` seconds, how it goes and where it heads.
    type Truth = fn(f32) -> ([f32; 3], [f32; 3], f32);

    /// At 14 m/s, brakes with 8 m/s² at 2 s, stands from 3.75 s to 5 s, and sets off with 4 m/s².
    fn at_a_light(s: f32) -> ([f32; 3], [f32; 3], f32) {
        let stands = 28.0 + 14.0 * 14.0 / 16.0;
        let (y, v) = match s {
            ..2.0 => (14.0 * s, 14.0),
            ..3.75 => (28.0 + 14.0 * (s - 2.0) - 4.0 * (s - 2.0) * (s - 2.0), 14.0 - 8.0 * (s - 2.0)),
            ..5.0 => (stands, 0.0),
            _ => (stands + 2.0 * (s - 5.0) * (s - 5.0), 4.0 * (s - 5.0)),
        };
        ([3.0, y, 5.0], [0.0, v, 0.0], 0.0)
    }

    /// Straight on at 80 m/s.
    fn flies(s: f32) -> ([f32; 3], [f32; 3], f32) {
        ([80.0 * s, 0.0, 200.0], [80.0, 0.0, 0.0], -90.0)
    }

    struct Line {
        every_ms: u32,
        takes_ms: u32,
        jitter_ms: u32,
        /// One of so many is lost.
        loses: u32,
    }

    const GOOD: Line = Line { every_ms: 40, takes_ms: 13, jitter_ms: 8, loses: 20 };

    /// A number that looks like chance.
    fn draws(state: &mut u32) -> u32 {
        *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *state >> 8
    }

    /// Looked at 60 times a second for `secs`: the time, what is shown, and how late.
    fn watch(truth: Truth, line: &Line, secs: u32, mut quiet: impl FnMut(u32) -> bool) -> Vec<(u32, Seen, f32)> {
        let (mut path, mut dice, mut seen) = (TruePath::new(), 7u32, Vec::new());
        let (mut next, mut on_the_way) = (0u32, Vec::new());
        for ms in 0..secs * 1_000 {
            if ms == next {
                next += line.every_ms - 10 + draws(&mut dice) % 21;
                let (pos, vel, yaw_deg) = truth(ms as f32 * 0.001);
                let takes = line.takes_ms + draws(&mut dice) % (line.jitter_ms + 1);
                if draws(&mut dice) % line.loses != 0 && !quiet(ms) {
                    on_the_way.push((ms + takes, Place { stamp_ms: ms + 90_000, pos, vel, yaw_deg }));
                }
            }
            if ms % 17 == 0 {
                on_the_way.retain(|(there, place)| {
                    if *there <= ms {
                        path.hear(*place, ms + 90_000);
                    }
                    *there > ms
                });
                if let Some(is) = path.look(ms + 90_000, false) {
                    seen.push((ms, is, path.late_ms()));
                }
            }
        }
        seen
    }

    /// The most it is off from where it was as late as it is shown, and the hardest change of its speed between two looks.
    fn worst(seen: &[(u32, Seen, f32)], truth: Truth, from: u32) -> (f32, f32) {
        let seen: Vec<_> = seen.iter().filter(|s| s.0 >= from).collect();
        let off = seen.iter().map(|(ms, is, late)| vec3_len(vec3_sub(is.pos, truth((*ms as f32 - late) * 0.001).0)));
        let speed = |w: &[&(u32, Seen, f32)]| vec3_scale(vec3_sub(w[1].1.pos, w[0].1.pos), 1_000.0 / (w[1].0 - w[0].0) as f32);
        let hard = seen.windows(3).map(|w| vec3_len(vec3_sub(speed(&w[1..]), speed(&w[..2]))));
        (off.fold(0.0, f32::max), hard.fold(0.0, f32::max))
    }

    #[test]
    fn a_car_at_a_light_is_shown_as_it_braked_and_as_it_set_off() {
        let seen = watch(at_a_light, &GOOD, 8, |_| false);
        let (off, hard) = worst(&seen, at_a_light, 500);
        // (It never goes past where it stood, which is what was seen of every car at every light.)
        let past = seen.iter().filter(|s| s.0 < 5_000).map(|s| s.1.pos[1] - (28.0 + 12.25)).fold(f32::MIN, f32::max);
        assert!(off < 0.12 && past < 0.03 && hard < 1.0, "{off} m off, {past} m past the line, {hard} m/s at once");
        let late = seen.iter().filter(|s| s.0 > 1_000).map(|s| s.2).fold(0.0, f32::max);
        assert!((60.0..190.0).contains(&late), "{late} ms late at the most");
    }

    #[test]
    fn an_aircraft_is_on_its_way_at_any_speed() {
        let (off, hard) = worst(&watch(flies, &GOOD, 6, |_| false), flies, 500);
        assert!(off < 0.4 && hard < 5.0, "{off} m off, {hard} m/s at once");
    }

    #[test]
    fn in_a_silence_it_goes_on_slows_down_and_stands_and_never_leaps() {
        // Nothing for a second and a half, and then the car is thirty metres on.
        let seen = watch(|s| ([0.0, 20.0 * s, 0.0], [0.0, 20.0, 0.0], 0.0), &GOOD, 6, |ms| (2_000..3_500).contains(&ms));
        let speed = |ms: u32| seen.iter().find(|s| s.0 >= ms).unwrap().1.vel[1];
        assert!(speed(1_900) > 18.0 && speed(2_250) > 10.0 && speed(3_300) < 0.6, "{} {} {}", speed(1_900), speed(2_250), speed(3_300));
        let went = seen.iter().filter(|s| (2_100..3_400).contains(&s.0)).map(|s| s.1.pos[1]).fold(0.0, f32::max);
        assert!(went < 47.5, "it was at 40 m when the last was heard, and is shown at {went}");
        assert!(seen.windows(2).all(|w| w[1].1.pos[1] >= w[0].1.pos[1] - 0.02), "it never goes back");
        // Too far to be driven there: it is put, once.
        assert_eq!(seen.iter().filter(|s| s.1.put).count(), 1);
        assert!((seen.last().unwrap().1.pos[1] - 20.0 * 5.9).abs() < 4.0);
    }

    /// The host's game stands still for a third of a second, and says so for all of its streets, as it does from 250 ms on.
    #[test]
    fn a_hitch_of_the_hosts_does_not_stop_its_street() {
        // The car goes 14 m/s, and not at all from 2.0 to 2.33 s.
        let went = |ms: u32| 0.014 * (ms.min(2_000) + ms.max(2_330) - 2_330) as f32;
        for long in [false, true] {
            let mut path = TruePath::new();
            let (mut slowest, mut was, mut last) = (14.0f32, 0.0f32, 0.0);
            for ms in 0..5_000u32 {
                let at = |stamp_ms: u32, v: f32| Place { stamp_ms, pos: [0.0, went(stamp_ms), 0.0], vel: [0.0, v, 0.0], yaw_deg: 0.0 };
                let hangs = (2_000..2_330).contains(&(ms - ms.min(20))) || long && ms > 2_000;
                if ms % 33 == 20 && !hangs {
                    path.hear(at(ms - 20, 14.0), ms);
                }
                if ms == 2_270 || long && ms == 3_270 {
                    let stands = Place { stamp_ms: ms - 20, pos: [0.0, went(2_000), 0.0], vel: [0.0; 3], yaw_deg: 0.0 };
                    path.hear(stands, ms);
                }
                if ms % 16 == 0 && ms >= 32 {
                    let is = path.look(ms, false).unwrap().pos[1];
                    if ms > 500 && !long {
                        slowest = slowest.min((is - was) / 0.016);
                    }
                    assert!(ms < 200 || is >= was - if long { 0.2 } else { 0.0 }, "it goes back from {was} to {is} at {ms}");
                    (last, was) = (is, is);
                }
            }
            assert!(slowest > 5.0, "{slowest} m/s at the slowest");
            let ends = if long { went(2_000) } else { went(4_990) - 0.014 * path.late_ms() };
            assert!((last - ends).abs() < 0.3, "{last} m, and it is at {ends}");
        }
    }

    /// Its game stands still for a quarter of a second and says nothing: it goes on from there, a tenth of a second further.
    #[test]
    fn a_hitch_without_a_word_is_no_stop_either() {
        let went = |ms: u32| 0.014 * if ms <= 2_000 { ms } else { (ms.max(2_260) - 160).min(ms) } as f32;
        let mut path = TruePath::new();
        let mut seen = Vec::new();
        for ms in 0..5_000u32 {
            let at = ms.wrapping_sub(20);
            if ms % 33 == 20 && !(2_001..2_260).contains(&at) {
                path.hear(Place { stamp_ms: at, pos: [0.0, went(at), 0.0], vel: [0.0, 14.0, 0.0], yaw_deg: 0.0 }, ms);
            }
            if ms % 16 == 0 && ms > 500 {
                seen.push(path.look(ms, false).unwrap().pos[1]);
            }
        }
        let speeds: Vec<f32> = seen.windows(2).map(|w| (w[1] - w[0]) / 0.016).collect();
        let slowest = speeds.iter().copied().fold(14.0, f32::min);
        let hardest = speeds.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        // (It was thrown on again by 3.7 m/s from one picture to the next.)
        assert!(slowest > 7.0 && hardest < 1.0, "{slowest} m/s at the slowest, {hardest} at once");
        assert!((seen.last().unwrap() - (went(4_992) - 0.014 * path.late_ms())).abs() < 0.1);
    }

    /// The first word after the hitch has the time of now, though it is where the car was before it; the next the same time,
    /// a tenth of a second on. Or that one is lost.
    #[test]
    fn a_hitch_whose_first_word_is_said_late_is_no_leap() {
        for lost in [false, true] {
            let mut path = TruePath::new();
            let mut words: Vec<(u32, u32)> = (0..2_000).step_by(33).map(|ms| (ms, ms)).collect();
            // (When it was said to be, and how far it was by then, in ms of its way: it stood still for 160 of them.)
            words.push((2_290, 1_998));
            words.extend((!lost).then_some((2_291, 2_098)));
            words.extend((2_324..5_000).step_by(33).map(|ms| (ms, ms - 193)));
            let mut speeds = Vec::new();
            let (mut was, mut next) = (0.0, 0);
            for ms in 0..5_000u32 {
                while next < words.len() && words[next].0 + 20 <= ms {
                    let (stamp_ms, far) = words[next];
                    path.hear(Place { stamp_ms, pos: [0.0, 0.08 * far as f32, 0.0], vel: [0.0, 80.0, 0.0], yaw_deg: 0.0 }, ms);
                    next += 1;
                }
                if ms % 16 == 0 && ms > 400 {
                    let is = path.look(ms, false).unwrap().pos[1];
                    speeds.push((is - was) / 0.016);
                    was = is;
                }
            }
            let hardest = speeds.windows(2).skip(20).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            // (An aircraft: it was thrown there, by 585 m/s from one picture to the next.)
            assert!(hardest < 6.0, "{hardest} m/s from one picture to the next, lost: {lost}");
        }
    }

    /// The speeds that are said are half as much again as they are, or less, or none at all: it goes as its places do.
    /// The host's game stands still for a quarter of a second while the car brakes and is about to stand. Its first word after
    /// that has the time of the picture that is over at last, and the next one, of 30 to 60 ms later, comes a millisecond after
    /// it. Each way for a picture of this game to fall on that is tried: in the one that fell between the two the car leapt
    /// ahead, and stood.
    #[test]
    fn who_brakes_through_a_hitch_does_not_leap() {
        let pull = 9.0;
        let mut worst = (0.0f32, 0u32, 0.0f32);
        for phase in 0..40u32 {
            // How fast it goes still as its game goes on.
            for left in [0.3f32, 0.45, 0.6, 0.9, 1.5, 3.0] {
                let to_go = |s: f32| { let v = (left - pull * s).max(0.0); (-(left * left - v * v) / (2.0 * pull), v) };
                let mut path = TruePath::new();
                // (By the title's time: it does not go on in a hitch, and this PC's does.)
                let mut words: Vec<(u32, u32, f32)> = (0..20u32).map(|i| (1_000 + 33 * i, 1_000 + 33 * i, -0.033 * (19 - i) as f32 - 0.02)).collect();
                let hitch = 1_000 + 33 * 19 + 260;
                words.extend([(hitch, hitch, 0.0), (hitch + 33, hitch + 1, 0.055)]);
                words.extend((2..14u32).map(|i| (hitch + 33 * i, hitch + 33 * (i - 1), 0.055 + 0.033 * (i - 1) as f32)));
                let mut words = words.into_iter().map(|(came, stamp_ms, s)| {
                    let (y, v) = to_go(s);
                    (came + 20, Place { stamp_ms, pos: [0.0, -y, 0.0], vel: [0.0, v, 0.0], yaw_deg: 0.0 })
                }).peekable();
                // (The car goes at the speed that is said for it, as in the title: that is where a leap comes from.)
                let mut before: Option<(u32, f32)> = None;
                for ms in (1_100 + phase..2_300).step_by(17) {
                    while let Some((_, place)) = words.next_if(|w| w.0 <= ms) {
                        path.hear(place, ms);
                    }
                    let Some(is) = path.look(ms, false) else { continue };
                    let v = is.vel[1];
                    if let Some((_, was)) = before.filter(|_| ms > 1_400)
                        && (v - was).abs() > worst.0
                    {
                        worst = ((v - was).abs(), phase, left);
                    }
                    before = Some((ms, v));
                }
            }
        }
        assert!(worst.0 < 3.0, "by {} m/s from one picture to the next, looked at from {} ms on, with {} m/s left", worst.0, worst.1, worst.2);
    }

    #[test]
    fn a_speed_that_is_said_wrong_is_seen_through() {
        for part in [1.5f32, 0.6, 0.0] {
            let mut path = TruePath::new();
            let (mut dice, mut said, mut seen) = (5u32, 0u32, Vec::new());
            for ms in 1_000..9_000u32 {
                if ms % 33 == 0 && draws(&mut dice) % 20 != 0 {
                    said = (ms - 2 + draws(&mut dice) % 5).max(said + 1);
                    let vel = [0.0, 14.0 * part, 0.0];
                    path.hear(Place { stamp_ms: said, pos: [0.0, 0.014 * ms as f32, 0.0], vel, yaw_deg: 0.0 }, ms + 15);
                }
                if ms % 17 == 0 && let Some(is) = path.look(ms + 15, false) {
                    seen.push(is.pos[1]);
                }
            }
            let steps: Vec<f32> = seen.windows(2).skip(60).map(|w| (w[1] - w[0]) / 0.017).collect();
            let hardest = steps.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(hardest < 1.6, "{hardest} m/s from one picture to the next, {part} of its speed said");
        }
    }

    /// What this PC takes the host's clock for is put right by up to fifteen milliseconds, once a second, and the car goes on.
    #[test]
    fn a_clock_put_right_is_not_felt() {
        for every in [16u32, 33] {
            let mut path = TruePath::new();
            let (mut dice, mut shift, mut said) = (11u32, 0i32, 0u32);
            let mut seen = Vec::new();
            for ms in 1_000..12_000u32 {
                if ms % 1_000 == 0 {
                    shift = draws(&mut dice) as i32 % 31 - 15;
                }
                if ms % every == 0 {
                    // (As it is heard: never before the word before it.)
                    said = ms.wrapping_add_signed(shift).max(said + 1);
                    path.hear(Place { stamp_ms: said, pos: [0.0, 0.014 * ms as f32, 0.0], vel: [0.0, 14.0, 0.0], yaw_deg: 0.0 }, ms + 15);
                }
                if ms % 17 == 0 && let Some(is) = path.look(ms + 15, false) {
                    seen.push(is.pos[1]);
                }
            }
            let steps: Vec<f32> = seen.windows(2).skip(40).map(|w| (w[1] - w[0]) / 0.017).collect();
            let hardest = steps.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            // (It was thrown on by 21 m/s.)
            assert!(hardest < 1.0, "{hardest} m/s from one picture to the next, a word every {every} ms");
        }
    }

    /// A word that comes after a newer one, when no more are kept: the newer is kept as well.
    #[test]
    fn a_late_word_takes_no_newer_ones_place() {
        let mut path = TruePath::new();
        let place = |ms: u32| Place { stamp_ms: ms, pos: [0.0, 0.01 * ms as f32, 0.0], vel: [0.0, 10.0, 0.0], yaw_deg: 0.0 };
        let words = (KNOWN as u32 + 5) * 20;
        (0..words).step_by(20).filter(|ms| *ms != words - 40).for_each(|ms| path.hear(place(ms), ms + 15));
        path.hear(place(words - 40), words);
        let last: Vec<u32> = path.all().iter().rev().take(4).map(|p| p.stamp_ms).collect();
        assert_eq!(last, [words - 20, words - 40, words - 60, words - 80]);
    }

    #[test]
    fn a_place_far_off_is_put_and_not_driven_to() {
        let jumps: Truth = |s| if s < 2.0 { ([0.0, 10.0 * s, 0.0], [0.0, 10.0, 0.0], 0.0) } else { ([300.0, 10.0 * s, 0.0], [0.0, 10.0, 0.0], 90.0) };
        let seen = watch(jumps, &GOOD, 4, |_| false);
        assert_eq!(seen.iter().filter(|s| s.1.put).count(), 1);
        assert!(seen.iter().all(|s| s.1.pos[0] < 0.1 || s.1.pos[0] > 299.9), "nowhere in between");
        assert!(seen.iter().all(|s| vec3_len(s.1.vel) < 12.0), "nor fast");
    }

    #[test]
    fn one_that_stood_sets_off_when_it_did_and_not_seconds_before() {
        let mut path = TruePath::new();
        let place = |stamp_ms: u32, y: f32, v: f32| Place { stamp_ms, pos: [0.0, y, 0.0], vel: [0.0, v, 0.0], yaw_deg: 0.0 };
        path.hear(place(10_000, 0.0, 0.0), 10_020);
        for ms in (10_020..15_000).step_by(16) {
            assert_eq!(path.look(ms, false).unwrap().pos[1], 0.0);
        }
        // With 4 m/s² from 14.95 s on: said at 15.00, the next is lost, and at 15.08.
        let true_y = |ms: f32| 2.0 * (ms - 14_950.0).max(0.0).powi(2) * 1e-6;
        let mut last = 0.0;
        for ms in 15_000..15_200u32 {
            for at in [15_000, 15_080] {
                if ms == at + 20 {
                    path.hear(place(at, true_y(at as f32), 0.004 * (at as f32 - 14_950.0)), ms);
                }
            }
            if ms % 16 == 0 {
                let y = path.look(ms, false).unwrap().pos[1];
                let off = y - true_y(ms as f32 - path.late_ms());
                assert!(y >= last && off.abs() < 0.012, "{off} m off at {ms}");
                last = y;
            }
        }
        assert!(path.late_ms() < 200.0, "it is no later for having stood: {}", path.late_ms());
    }

    #[test]
    fn in_whatever_order_they_come_and_twice_it_is_the_same() {
        let place = |ms: u32| {
            let (pos, vel, yaw_deg) = flies(ms as f32 * 0.001);
            Place { stamp_ms: ms, pos, vel, yaw_deg }
        };
        let (mut there, mut mixed) = (TruePath::new(), TruePath::new());
        [0, 40, 80, 120, 160].iter().for_each(|ms| there.hear(place(*ms), 200));
        [80, 0, 80, 160, 40, 120, 0].iter().for_each(|ms| mixed.hear(place(*ms), 200));
        assert_eq!(there.all(), mixed.all());
    }

    /// The time of each word is off by up to two milliseconds, as a clock in whole ones that is read a little late.
    #[test]
    fn a_clock_that_trembles_does_not_make_a_car_tremble() {
        let mut path = TruePath::new();
        let (mut dice, mut seen) = (3u32, Vec::new());
        for ms in 1_000..5_000u32 {
            if ms % 33 == 0 {
                let said = ms - 2 + draws(&mut dice) % 5;
                path.hear(Place { stamp_ms: said, pos: [0.0, 0.02 * ms as f32, 0.0], vel: [0.0, 20.0, 0.0], yaw_deg: 0.0 }, ms + 15);
            }
            if ms % 16 == 0 && let Some(is) = path.look(ms + 15, false) {
                seen.push(is.pos[1]);
            }
        }
        let steps: Vec<f32> = seen.windows(2).skip(40).map(|w| (w[1] - w[0]) / 0.016).collect();
        let hardest = steps.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        // (It was 4.4 m/s from one picture to the next.)
        assert!(hardest < 0.7, "{hardest} m/s from one picture to the next");
        assert!(steps.iter().all(|v| (17.5..22.5).contains(v)));
    }

    #[test]
    fn who_is_about_to_be_touched_is_brought_to_now_and_back_without_a_leap() {
        let mut path = TruePath::new();
        let mut seen = Vec::new();
        for ms in 0..4_000u32 {
            if ms % 40 == 0 && ms >= 20 {
                let at = ms - 20;
                path.hear(Place { stamp_ms: at, pos: [0.0, 0.014 * at as f32, 0.0], vel: [0.0, 14.0, 0.0], yaw_deg: 0.0 }, ms);
            }
            if ms % 16 == 0 && let Some(is) = path.look(ms, (1_000..2_500).contains(&ms)) {
                seen.push((ms, is.pos[1], 0.014 * ms as f32));
            }
        }
        let behind = |ms: u32| seen.iter().find(|s| s.0 >= ms).map(|s| s.2 - s.1).unwrap();
        assert!(behind(990) > 0.8 && behind(1_500).abs() < 0.1 && behind(2_400).abs() < 0.1 && behind(3_900) > 0.8);
        let steps: Vec<f32> = seen.windows(2).skip(10).map(|w| (w[1].1 - w[0].1) / 0.016).collect();
        assert!(steps.iter().all(|v| (11.0..20.0).contains(v)), "it goes no slower than 11 m/s and no faster than 20");
    }

    #[test]
    fn a_corner_is_turned_and_not_cut() {
        // At 7 m/s, a quarter turn of 6 m radius in 1.35 s, the nose with it.
        let corner: Truth = |s| {
            let (radius, v) = (6.0f32, 7.0f32);
            let turn = ((s - 1.0).max(0.0) * v / radius).min(core::f32::consts::FRAC_PI_2);
            let beyond = (s - 1.0 - core::f32::consts::FRAC_PI_2 * radius / v).max(0.0) * v;
            let (sin, cos) = turn.sin_cos();
            let pos = [-(radius - radius * cos) - beyond, (s.min(1.0) - 1.0) * v + radius * sin, 0.0];
            (pos, [-v * sin, v * cos, 0.0], turn.to_degrees())
        };
        let seen = watch(corner, &GOOD, 4, |_| false);
        let (off, _) = worst(&seen, corner, 500);
        let nose = seen.iter().filter(|s| s.0 > 500).map(|(ms, is, late)| {
            shortest_angle_delta_deg(is.yaw_deg, corner((*ms as f32 - late) * 0.001).2).abs()
        });
        let nose = nose.fold(0.0, f32::max);
        assert!(off < 0.12 && nose < 5.0, "{off} m and {nose} degrees off");
    }
}
