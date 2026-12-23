//! Who carries whom. The scenario `porte`: a pretend friend who takes the nearest of the host's passers-by, walks off with
//! them and puts them down; and when the pretend host has one of its own (`--porte`).

use std::collections::BTreeMap;

use leonida_mp::holds::{Held, HoldsPacket};
use leonida_mp::*;

use crate::streets::Seen;

/// A round of the friend's: beside them, with them in the arms, and standing there after.
const ROUND_S: f32 = 24.0;
const TAKES_S: f32 = 5.0;
const PUTS_DOWN_S: f32 = 17.0;
const WALKS_MPS: f32 = 1.3;
const BESIDE_M: f32 = 0.9;
/// Said this often while it lasts, and for so long after it changed.
const EVERY_MS: u32 = 500;
const CHANGED_EVERY_MS: u32 = 80;
const CHANGED_FOR_MS: u32 = 240;

/// When a hold is said, as the game says it.
#[derive(Default)]
pub struct Says {
    held: Option<Held>,
    changed_ms: Option<u32>,
    said_ms: u32,
    seq: u16,
}

impl Says {
    pub fn due(&mut self, me: u32, held: Option<Held>, ms: u32) -> Option<Vec<u8>> {
        let changed = held != self.held;
        if changed {
            (self.held, self.changed_ms) = (held, Some(ms));
        }
        let soon = self.changed_ms.is_some_and(|at| ms.wrapping_sub(at) < CHANGED_FOR_MS);
        let every = if soon { CHANGED_EVERY_MS } else { EVERY_MS };
        let due = changed || (soon || held.is_some()) && ms.wrapping_sub(self.said_ms) >= every;
        due.then(|| {
            (self.said_ms, self.seq) = (ms, self.seq.wrapping_add(1));
            HoldsPacket { peer_id: me, seq: self.seq, held }.encode()
        })
    }
}

#[derive(Default)]
pub struct Carry {
    whom: Option<u32>,
    from: [f32; 3],
    holds: bool,
    /// What the host said last.
    host: Option<Held>,
    says: Says,
    news: Vec<String>,
}

impl Carry {
    pub fn heard(&mut self, packet: &HoldsPacket) {
        if packet.held != self.host {
            self.news.push(match packet.held {
                Some(held) => format!("l'hôte porte le passant {:#x} (place {})", held.net_id, held.place),
                None => "l'hôte ne porte plus personne".to_owned(),
            });
            self.host = packet.held;
        }
    }

    /// Where the friend is, `t` seconds after the two met, and what they say.
    pub fn step(&mut self, seen: &BTreeMap<u32, Seen>, host: [f32; 3], t: f32, me: u32, ms: u32) -> (Option<[f32; 3]>, Option<Vec<u8>>) {
        let now = t % ROUND_S;
        let holds = (TAKES_S..PUTS_DOWN_S).contains(&now) && self.whom.is_some();
        if now < TAKES_S || self.whom.is_none() {
            let people = seen.iter().filter(|(_, s)| !s.vehicle);
            let near = |s: &Seen| vec3_dist(s.pos, host);
            // (The same one as long as they are there.)
            let same = self.whom.filter(|id| seen.contains_key(id));
            self.whom = same.or_else(|| people.min_by(|a, b| near(a.1).total_cmp(&near(b.1))).map(|(id, _)| *id));
            if let Some(one) = self.whom.and_then(|id| seen.get(&id)) {
                self.from = [one.pos[0] - BESIDE_M, one.pos[1], one.pos[2]];
            }
        }
        let Some(id) = self.whom else { return (None, None) };
        if holds != self.holds {
            self.holds = holds;
            self.news.push(if holds {
                format!("prend le passant {id:#x} : il doit être dans ses bras chez l'hôte")
            } else {
                format!("pose le passant {id:#x}")
            });
        }
        let walked = WALKS_MPS * (now - TAKES_S).clamp(0.0, PUTS_DOWN_S - TAKES_S);
        let at = [self.from[0] - walked, self.from[1], self.from[2]];
        (Some(at), self.says.due(me, holds.then_some(Held { net_id: id, place: 0 }), ms))
    }

    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }
}

/// Whether the pretend host has its third passer-by in its arms, `t` seconds after the start.
pub fn host_holds(t: f32) -> bool {
    (3.0..12.0).contains(&(t % 30.0))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn it_takes_somebody_walks_off_with_them_and_puts_them_down() {
        let host = [500.0, 500.0, 20.0];
        let one = Seen { vehicle: false, pos: [505.0, 500.0, 20.0], heading: 0.0, vel: [0.0; 3], at: Instant::now() };
        let seen: BTreeMap<u32, Seen> = [(77, one)].into();
        let mut carry = Carry::default();
        assert_eq!(carry.step(&BTreeMap::new(), host, 0.0, 9, 1), (None, None));
        let mut said = Vec::new();
        let mut at = [0.0; 3];
        for i in 1..720u32 {
            let t = i as f32 / 30.0;
            let (is, packet) = carry.step(&seen, host, t, 9, i * 33);
            at = is.unwrap();
            said.extend(packet.map(|p| (t, HoldsPacket::decode(&p).unwrap().held.is_some())));
        }
        assert!(said.iter().all(|(t, held)| *held == (TAKES_S..PUTS_DOWN_S).contains(t)), "{said:?}");
        let (with, after) = (said.iter().filter(|s| s.1).count(), said.iter().filter(|s| !s.1).count());
        assert!((24..=30).contains(&with) && (2..=4).contains(&after), "{with} {after}");
        assert!((vec3_dist(at, one.pos) - 16.5).abs() < 0.3, "{at:?}");
        assert_eq!(carry.take_news().len(), 2);
    }
}
