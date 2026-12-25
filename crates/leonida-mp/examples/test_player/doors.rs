//! `portes`: a player who drives with the boot open, then moves the door the host moved last: shuts it when it stands
//! open, opens it when it is shut, to the side the host had it open to. Its number is the game's own, which nothing here
//! knows before the host has moved it.

use std::time::{Duration, Instant};

use leonida_mp::doors::{DoorSaid, DoorsPacket};

use crate::player::FOOT_BEFORE_CAR;

/// How long the door is left as it is, and how long it takes to open or shut.
const LEFT_FOR: Duration = Duration::from_secs(4);
const SWINGS_FOR: f32 = 0.8;
const EACH: Duration = Duration::from_millis(120);
/// Where it came to rest is said this many times: a packet may be lost.
const STILL_TIMES: u8 = 3;
/// Shut, for who looks at one.
const SHUT: f32 = 0.05;

#[derive(Default)]
pub struct Doors {
    /// The door as it was said last, and since when it is so.
    last: Option<(DoorSaid, Instant)>,
    /// On its way: from where to where, and since when.
    swings: Option<(f32, f32, Instant)>,
    said: Option<Instant>,
    still_left: u8,
    seq: u16,
    /// The side it was last heard open to: many a door has but one.
    side: f32,
    pub heard: u32,
    pub moved: u32,
}

/// Until when the player drives, of a run of `seconds`: twelve seconds, or a third of a short one.
pub fn drives_until(seconds: f32) -> f32 {
    FOOT_BEFORE_CAR + (seconds / 3.0).min(12.0)
}

impl Doors {
    /// The host said how a door stands. What is worth a line.
    pub fn heard(&mut self, p: &DoorsPacket, now: Instant) -> Option<String> {
        let door = *p.doors.last()?;
        self.heard += 1;
        if door.open.abs() > SHUT {
            self.side = door.open.signum();
        }
        (self.last, self.swings, self.still_left) = (Some((door, now)), None, 0);
        p.still.then(|| format!("porte de l'hôte entendue, ouverte à {:.0} %", door.open * 100.0))
    }

    /// The packet to send now, if one is due, and what is worth a line.
    pub fn due(&mut self, me: u32, now: Instant) -> (Option<Vec<u8>>, Option<String>) {
        let Some((mut door, since)) = self.last else { return (None, None) };
        let mut news = None;
        if self.swings.is_none() && self.still_left == 0 {
            if now.duration_since(since) < LEFT_FOR {
                return (None, None);
            }
            let side = if self.side < 0.0 { -0.9 } else { 0.9 };
            let to = if door.open.abs() > SHUT { 0.0 } else { side };
            self.swings = Some((door.open, to, now));
            self.moved += 1;
            news = Some(if to == 0.0 { "je ferme la porte".to_owned() } else { "j'ouvre la porte".to_owned() });
        }
        if self.said.is_some_and(|at| now.duration_since(at) < EACH) {
            return (None, news);
        }
        self.said = Some(now);
        if let Some((from, to, at)) = self.swings {
            let part = (now.duration_since(at).as_secs_f32() / SWINGS_FOR).min(1.0);
            door.open = from + (to - from) * part;
            self.seq = self.seq.wrapping_add(1);
            if part >= 1.0 {
                (self.swings, self.still_left) = (None, STILL_TIMES);
            }
            self.last = Some((door, now));
        }
        let still = self.swings.is_none();
        self.still_left = self.still_left.saturating_sub(u8::from(still));
        let packet = DoorsPacket { peer_id: me, seq: self.seq, still, doors: vec![door] };
        (Some(packet.encode()), news)
    }

    pub fn says(&self) -> String {
        format!("porte entendue {} fois, bougée {} fois", self.heard, self.moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_door_is_shut_and_opened_again_to_its_side() {
        let start = Instant::now();
        let mut doors = Doors::default();
        assert_eq!(doors.due(2, start), (None, None), "none was heard of");
        let word = DoorsPacket { peer_id: 1, seq: 1, still: true, doors: vec![DoorSaid { key: 77, open: -0.7 }] };
        assert!(doors.heard(&word, start).is_some());
        let mut rests = Vec::new();
        for ms in 0..30_000 {
            let (packet, _) = doors.due(2, start + Duration::from_millis(ms));
            let Some(packet) = packet.map(|p| DoorsPacket::decode(&p).expect("whole")) else { continue };
            assert!(ms >= 4_000 && packet.peer_id == 2 && packet.doors.len() == 1 && packet.doors[0].key == 77);
            if packet.still && rests.last() != Some(&packet.seq) {
                rests.push(packet.seq);
                let open = packet.doors[0].open;
                let expected = [0.0, -0.9][(rests.len() - 1) % 2];
                assert!((open - expected).abs() < 0.01, "{open}, not {expected}");
            }
        }
        assert!(rests.len() >= 4, "{rests:?}");
    }
}
