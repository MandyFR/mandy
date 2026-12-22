//! The scenarios `loin`, a player far away whom the host goes to and who hits them once they are there, and `emprunt`,
//! one who drives the host's car away and leaves the session in it.

use std::time::{Duration, Instant};

use leonida_mp::*;

use crate::player::PISTOL;

/// `loin`: how far from the host's first place the player stands.
pub const FAR: f32 = 300.0;
/// The host is there when they are this close.
const THERE: f32 = 60.0;
/// The game keeps who has just arrived from harm for a few seconds: this long after, it must be over.
pub const HITS_AFTER: Duration = Duration::from_secs(10);
const HIT_EVERY: Duration = Duration::from_secs(1);
pub const HITS: u16 = 5;
pub const HIT: f32 = 8.0;

/// `emprunt`: how long the host is out of their car before it is taken, and it is driven before the player is gone.
const LEFT_FOR: Duration = Duration::from_millis(1_500);
pub const DRIVEN_FOR: Duration = Duration::from_secs(10);
pub const TURN: f32 = 6.0;
const SPEED: f32 = 4.0;

/// What a player of `loin` saw of the host.
#[derive(Default)]
pub struct Visit {
    /// Where the player stands.
    pub place: Option<[f32; 3]>,
    came: Option<(Instant, [f32; 3])>,
    hits: u16,
    /// The host's health before the first hit, and the least since.
    health: Option<(u8, u8)>,
    /// How far they were from where they arrived, at the most.
    moved: f32,
}

impl Visit {
    pub fn host(&mut self, s: &CoopStatePacket, now: Instant) {
        let place = *self.place.get_or_insert([s.pos[0] + FAR, s.pos[1], s.pos[2]]);
        if self.came.is_none() && (s.pos[0] - place[0]).hypot(s.pos[1] - place[1]) < THERE {
            self.came = Some((now, s.pos));
        }
        if let Some((_, at)) = self.came {
            self.moved = self.moved.max((s.pos[0] - at[0]).hypot(s.pos[1] - at[1]));
        }
        if self.hits > 0 {
            let (before, least) = self.health.unwrap_or((s.health_pct, s.health_pct));
            self.health = Some((before, least.min(s.health_pct)));
        }
    }

    /// The hit to send now, if one is due.
    pub fn hit(&mut self, me: u32, host: u32, now: Instant) -> Option<Vec<u8>> {
        let (came, _) = self.came?;
        if self.hits >= HITS || now < came + HITS_AFTER + HIT_EVERY * u32::from(self.hits) {
            return None;
        }
        self.hits += 1;
        let kind = CoopEventKind::DamageHit {
            target_peer_id: host,
            damage: HIT,
            weapon_hash: PISTOL,
            // (Its own number: the same hit is counted once.)
            bone_tag: 0x8000 | self.hits,
            lethal: false,
        };
        Some(CoopEvent { peer_id: me, kind }.encode())
    }

    pub fn says(&self) -> String {
        let Some(place) = self.place else { return String::new() };
        let Some(_) = self.came else {
            return format!("l'hôte n'est pas venu à ({:.0}, {:.0})", place[0], place[1]);
        };
        let hurt = match self.health {
            None => "pas encore visé".to_owned(),
            Some((before, least)) if least < before => format!("touché, sa vie {before} -> {least} %"),
            Some((before, _)) => format!("{} coups sans effet, sa vie reste à {before} %", self.hits),
        };
        format!("l'hôte est venu, a bougé de {:.0} m, {hurt}", self.moved)
    }

    /// The host came, and could be hurt.
    pub fn hurt(&self) -> bool {
        self.health.is_some_and(|(before, least)| least < before)
    }
}

/// The host's car, as a player of `emprunt` sees it.
#[derive(Default)]
pub struct Borrowed {
    /// The model, the place and the heading of the last car the host drove.
    car: Option<(u64, [f32; 3], f32)>,
    left: Option<Instant>,
    taken: Option<Instant>,
}

impl Borrowed {
    pub fn host(&mut self, s: &CoopStatePacket, now: Instant) {
        if self.taken.is_some() {
            return;
        }
        if s.flags & FLAG_IN_VEHICLE != 0 && s.seat_idx == 0 && s.veh_model != 0 {
            self.car = Some((s.veh_model, s.veh_pos, s.veh_heading_deg));
            self.left = None;
        } else if self.car.is_some() {
            self.left.get_or_insert(now);
        }
    }

    /// Once the car is taken: its model, the middle of the circle it is driven in, and the angle on it.
    pub fn drives(&mut self, now: Instant) -> Option<(u64, [f32; 3], f32)> {
        let (model, [x, y, z], heading) = self.car?;
        if now < self.left? + LEFT_FOR {
            return None;
        }
        let since = now.duration_since(*self.taken.get_or_insert(now)).as_secs_f32();
        // To the left from where it stands: its right points out of the circle.
        let from = heading.to_radians();
        let middle = [x - from.cos() * TURN, y - from.sin() * TURN, z];
        Some((model, middle, from + SPEED / TURN * since))
    }

    pub fn is_over(&self, now: Instant) -> bool {
        self.taken.is_some_and(|at| now >= at + DRIVEN_FOR)
    }

    pub fn says(&self) -> &'static str {
        match (self.car, self.taken) {
            (None, _) => "attend que l'hôte conduise une voiture",
            (_, None) => "attend que l'hôte en descende",
            _ => "a pris la voiture de l'hôte",
        }
    }

    pub fn took(&self) -> bool {
        self.taken.is_some()
    }
}
