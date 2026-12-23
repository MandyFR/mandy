//! Which door is whose to say, and what is done here with one that another player moves. The rules alone: how the title is
//! asked and told is the engine's (`leonida_doors_title.rs`), and so is the way to the others (`leonida_doors.rs`).
//!
//! **Who moves it says it.** The title of whoever pushes a door moves it, or the title's own spring or motor does, and
//! nothing told it to: that player's PC says where the door is until it rests. Everybody else's door follows, and what
//! follows is never said back. Where two move one at once, the nearer of the two has it.
//!
//! **Nobody is shut in or pushed**: a door waits to close while this PC's own player stands in it.
//!
//! **A locked door is not here at all**: the engine leaves out each door that is locked on this PC, or whose lock it cannot
//! read for sure. A word on such a door is kept, and holds once the title itself has it free.

use alloc::vec::Vec;

use super::{DoorSaid, DoorsPacket, MOST};

/// The most doors looked at, the nearest ones.
pub const WATCHED: usize = 64;
/// The most doors whose last word is kept, for who comes later and for the doors that are not there yet; and of one
/// player's. The oldest goes first.
pub const KEPT: usize = 128;
const KEPT_OF_ONE: usize = 64;

/// Nearer to each other than this, two openings are the same one.
const SAME: f32 = 0.02;
/// A door this far from where it last was has moved.
const MOVED: f32 = 0.01;
/// And rests when it has not for this long.
const RESTS_MS: u64 = 300;
/// One that somebody holds open with their body, or that is pressed against its end, trembles: one that rested has moved
/// only from this far off, and one that goes to and fro within that for so long rests whatever it does. It was said ten
/// times a second for as long as they stood there.
const TREMBLES: f32 = 0.08;
const TREMBLED_MS: u64 = 1_500;
/// How often a door that moves is said.
const SAY_EVERY_MS: u64 = 80;
/// How long a door goes on settling after it was led, which is nobody's doing; and how long the title has to bring it
/// where it is to be, before it is told again, and how many times it is told.
const SETTLES_MS: u64 = 500;
const TAKES_MS: u64 = 1_200;
const TOLD_TIMES: u8 = 3;
/// As near to where it is to be as this, it is there.
const THERE: f32 = 0.03;
/// A door led by somebody who says nothing any more is at rest: they left, or their last word is lost.
const LASTS_MS: u64 = 2_000;
/// How long after it came to rest a door is still who moved it's to say.
const STILL_THEIRS_MS: u64 = 400;
/// Another player is at a door, and this PC's is not, when they are this near to it and nearer by this much.
const AT_IT_M: f32 = 4.0;
const NEARER_M: f32 = 2.0;
/// A door led to another opening takes at least this, and this for the whole of its way.
const LEAST_MS: f32 = 110.0;
const WHOLE_MS: f32 = 600.0;
/// Wider open than this when first seen, a door was left so.
const AJAR: f32 = 0.08;
/// And wider than this, somebody can stand in it.
const ROOM: f32 = 0.3;

/// A door as the title has it here now; only one that is free.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Here {
    pub key: u64,
    pub pos: [f32; 3],
    pub open: f32,
}

/// What the title is to do with one: stand `open` that far now, on its way to where it was said to be, `to`. `last`: it is
/// to rest there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub key: u64,
    pub open: f32,
    pub to: f32,
    pub last: bool,
}

/// Another player, and where they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Other {
    pub peer_id: u32,
    pub pos: [f32; 3],
}

/// The last word on a door.
#[derive(Clone, Copy, Debug)]
struct Word {
    key: u64,
    by: u32,
    seq: u16,
    open: f32,
    at_ms: u64,
}

/// A door that another player moves, or that is to be as it was last said.
#[derive(Clone, Copy, Debug)]
struct Led {
    to: f32,
    still: bool,
    heard_ms: u64,
    /// Where it was told to be last, when, and how fast it goes on, in openings a millisecond.
    given: f32,
    at_ms: u64,
    pace: f32,
    told: Option<f32>,
    /// When it was told to rest there, and how many times.
    done_ms: Option<u64>,
    times: u8,
}

#[derive(Clone, Copy, Debug)]
struct Door {
    key: u64,
    pos: [f32; 3],
    open: f32,
    /// Where it was when it last moved, and where it last rested.
    at: f32,
    rest: f32,
    /// Between what it has been, and since when, while it moves.
    band: (f32, f32, u64),
    /// Since when it has not moved again, while this player's to say.
    moves_ms: Option<u64>,
    /// It came to rest and is to be said so.
    rests: bool,
    rested_ms: Option<u64>,
    settles_ms: u64,
    said: Option<f32>,
    led: Option<Led>,
}

/// `a` came after `b`, for numbers that begin again.
fn after(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000
}

fn away(a: [f32; 3], b: [f32; 3]) -> f32 {
    crate::math_core::vec3_dist(a, b)
}

impl Led {
    fn begins(from: f32, to: f32, still: bool, now_ms: u64) -> Self {
        let gap = to - from;
        Self {
            to,
            still,
            heard_ms: now_ms,
            given: from,
            at_ms: now_ms,
            pace: gap / LEAST_MS.max(gap.abs() * WHOLE_MS),
            told: None,
            done_ms: None,
            times: 0,
        }
    }

    /// Where it is to be at `now_ms`.
    fn next(&self, now_ms: u64) -> f32 {
        let gap = self.to - self.given;
        let step = self.pace * now_ms.saturating_sub(self.at_ms).min(100) as f32;
        if step.abs() >= gap.abs() || gap.abs() < 0.004 {
            self.to
        } else {
            self.given + step
        }
    }
}

impl Door {
    fn new(here: &Here) -> Self {
        Self {
            key: here.key,
            pos: here.pos,
            open: here.open,
            at: here.open,
            rest: here.open,
            band: (here.open, here.open, 0),
            moves_ms: None,
            rests: false,
            rested_ms: None,
            settles_ms: 0,
            said: None,
            led: None,
        }
    }

    /// Whether it only goes to and fro, open that far now.
    fn trembles(&mut self, open: f32, now_ms: u64) -> bool {
        let (least, most, since) = self.band;
        let (least, most) = (least.min(open), most.max(open));
        if most - least > TREMBLES {
            self.band = (open, open, now_ms);
            return false;
        }
        self.band = (least, most, since);
        now_ms.saturating_sub(since) >= TREMBLED_MS
    }

    /// Whether it is this player's to say now, or was a moment ago.
    fn is_own(&self, now_ms: u64) -> bool {
        let just = |at| now_ms.saturating_sub(at) < STILL_THEIRS_MS;
        self.moves_ms.is_some() || self.rests || self.rested_ms.is_some_and(just)
    }

    fn is_led(&mut self, to: f32, still: bool, now_ms: u64) {
        let from = self.led.map_or(self.open, |l| l.given);
        (self.moves_ms, self.rests, self.rested_ms) = (None, false, None);
        let mut led = Led::begins(from, to, still, now_ms);
        led.told = self.led.and_then(|l| l.told);
        self.led = Some(led);
    }
}

/// The doors of a session, on one PC.
#[derive(Debug, Default)]
pub struct Doors {
    doors: Vec<Door>,
    words: Vec<Word>,
    seq: u16,
    said_ms: u64,
}

impl Doors {
    pub const fn new() -> Self {
        Self {
            doors: Vec::new(),
            words: Vec::new(),
            seq: 0,
            said_ms: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.doors.is_empty() && self.words.is_empty()
    }

    /// Whether some door is to be told something: [`Self::moves`] has work.
    pub fn leads(&self) -> bool {
        self.doors.iter().any(|d| d.led.is_some())
    }

    fn word(&self, key: u64) -> Option<&Word> {
        self.words.iter().find(|w| w.key == key)
    }

    fn note(&mut self, word: Word) {
        if let Some(old) = self.words.iter_mut().find(|w| w.key == word.key) {
            *old = word;
            return;
        }
        let theirs = self.words.iter().filter(|w| w.by == word.by).count();
        let too_many = theirs >= KEPT_OF_ONE;
        if too_many || self.words.len() >= KEPT {
            let of_them = |w: &(usize, &Word)| !too_many || w.1.by == word.by;
            let all = self.words.iter().enumerate().filter(of_them);
            if let Some((i, _)) = all.min_by_key(|w| w.1.at_ms) {
                self.words.swap_remove(i);
            }
        }
        self.words.push(word);
    }

    /// The doors around this PC's player as the title has them at `now_ms`, all of those that are free: a few times a
    /// second. `me`: this player.
    pub fn look(&mut self, now_ms: u64, here: &[Here], me: Other, others: &[Other]) {
        self.doors.retain(|d| here.iter().any(|h| h.key == d.key));
        for h in here {
            if !h.open.is_finite() || h.key == 0 {
                continue;
            }
            let word = self.word(h.key).copied();
            let Some(d) = self.doors.iter_mut().find(|d| d.key == h.key) else {
                if self.doors.len() >= WATCHED {
                    continue;
                }
                let mut d = Door::new(h);
                match word {
                    // It was said while it was not there, or the title made it anew.
                    Some(w) if (w.open - h.open).abs() > SAME => d.is_led(w.open, true, now_ms),
                    // It stood open before anybody said anything.
                    None if h.open.abs() > AJAR => {
                        (d.moves_ms, d.band) = (Some(now_ms), (h.open, h.open, now_ms));
                    }
                    _ => {}
                }
                self.doors.push(d);
                continue;
            };
            (d.pos, d.open) = (h.pos, h.open);
            if d.led.is_some() || now_ms < d.settles_ms {
                (d.at, d.rest) = (h.open, h.open);
                continue;
            }
            let moves = d.moves_ms.is_some();
            let from = if moves { d.at } else { d.rest };
            let by = (h.open - from).abs();
            // (Shut is shut, however little was left.)
            let shuts = h.open.abs() < SAME && from.abs() >= 2.0 * SAME;
            let trembles = moves && d.trembles(h.open, now_ms);
            if !trembles && (by > if moves { MOVED } else { TREMBLES } || shuts) {
                let closes = h.open.abs() < from.abs();
                d.at = h.open;
                if !moves {
                    d.band = (h.open, h.open, now_ms);
                }
                // It closes by itself here, and a friend who had it opened stands in it: as it is with them.
                let held = word.filter(|w| {
                    closes
                        && d.moves_ms.is_none()
                        && w.open.abs() > h.open.abs() + SAME
                        && others.iter().any(|o| {
                            let theirs = away(h.pos, o.pos);
                            o.peer_id == w.by
                                && theirs <= AT_IT_M
                                && theirs + NEARER_M < away(h.pos, me.pos)
                        })
                });
                if let Some(w) = held {
                    d.is_led(w.open, true, now_ms);
                } else {
                    (d.moves_ms, d.rests) = (Some(now_ms), false);
                }
            } else if trembles
                || d.moves_ms
                    .is_some_and(|at| now_ms.saturating_sub(at) >= RESTS_MS)
            {
                (d.moves_ms, d.rests, d.rested_ms) = (None, true, Some(now_ms));
                (d.at, d.rest) = (h.open, h.open);
            }
        }
    }

    /// A packet of another player's.
    pub fn hear(&mut self, now_ms: u64, packet: &DoorsPacket, me: Other, others: &[Other]) {
        for said in packet.doors.iter().take(MOST) {
            let by = packet.peer_id;
            let old = self.word(said.key);
            if old.is_some_and(|w| w.by == by && !after(packet.seq, w.seq)) {
                continue;
            }
            if let Some(d) = self.doors.iter_mut().find(|d| d.key == said.key) {
                if d.is_own(now_ms) && has_it(d.pos, me, by, others) {
                    continue;
                }
                d.is_led(said.open, packet.still, now_ms);
            }
            self.note(Word {
                key: said.key,
                by,
                seq: packet.seq,
                open: said.open,
                at_ms: now_ms,
            });
        }
    }

    /// What the title is to do in this update: `reach_m`, how near to a door this player is in it.
    pub fn moves(&mut self, now_ms: u64, me: [f32; 3], reach_m: f32, mut to: impl FnMut(Move)) {
        for d in &mut self.doors {
            let Some(led) = &mut d.led else { continue };
            // This PC's player stands in it, and it is open wide enough for that.
            let flat = [me[0] - d.pos[0], me[1] - d.pos[1], 0.0];
            let in_it = away(flat, [0.0; 3]) < reach_m && (me[2] - d.pos[2]).abs() < 3.0;
            let shuts_on_them =
                |from: f32, to: f32| in_it && from.abs() > ROOM && to.abs() < from.abs();
            if let Some(done) = led.done_ms {
                // It is not said back before it is there, however the title brings it there.
                let there = (d.open - led.to).abs() < THERE;
                let late = now_ms.saturating_sub(done) > TAKES_MS;
                if there || (late && led.times >= TOLD_TIMES) {
                    (d.led, d.at) = (None, d.open);
                    d.settles_ms = now_ms + SETTLES_MS;
                } else if late && !shuts_on_them(d.open, led.to) {
                    // This PC's own player pushed against it, or the title let it fall shut.
                    (led.done_ms, led.times) = (Some(now_ms), led.times + 1);
                    to(Move {
                        key: d.key,
                        open: led.to,
                        to: led.to,
                        last: true,
                    });
                }
                continue;
            }
            let still = led.still || now_ms.saturating_sub(led.heard_ms) > LASTS_MS;
            let next = led.next(now_ms);
            led.at_ms = now_ms;
            if shuts_on_them(led.given, next) {
                continue;
            }
            led.given = next;
            let last = still && next == led.to;
            if last || led.told.is_none_or(|told| (told - next).abs() > 0.002) {
                led.told = Some(next);
                to(Move {
                    key: d.key,
                    open: next,
                    to: led.to,
                    last,
                });
            }
            if last {
                (led.done_ms, led.times) = (Some(now_ms), 1);
            }
        }
    }

    /// What is to be said to everybody now: the doors that move, and those that came to rest.
    pub fn say(&mut self, now_ms: u64, me: u32, mut to: impl FnMut(DoorsPacket)) {
        let mut say = |still: bool, all: &mut Self| {
            let seq = all.seq.wrapping_add(1);
            let mut doors = Vec::new();
            for d in &mut all.doors {
                let news = if still {
                    d.rests
                } else {
                    d.moves_ms.is_some()
                        && d.said
                            .is_none_or(|said| (said - d.open).abs() > MOVED / 2.0)
                };
                if news && doors.len() < MOST {
                    (d.said, d.rests) = (Some(d.open), d.rests && !still);
                    doors.push(DoorSaid {
                        key: d.key,
                        open: d.open,
                    });
                }
            }
            if doors.is_empty() {
                return;
            }
            all.seq = seq;
            for said in &doors {
                all.note(Word {
                    key: said.key,
                    by: me,
                    seq,
                    open: said.open,
                    at_ms: now_ms,
                });
            }
            to(DoorsPacket {
                peer_id: me,
                seq,
                still,
                doors,
            });
        };
        if now_ms.saturating_sub(self.said_ms) >= SAY_EVERY_MS {
            self.said_ms = now_ms;
            say(false, self);
        }
        say(true, self);
    }

    /// The doors as they are, for somebody who just came: those this player moved last and, for the `host`, those moved
    /// by players who are gone.
    pub fn left(&mut self, me: u32, host: bool, others: &[Other]) -> Vec<DoorsPacket> {
        let gone = |by: u32| host && others.iter().all(|o| o.peer_id != by);
        let mut out: Vec<DoorsPacket> = Vec::new();
        for w in self.words.iter_mut().filter(|w| w.by == me || gone(w.by)) {
            if out.last().is_none_or(|p| p.doors.len() >= MOST) {
                self.seq = self.seq.wrapping_add(1);
                out.push(DoorsPacket {
                    peer_id: me,
                    seq: self.seq,
                    still: true,
                    doors: Vec::with_capacity(MOST),
                });
            }
            (w.by, w.seq) = (me, self.seq);
            if let Some(p) = out.last_mut() {
                p.doors.push(DoorSaid {
                    key: w.key,
                    open: w.open,
                });
            }
        }
        out
    }
}

/// Which of two who move one door at once has it: the nearer, and between two as near the lower number, as the other's
/// PC finds too.
fn has_it(door: [f32; 3], me: Other, by: u32, others: &[Other]) -> bool {
    let mine = away(door, me.pos);
    let theirs = others
        .iter()
        .find(|o| o.peer_id == by)
        .map(|o| away(door, o.pos));
    match theirs {
        Some(theirs) if (mine - theirs).abs() > NEARER_M => mine < theirs,
        _ => me.peer_id < by,
    }
}

#[cfg(test)]
mod tests;
