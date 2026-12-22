//! What a pretend player makes appear and hands over: the scenarios `objets`, `cadeau` and
//! `hostile-partage`.

use std::time::{Duration, Instant};

use leonida_mp::*;

use crate::Scenario;
use crate::player::{CAR, HELICOPTER, PISTOL, PROTAGONISTS};

/// `objets`: the car comes, then the object, and both go this long before the player leaves.
pub const CAR_AT: f32 = 2.0;
pub const OBJECT_AT: f32 = 4.0;
pub const GONE_BEFORE_END: f32 = 4.0;
/// Where they stand from the host, in metres: on the ground beside them, out of the player's circle.
const CAR_FROM: [f32; 3] = [7.0, 3.0, 0.0];
const OBJECT_FROM: [f32; 3] = [0.0, 6.0, 0.0];
/// `cadeau`: the weapon is held out from here on, then the money, each until it is answered.
const GIFT_AT: f32 = 2.0;
const EACH: Duration = Duration::from_secs(1);
/// How many times a list says that there is nothing left.
const EMPTY_TIMES: u8 = 4;

/// What a player says of its things now, and what became of its gifts.
pub struct Share {
    /// The model of the object, by its 64-bit key; none without `--objet` until the host shares one.
    object: Option<u64>,
    /// Where the host stood when the first thing was made.
    around: Option<[f32; 3]>,
    said: Option<Instant>,
    before: (usize, usize),
    empties: u8,
    seq: u16,
    /// What was answered to each gift, in their order.
    pub answers: Vec<Reply>,
    /// The most things of a kind the host said it has.
    pub host_things: usize,
    /// The vehicles of the F4 menu it said it has, at first and last.
    pub host_cars: Option<(usize, usize)>,
}

impl Share {
    pub fn new(object: Option<u64>) -> Self {
        Self {
            object,
            around: None,
            said: None,
            before: (0, 0),
            empties: 0,
            seq: 0,
            answers: Vec::new(),
            host_things: 0,
            host_cars: None,
        }
    }

    /// A packet of another player of the session.
    pub fn heard(&mut self, p: &SharePacket, me: u32, host: Option<u32>) {
        if let ShareMsg::Things { kind: ThingKind::Vehicle, things } = &p.msg
            && host == Some(p.peer_id)
        {
            let first = self.host_cars.map_or(things.len(), |c| c.0);
            self.host_cars = Some((first, things.len()));
        }
        match &p.msg {
            ShareMsg::Answer { to, id, reply } if *to == me && usize::from(*id) == self.answers.len() + 1 => {
                self.answers.push(*reply);
            }
            ShareMsg::Things { kind, things } => {
                self.host_things = self.host_things.max(things.len());
                if *kind == ThingKind::Object && self.object.is_none() {
                    self.object = things.first().map(|t| t.model);
                }
            }
            _ => {}
        }
    }

    pub fn says_cars(&self) -> String {
        match self.host_cars {
            None => "l'hôte n'a partagé aucune voiture".to_owned(),
            Some((first, now)) => format!("voitures de l'hôte : {first} au début, {now} maintenant"),
        }
    }

    fn packet(&mut self, me: u32, msg: ShareMsg) -> Vec<u8> {
        self.seq = self.seq.wrapping_add(1);
        SharePacket { peer_id: me, seq: self.seq, msg }.encode()
    }

    /// What to send at `t` seconds of a run of `seconds`, the host being player `host` at `at`.
    pub fn due(
        &mut self,
        scenario: Scenario,
        (t, seconds): (f32, f32),
        (me, host): (u32, u32),
        at: [f32; 3],
        now: Instant,
    ) -> Vec<Vec<u8>> {
        match scenario {
            Scenario::Things => self.things(t, seconds, me, at, now),
            Scenario::Gift if t >= GIFT_AT && self.wait(EACH, now) => self.gift(me, host),
            Scenario::HostileShare => self.hostile(t, me, host, at),
            _ => Vec::new(),
        }
    }

    fn wait(&mut self, each: Duration, now: Instant) -> bool {
        let due = self.said.is_none_or(|at| now.duration_since(at) >= each);
        if due {
            self.said = Some(now);
        }
        due
    }

    fn things(&mut self, t: f32, seconds: f32, me: u32, at: [f32; 3], now: Instant) -> Vec<Vec<u8>> {
        let around = *self.around.get_or_insert(at);
        let there = |from: f32| t >= from && t < seconds - GONE_BEFORE_END;
        let beside = |from: [f32; 3]| vec3_add(around, from);
        let car = Thing {
            id: 1,
            flags: THING_COLOUR,
            model: CAR,
            pos: beside(CAR_FROM),
            turn: [90.0, 0.0, 0.0],
            colours: [[255, 64, 160], [0; 3]],
            ..Thing::default()
        };
        let object = self.object.map(|model| Thing { id: 2, model, pos: beside(OBJECT_FROM), ..Thing::default() });
        let cars = Vec::from_iter(there(CAR_AT).then_some(car));
        let objects = Vec::from_iter(object.filter(|_| there(OBJECT_AT)));
        let have = (cars.len(), objects.len());
        if have != self.before {
            (self.before, self.said) = (have, None);
            self.empties = EMPTY_TIMES;
        }
        if have == (0, 0) && self.empties == 0 || !self.wait(EACH, now) {
            return Vec::new();
        }
        self.empties = self.empties.saturating_sub(1);
        vec![
            self.packet(me, ShareMsg::Things { kind: ThingKind::Vehicle, things: cars }),
            self.packet(me, ShareMsg::Things { kind: ThingKind::Object, things: objects }),
        ]
    }

    fn gift(&mut self, me: u32, host: u32) -> Vec<Vec<u8>> {
        let offer = match self.answers.len() {
            0 => Offer { kind: OfferKind::Weapon, item: PISTOL, amount: 60 },
            1 => Offer { kind: OfferKind::Money, item: 0, amount: 5_000 },
            _ => return Vec::new(),
        };
        let id = self.answers.len() as u16 + 1;
        vec![self.packet(me, ShareMsg::Offer { to: host, id, offer })]
    }

    /// All a bad player can send, thirty times a second: the host's game has to go on as if it were
    /// nothing, with a few cars near the player at most.
    fn hostile(&mut self, t: f32, me: u32, host: u32, at: [f32; 3]) -> Vec<Vec<u8>> {
        let turn = (t * 30.0) as u16;
        let many = |model: fn(usize) -> u64, near: f32| -> Vec<Thing> {
            let one = |i: usize| Thing {
                // Other numbers each time: made and taken away without an end.
                id: turn.wrapping_mul(MAX_THINGS as u16).wrapping_add(i as u16).max(1),
                flags: 0xFF,
                model: model(i),
                pos: [at[0] + near * (i as f32 + 1.0), at[1], at[2]],
                turn: [f32::NAN, 1.0e9, -1.0e9],
                vel: [f32::INFINITY, 1.0e9, 0.0],
                item: u32::MAX,
                amount: u16::MAX,
                colours: [[255; 3]; 2],
            };
            (0..MAX_THINGS).map(one).collect()
        };
        let cars: fn(usize) -> u64 = |_| CAR;
        // A character as a vehicle, a vehicle as a character, numbers of nothing.
        let wrong: fn(usize) -> u64 =
            |i| [PROTAGONISTS[0], HELICOPTER, 0, u64::MAX, u64::from(PISTOL), 1][i % 6];
        let mut out: Vec<Vec<u8>> = ThingKind::ALL
            .into_iter()
            .map(|kind| self.packet(me, ShareMsg::Things { kind, things: many(wrong, 3.0) }))
            .collect();
        out.push(self.packet(me, ShareMsg::Things { kind: ThingKind::Vehicle, things: many(cars, 4.0) }));
        // Kilometres away; in the name of the host, and of nobody.
        out.push(self.packet(me, ShareMsg::Things { kind: ThingKind::Vehicle, things: many(cars, 900.0) }));
        out.push(self.packet(host, ShareMsg::Things { kind: ThingKind::Vehicle, things: Vec::new() }));
        out.push(self.packet(0, ShareMsg::Things { kind: ThingKind::Vehicle, things: Vec::new() }));
        // Gifts nobody asked for, as much as fits, and the ground's weapons of the host.
        for kind in OfferKind::ALL {
            let offer = Offer { kind, item: u32::MAX, amount: u32::MAX };
            out.push(self.packet(me, ShareMsg::Offer { to: host, id: turn, offer }));
        }
        out.push(self.packet(me, ShareMsg::Take { owner: host, id: turn }));
        out.push(self.packet(me, ShareMsg::Taken { by: host, id: turn }));
        out.push(self.packet(me, ShareMsg::Answer { to: host, id: turn, reply: Reply::Yes }));
        // Damaged: places that are no numbers, a list cut short, one with too much after it.
        let mut bad = self.packet(me, ShareMsg::Things { kind: ThingKind::Vehicle, things: many(cars, 4.0) });
        bad[28..32].copy_from_slice(&f32::NAN.to_le_bytes());
        out.push(bad.clone());
        out.push(bad[..bad.len() / 2].to_vec());
        bad.extend([0xFF; 40]);
        out.push(bad);
        out
    }
}
