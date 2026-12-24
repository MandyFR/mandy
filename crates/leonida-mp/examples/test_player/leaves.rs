//! `--scenario rue --s-eloigne KMH`: the host drives away from the guest and comes back, 50 m, 800 m, 50 m, again and again.
//!
//! What a guest sees as the two part and meet: whose the street around them is changes on the way, and nothing is to come or
//! go before their eyes. The host's street goes with the host, as a game makes one around its own player only: cars that go
//! as far as 300 m, people as far as 150 m. Whether the guest has it is decided as a real host does ([`Edge`]), by what the
//! guest's game says it can; each change is said with its time, as the game's log has it.

use leonida_mp::able::KEEPS_ITS_OWN;
use leonida_mp::edge::{CARS_GO_M, Edge};
use leonida_mp::*;

use crate::hosts::ahead;
use crate::player::{CAR, PROTAGONISTS};

const NEAR_M: f32 = 50.0;
const AWAY_M: f32 = 800.0;
/// It stays this long at either end, and turns round there.
const STAYS_S: f32 = 20.0;
const TURNS_S: f32 = 3.0;
const PULLS: f32 = 4.0;
/// To the east of the guest, on no street: the cars of the street would run into it.
const ASIDE_M: f32 = 8.0;
/// A car's middle is lower than a standing person's.
const DROP_M: f32 = 0.35;
/// What stands is a real host's within this of it, for a guest with one street at a time.
const STANDS_M: f32 = 600.0;

pub struct Leaves {
    from: [f32; 3],
    mps: f32,
    /// How far it is to the north of where the guest was met, how fast it goes, and which way it looks.
    m: f32,
    speed: f32,
    yaw: f32,
    away: bool,
    stays_s: f32,
    edge: Edge,
}

impl Leaves {
    /// The guest was met at `guest`.
    pub fn new(guest: [f32; 3], kmh: u32) -> Self {
        Self { from: guest, mps: kmh as f32 / 3.6, m: NEAR_M, speed: 0.0, yaw: 0.0, away: true, stays_s: STAYS_S, edge: Edge::default() }
    }

    /// `dt` seconds later. What there is to say.
    pub fn step(&mut self, dt: f32) -> Option<String> {
        if self.stays_s > 0.0 {
            self.stays_s -= dt;
            let to = if self.away { 0.0 } else { 180.0 };
            self.yaw += (to - self.yaw).clamp(-180.0 / TURNS_S * dt, 180.0 / TURNS_S * dt);
            let goes = if self.away { "s'éloigne" } else { "revient" };
            return (self.stays_s <= 0.0).then(|| format!("l'hôte {goes}, à {:.0} km/h", self.mps * 3.6));
        }
        let left = if self.away { AWAY_M - self.m } else { self.m - NEAR_M };
        let wanted = self.mps.min((2.0 * PULLS * left.max(0.0)).sqrt());
        self.speed = (self.speed + PULLS * dt).min(wanted);
        self.m += if self.away { self.speed } else { -self.speed } * dt;
        if left > 0.3 {
            return None;
        }
        (self.speed, self.stays_s) = (0.0, STAYS_S);
        self.away = !self.away;
        Some(format!("l'hôte est arrivé à {:.0} m, il y reste {STAYS_S:.0} s", self.m))
    }

    pub fn place(&self) -> [f32; 3] {
        [self.from[0] + ASIDE_M, self.from[1] + self.m, self.from[2]]
    }

    pub fn apart(&self, guest: [f32; 3]) -> f32 {
        let at = self.place();
        (at[0] - guest[0]).hypot(at[1] - guest[1])
    }

    /// The host's car, and which way it looks.
    pub fn car(&self) -> ([f32; 3], f32) {
        let at = self.place();
        ([at[0], at[1], at[2] - DROP_M], self.yaw)
    }

    /// Whether the street around the guest is the host's now, and around where what stands is; and what there is to say.
    /// `marks`: what the guest's game says it can do.
    pub fn shares(&mut self, guest: [f32; 3], marks: u32, now_ms: u64) -> (Option<u16>, Option<String>) {
        let keeps = marks & KEEPS_ITS_OWN != 0;
        let (was, apart) = (self.edge.shares, self.apart(guest));
        let shares = self.edge.follow(apart, 0.0, keeps, now_ms);
        let both = if keeps { " (et la sienne où l'hôte n'a rien)" } else { "" };
        let whose = if shares { format!("celle de l'hôte{both}") } else { "la sienne".to_owned() };
        let says = (was != shares).then(|| format!("à {apart:.0} m : la rue autour de l'invité est {whose}"));
        let stands = if keeps { CARS_GO_M } else { STANDS_M } as u16;
        (shares.then_some(stands), says)
    }

    /// Of the host, at the wheel all the time: what is not in it is as `is` has it.
    pub fn state(&self, is: CoopStatePacket) -> CoopStatePacket {
        let (at, yaw) = self.car();
        let vel = ahead(yaw, self.speed);
        CoopStatePacket {
            flags: is.flags | FLAG_IN_VEHICLE,
            action_flags: ACT_IN_VEH,
            ped_model: PROTAGONISTS[0],
            seat_idx: 0,
            veh_model: CAR,
            veh_pos: at,
            veh_heading_deg: yaw,
            heading_deg: yaw,
            pos: self.place(),
            vel,
            veh_yaw_rate_deg_s: 0.0,
            veh_steer_rad: 0.0,
            veh_throttle_brake: if self.speed > 0.1 { 72 } else { 0 },
            veh_flags: VEH_FLAG_ENGINE_ON | VEH_FLAG_HEADLIGHTS,
            ..is
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUEST: [f32; 3] = [1_000.0, -2_000.0, 30.0];

    /// One round at 100 km/h: when the street changes, for a guest of each kind.
    fn round(marks: u32) -> Vec<(bool, f32)> {
        let (mut leaves, mut changes, mut was) = (Leaves::new(GUEST, 100), Vec::new(), false);
        let (mut most, mut before) = (0.0f32, leaves.place());
        for i in 0..4_000u64 {
            leaves.step(1.0 / 30.0);
            let went = vec3_dist(leaves.place(), before);
            // (It is set down where it stops.)
            let as_said = (went * 30.0 - leaves.speed).abs() < 0.1 || leaves.speed == 0.0 && went < 0.1;
            assert!(as_said && leaves.speed < 27.8, "{went} m at {} m/s", leaves.speed);
            (before, most) = (leaves.place(), most.max(leaves.apart(GUEST)));
            let (stands, says) = leaves.shares(GUEST, marks, i * 33);
            assert_eq!(says.is_some(), stands.is_some() != was);
            if stands.is_some() != was {
                changes.push((stands.is_some(), leaves.apart(GUEST)));
                assert_eq!(stands.unwrap_or(300), if marks == 0 && stands.is_some() { 600 } else { 300 });
            }
            was = stands.is_some();
            if changes.len() == 3 {
                break;
            }
        }
        assert!((799.0..802.0).contains(&most), "{most}");
        changes
    }

    #[test]
    fn the_host_leaves_and_comes_back_and_the_street_changes_where_a_real_hosts_does() {
        let near = |a: f32, b: f32| (a - b).abs() < 2.0;
        let [(true, at), (false, out), (true, back)] = round(0)[..] else { panic!("three changes") };
        assert!(near(at, 50.6) && near(out, 235.0) && near(back, 200.0), "{at} {out} {back}");
        // (Eight seconds after 600 m, at 28 m/s: it is at the end by then.)
        let [(true, _), (false, out), (true, back)] = round(KEEPS_ITS_OWN)[..] else { panic!("three changes") };
        assert!((780.0..800.0).contains(&out) && near(back, 560.0), "{out} {back}");
    }
}
