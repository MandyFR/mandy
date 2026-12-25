//! The host's streets as each guest gets them: what the pretend player notes of a real host's, and what the pretend host
//! shows a real guest from far away.

use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use leonida_mp::named::{COLOURS_MOST, CarColours, ColoursPacket, NamedPacket, RoomPacket, WHOLE};
use leonida_mp::turned::{Turned, TurnedPacket};
use leonida_mp::*;

/// Room for so many vehicles and people: this player takes all their host has.
const ROOM: (usize, usize) = (468, 400);
const TOLD_EVERY: Duration = Duration::from_secs(5);
/// What a packet is longer by on its way: its seal and the heads of a datagram.
const AROUND_A_PACKET: usize = 23 + 28;

/// The last a host's game said of one of its cars or people.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub vehicle: bool,
    pub pos: [f32; 3],
    pub heading: f32,
    pub vel: [f32; 3],
    pub at: Instant,
}

/// What a host's game told this player of its streets.
#[derive(Default)]
pub struct Streets {
    bytes: usize,
    since: Option<Instant>,
    named: Option<NamedPacket>,
    /// Of a list in parts, those that came.
    parts: Vec<NamedPacket>,
    pub seen: BTreeMap<u32, Seen>,
}

fn until(metres: u16) -> String {
    if metres == WHOLE { "tout".to_owned() } else { metres.to_string() }
}

impl Streets {
    /// That this player takes lists of their own, once a second.
    pub fn says(me: u32) -> Vec<u8> {
        RoomPacket::all(me, ROOM.0, ROOM.1).encode()
    }

    pub fn heard(&mut self, packet: &MycpPacket, bytes: usize, me: [f32; 3], now: Instant) -> Option<String> {
        match packet {
            MycpPacket::WorldSync(w) => {
                let seen = |e: &WorldSyncEntity| Seen { vehicle: e.is_veh, pos: e.pos, heading: e.heading_deg, vel: e.vel, at: now };
                self.seen.extend(w.entities.iter().map(|e| (e.net_id, seen(e))));
            }
            MycpPacket::Named(n) => {
                self.parts.retain(|p| p.seq == n.seq && p.long.map(|l| l.part) != n.long.map(|l| l.part));
                self.parts.push(n.clone());
                if self.parts.len() >= n.long.map_or(1, |l| usize::from(l.parts)) {
                    let mut all = NamedPacket { vehicles: Vec::new(), people: Vec::new(), ..n.clone() };
                    for part in self.parts.drain(..) {
                        all.vehicles.extend(part.vehicles);
                        all.people.extend(part.people);
                    }
                    self.seen.retain(|id, _| all.vehicles.contains(id) || all.people.contains(id));
                    self.named = Some(all);
                }
            }
            MycpPacket::Event(CoopEvent {
                kind: CoopEventKind::WorldNpcCombatState { .. } | CoopEventKind::VehDamage { .. },
                ..
            }) => {}
            _ => return None,
        }
        self.bytes += bytes + AROUND_A_PACKET;
        let since = *self.since.get_or_insert(now);
        let passed = now.duration_since(since);
        if passed < TOLD_EVERY {
            return None;
        }
        let rate = self.bytes as f32 / passed.as_secs_f32() / 1_000.0;
        (self.bytes, self.since) = (0, Some(now));
        let away = |p: [f32; 3]| (p[0] - me[0]).hypot(p[1] - me[1]);
        let farthest = |vehicle: bool| {
            let all = self.seen.values().filter(|s| s.vehicle == vehicle).map(|s| away(s.pos));
            all.fold(0.0, f32::max)
        };
        let list = match &self.named {
            Some(n) => format!(
                "{} véhicules et {} passants, rues {}, complètes jusqu'à (m) : avions {}, bateaux {}, voitures {}, passants {}",
                n.vehicles.len(),
                n.people.len(),
                if n.shares { "partagées" } else { "à chacun" },
                until(n.reach[0]),
                until(n.reach[1]),
                until(n.reach[2]),
                until(n.reach[3])
            ),
            None => format!("{} choses, sans liste (comme un jeu plus ancien)", self.seen.len()),
        };
        Some(format!(
            "rues de l'hôte : {list} ; le véhicule le plus loin à {:.0} m, le passant à {:.0} m ; {rate:.1} ko/s",
            farthest(true),
            farthest(false),
        ))
    }
}

/// The pretend host's aircraft: how far along its runway and how high it is, and how fast it goes each way, `t` seconds
/// after the start. It takes off 800 m away, climbs, and begins again after a minute and a half.
pub fn takes_off(t: f32) -> ([f32; 2], [f32; 2]) {
    const ROLLS_S: f32 = 18.0;
    const FAST: f32 = 72.0;
    const CLIMBS: f32 = 9.0;
    let t = t % 90.0;
    let pull = FAST / ROLLS_S;
    if t < ROLLS_S {
        return ([pull * t * t / 2.0, 0.0], [pull * t, 0.0]);
    }
    let up = t - ROLLS_S;
    ([FAST * ROLLS_S / 2.0 + FAST * up, CLIMBS * up], [FAST, CLIMBS])
}

pub const RUNWAY_AWAY_M: f32 = 800.0;
pub const AIRCRAFT_ID: u32 = 400;

/// That aircraft, and cars parked in rows from 35 m on.
pub fn from_afar(middle: [f32; 3], t: f32, aircraft: u64, parked: u32) -> Vec<WorldSyncEntity> {
    let ([along, high], [goes, climbs]) = takes_off(t);
    let mut all = vec![WorldSyncEntity {
        net_id: AIRCRAFT_ID,
        is_veh: true,
        model_hash: aircraft,
        // (It rolls to the north, 800 m to the east.)
        pos: [middle[0] + RUNWAY_AWAY_M, middle[1] - 600.0 + along, middle[2] + 2.0 + high],
        heading_deg: 0.0,
        vel: [0.0, goes, climbs],
        flags: WORLD_ENT_FLAG_HAS_DRIVER,
    }];
    all.extend((0..parked).map(|i| {
        let (row, turn) = (i / 24, (i % 24) as f32 * TAU / 24.0);
        let away = 45.0 + 8.0 * row as f32;
        WorldSyncEntity {
            net_id: 1_000 + i,
            is_veh: true,
            model_hash: crate::player::CAR,
            pos: [middle[0] + away * turn.cos(), middle[1] + away * turn.sin(), middle[2] - 0.35],
            heading_deg: turn.to_degrees() % 360.0 - 180.0,
            ..Default::default()
        }
    }));
    all
}

/// The parked cars of [`from_afar`] are red, green and blue in turn.
pub fn colours(host: u32, all: &[WorldSyncEntity]) -> ColoursPacket {
    const THREE: [[u8; 3]; 3] = [[210, 20, 20], [20, 170, 40], [20, 50, 210]];
    let parked = all.iter().filter(|e| e.net_id >= 1_000).take(COLOURS_MOST);
    let cars = parked.map(|e| CarColours { net_id: e.net_id, colours: [Some(THREE[e.net_id as usize % 3]); 2] });
    ColoursPacket { host_peer_id: host, cars: cars.collect() }
}

/// How they are turned, `t` seconds after the start: the aircraft has its nose up as it climbs and rocks from one side to
/// the other, 25 degrees each way in twelve seconds; and the first of the parked cars lies on its roof half of the time,
/// for ten seconds.
pub fn turned(host: u32, at_ms: u32, t: f32, parked: u32) -> TurnedPacket {
    let ([_, high], [goes, climbs]) = takes_off(t);
    let up = if high > 0.0 { climbs.atan2(goes).to_degrees() + 4.0 } else { 0.0 };
    let bank = if high > 5.0 { 25.0 * (t * TAU / 12.0).sin() } else { 0.0 };
    let mut things = vec![Turned { net_id: AIRCRAFT_ID, lean: [up, bank] }];
    if parked > 0 {
        things.push(Turned { net_id: 1_000, lean: [0.0, if t % 20.0 >= 10.0 { 180.0 } else { 0.0 }] });
    }
    TurnedPacket { host_peer_id: host, at_ms, things }
}

/// Everything a guest is to have of `all`, by number.
pub fn names(host: u32, seq: u16, all: &[WorldSyncEntity]) -> NamedPacket {
    let of = |vehicle: bool| all.iter().filter(|e| e.is_veh == vehicle).map(|e| e.net_id).collect();
    NamedPacket { host_peer_id: host, seq, shares: true, reach: [WHOLE; 4], vehicles: of(true), people: of(false), long: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aircraft_goes_as_fast_as_it_says_and_leaves_the_ground() {
        for i in 0..880 {
            let t = i as f32 / 10.0;
            let ((a, goes), (b, _)) = (takes_off(t), takes_off(t + 0.1));
            for k in 0..2 {
                assert!(((b[k] - a[k]) / 0.1 - goes[k]).abs() < 1.0, "{t}");
            }
        }
        assert_eq!(takes_off(17.0).0[1], 0.0);
        assert!(takes_off(60.0).0[1] > 300.0);
        let all = from_afar([0.0; 3], 30.0, 7, 40);
        assert_eq!(names(1, 1, &all).vehicles.len(), 41);
        let leans = |t: f32| turned(1, 5, t, 40).things.iter().map(|one| one.lean).collect::<Vec<_>>();
        assert_eq!(leans(5.0), [[0.0; 2]; 2]);
        assert!(leans(33.0)[0][0] > 8.0 && leans(33.0)[0][1] < -20.0 && leans(33.0)[1] == [0.0, 180.0], "{:?}", leans(33.0));
    }
}
