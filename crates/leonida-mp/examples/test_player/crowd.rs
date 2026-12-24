//! A full street around a real guest, as a real evening has it: `--heberge SECRET --scenario rue`.
//!
//! The pretend host had four cars that go, and every trial with it ran well. Here are as many as a city has: cars that go
//! round their blocks, brake, stop at a corner and go on, each with a driver and one in three with passengers; cars that are
//! parked, people who walk, aircraft and boats. A few of them leave and others come at every second. They are told as the
//! game's host tells its own (`leonida-coop`'s `leonida_far.rs`): what goes at every picture, what stands a few times and
//! then now and then, who sits where, the list again as soon as it is another.
//!
//! The ground is flat and nobody asks the map: the guest had better stand in a wide, even place. The models are read from a
//! file (`--modeles`), for no list of the game's is in here.

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, TAU};

use leonida_mp::edge::{CARS_GO_M, PEOPLE_ARE_M};
use leonida_mp::named::{COLOURS_MOST, CarColours, ColoursPacket, NamedPacket, WHOLE};
use leonida_mp::riders::{Rider, Riders, RidersPacket};
use leonida_mp::turned::{Turned, TurnedPacket};
use leonida_mp::*;

/// How many there are of each, and how many cars a second are others than before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counts {
    pub cars: u32,
    pub people: u32,
    pub parked: u32,
    pub turnover: f32,
}

/// The models, by their 64-bit keys: `voiture 0x...`, `personne`, `avion` or `bateau`, one a line; `#` begins a remark.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Models {
    pub cars: Vec<u64>,
    pub people: Vec<u64>,
    pub aircraft: Vec<u64>,
    pub boats: Vec<u64>,
}

impl Models {
    pub fn read(text: &str) -> Result<Self, String> {
        let mut all = Self::default();
        for (i, line) in text.lines().enumerate() {
            let mut words = line.split('#').next().unwrap_or("").split_whitespace();
            let Some(kind) = words.next() else { continue };
            let key = words.next().and_then(|v| u64::from_str_radix(v.strip_prefix("0x")?, 16).ok()).filter(|key| *key != 0);
            let to = match kind {
                "voiture" => &mut all.cars,
                "personne" => &mut all.people,
                "avion" => &mut all.aircraft,
                "bateau" => &mut all.boats,
                _ => return Err(format!("ligne {} : « {kind} » n'est ni voiture, ni personne, ni avion, ni bateau", i + 1)),
            };
            to.push(key.ok_or_else(|| format!("ligne {} : il faut une clé 0x...", i + 1))?);
        }
        if all.cars.is_empty() || all.people.is_empty() {
            return Err("il faut au moins une voiture et une personne".to_owned());
        }
        Ok(all)
    }
}

/// The same street at every start.
struct Dice(u64);

impl Dice {
    fn part(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, least: f32, most: f32) -> f32 {
        least + (most - least) * self.part()
    }

    fn one_of(&mut self, all: &[u64]) -> u64 {
        all.get((self.part() * all.len() as f32) as usize).copied().unwrap_or(0)
    }
}

/// The blocks between the streets, in metres, and how far out there are some.
const BLOCK: [f32; 2] = [90.0, 180.0];
const CITY_M: f32 = 600.0;
/// The nearest street goes by this far to the west of the guest: the host plays its round to the east.
const STREET_M: f32 = 20.0;
/// From the middle of the street to the lane, to what is parked and to those who walk.
const LANE_M: f32 = 2.0;
const KERB_M: f32 = 4.6;
const WALK_M: f32 = 7.0;
const PEOPLE_WITHIN_M: f32 = 230.0;
/// A corner is taken at this speed.
const CORNER_MPS: f32 = 6.0;
const CORNER_M: f32 = 6.0;
/// From one car's middle to the next one's.
const APART_M: f32 = 9.0;
/// A car's middle is lower than a standing person's.
const DROP_M: f32 = 0.35;

/// Once round a block, to the right at each corner: with the traffic on the right two of them never cross.
#[derive(Clone, Copy, Debug)]
struct Way {
    middle: [f32; 2],
    half: [f32; 2],
    corner: f32,
}

impl Way {
    fn around(block: [i32; 2], guest: [f32; 3], in_m: f32) -> Self {
        // (The guest's own block goes from their nearest street to the east.)
        let middle = [
            guest[0] - STREET_M + BLOCK[0] * (block[0] as f32 + 0.5),
            guest[1] + BLOCK[1] * block[1] as f32,
        ];
        Self { middle, half: BLOCK.map(|m| m / 2.0 - in_m), corner: CORNER_M }
    }

    /// How long each side is without its corners: to the north, east, south and west.
    fn side(&self, side: usize) -> f32 {
        2.0 * (self.half[1 - side % 2] - self.corner)
    }

    fn turn_m(&self) -> f32 {
        self.corner * FRAC_PI_2
    }

    fn length(&self) -> f32 {
        (0..4).map(|side| self.side(side) + self.turn_m()).sum()
    }

    /// Where `m` metres along it is, and the way ahead there in degrees; how far the next corner is, 0 in one.
    fn at(&self, m: f32) -> ([f32; 2], f32, f32) {
        let mut m = m.rem_euclid(self.length());
        let mut side = 0;
        while side < 3 && m >= self.side(side) + self.turn_m() {
            m -= self.side(side) + self.turn_m();
            side += 1;
        }
        // On the way north along the west side, turned to the right once for each side.
        let (across, along) = (self.half[side % 2], self.half[1 - side % 2]);
        let (x, y, more, left) = if m < self.side(side) {
            (-across, -along + self.corner + m, 0.0, self.side(side) - m)
        } else {
            let turn = (m - self.side(side)) / self.corner;
            let (sin, cos) = turn.sin_cos();
            (-across + self.corner * (1.0 - cos), along - self.corner * (1.0 - sin), turn, 0.0)
        };
        let (dx, dy) = match side {
            0 => (x, y),
            1 => (y, -x),
            2 => (-x, -y),
            _ => (-y, x),
        };
        let yaw = -(FRAC_PI_2 * side as f32 + more).to_degrees();
        ([self.middle[0] + dx, self.middle[1] + dy], yaw.rem_euclid(360.0), left)
    }
}

#[derive(Clone, Debug)]
struct Car {
    block: [i32; 2],
    m: f32,
    speed: f32,
    /// What it speeds up to on a straight.
    cruises: f32,
    /// It stops at the next corner, and for so long; or waits there now.
    stops_s: f32,
    waits_s: f32,
    /// It brakes hard for something, for so long.
    startled_s: f32,
}

#[derive(Clone, Debug)]
struct Walker {
    block: [i32; 2],
    m: f32,
    back: bool,
    pace: f32,
    /// How fast they went just now.
    goes: f32,
    stands_s: f32,
}

/// Round and round: an aircraft, or a boat that sails.
#[derive(Clone, Copy, Debug)]
struct Circles {
    middle: [f32; 3],
    radius: f32,
    speed: f32,
    m: f32,
    flies: bool,
}

#[derive(Clone, Debug)]
enum Moves {
    Drives(Car),
    Walks(Walker),
    Circles(Circles),
    Stands,
}

struct One {
    /// It is on the guest's list.
    on: bool,
    moves: Moves,
    is: WorldSyncEntity,
    riders: Vec<Rider>,
    colours: [Option<[u8; 3]>; 2],
    told: Told,
}

/// What a guest was told of one, and when, in ms.
#[derive(Default)]
struct Told {
    word: Option<WorldSyncEntity>,
    ms: u64,
    stood_ms: u64,
    times: u8,
    colours_ms: u64,
    state_ms: u64,
    riders: u8,
    riders_ms: u64,
}

/// As the game's host has it.
const FIRST_AT_ONCE: usize = 33;
const SAID_AGAIN_MS: [u64; 2] = [200, 1_200];
const STANDS_SAID_MS: [u64; 2] = [5_000, 20_000];
const FAR_M: f32 = 150.0;
const NAMED_MS: u64 = 1_000;
const CHOSEN_MS: u64 = 300;
const STATES_AT_ONCE: usize = 3;
const STATE_MS: u64 = 3_000;
const COLOURS_MS: u64 = 10_000;
const RIDERS_MS: [u64; 2] = [100, 3_000];
const TURNED_MS: u64 = 100;

/// Of a host that leaves the guest and comes back (`leaves.rs`): where the two are, and whether the guest has its street;
/// and where it was when it last had cars parked around it.
#[derive(Clone, Copy, Debug)]
struct Apart {
    host: [f32; 3],
    guest: [f32; 3],
    shares: Option<u16>,
    parked: [f32; 2],
}

/// From how near one comes onto a guest's list, and how far it goes off it: cars and people, as a real host does.
const LISTED_M: [(f32, f32); 2] = [(600.0, 640.0), (320.0, 360.0)];
/// Cars are parked anew once the host is this much farther on.
const PARKS_EVERY_M: f32 = 30.0;

pub struct Crowd {
    /// Where the guest was met: the blocks are laid out from there.
    guest: [f32; 3],
    /// `None`: the host stays with the guest.
    apart: Option<Apart>,
    counts: Counts,
    models: Models,
    dice: Dice,
    all: BTreeMap<u32, One>,
    last_id: u32,
    seq: u16,
    /// Of a change that is not due yet, the part that is.
    turned_over: [f32; 2],
    named_ms: u64,
    another_list: bool,
    turned_ms: u64,
    /// For the line it prints: how many came and went since the start.
    pub came: u32,
    pub went: u32,
}

impl Crowd {
    /// The street around where the guest stands.
    pub fn new(guest: [f32; 3], counts: Counts, models: Models) -> Self {
        let mut crowd = Self {
            guest,
            apart: None,
            counts,
            models,
            dice: Dice(0x9E37_79B9_7F4A_7C15),
            all: BTreeMap::new(),
            last_id: 0x0100_0000,
            seq: 0,
            turned_over: [0.0; 2],
            named_ms: 0,
            another_list: true,
            turned_ms: 0,
            came: 0,
            went: 0,
        };
        for _ in 0..counts.cars {
            crowd.a_car_comes(0.0);
        }
        for _ in 0..counts.people {
            crowd.somebody_comes(0.0);
        }
        crowd.what_is_parked();
        crowd.what_flies_and_sails();
        (crowd.came, crowd.went) = (0, 0);
        crowd
    }

    fn add(&mut self, model: u64, is_veh: bool, moves: Moves) {
        self.last_id += 1;
        let colour: [u8; 3] = std::array::from_fn(|_| (self.dice.part() * 255.0) as u8);
        let colours = if is_veh { [Some(colour); 2] } else { [None; 2] };
        let driver = if matches!(moves, Moves::Drives(_) | Moves::Circles(_)) { WORLD_ENT_FLAG_HAS_DRIVER } else { 0 };
        let is = WorldSyncEntity { net_id: self.last_id, is_veh, model_hash: model, flags: driver, ..Default::default() };
        let mut riders = Vec::new();
        if driver != 0 {
            // One car in three has passengers, one to three of them.
            let more = if self.dice.part() < 1.0 / 3.0 { 1 + (self.dice.part() * 3.0) as u8 } else { 0 };
            for seat in 0..=more {
                riders.push(Rider { seat, model: self.dice.one_of(&self.models.people), outfit: 0 });
            }
        }
        // (Of a host that leaves, what is on the list is looked at after this.)
        let on = self.apart.is_none();
        let mut one = One { on, moves, is, riders, colours, told: Told::default() };
        one.is_where(self.guest);
        self.all.insert(self.last_id, one);
        self.another_list = true;
        self.came += 1;
    }

    /// Around whom the street is: the guest, or a host that leaves them.
    fn middle(&self) -> [f32; 3] {
        self.apart.map_or(self.guest, |apart| apart.host)
    }

    /// Some block, the nearer the likelier, but none that comes nearer to the middle than about `from_m`.
    fn block(&mut self, within_m: f32, from_m: f32) -> [i32; 2] {
        let middle = self.middle();
        let [x, y] = [middle[0] - self.guest[0], middle[1] - self.guest[1]];
        loop {
            let away = from_m + (within_m - from_m) * self.dice.part().powf(1.4);
            let (sin, cos) = (TAU * self.dice.part()).sin_cos();
            let block =
                [((x + away * cos + STREET_M) / BLOCK[0]).floor() as i32, ((y + away * sin) / BLOCK[1]).round() as i32];
            let way = Way::around(block, self.guest, 0.0);
            let off = |i: usize| ((way.middle[i] - middle[i]).abs() - way.half[i]).max(0.0);
            if from_m == 0.0 || off(0).hypot(off(1)) >= from_m * 0.5 {
                return block;
            }
        }
    }

    fn a_car_comes(&mut self, from_m: f32) {
        let (mut block, mut m) = ([0, 0], 0.0);
        let within_m = if self.apart.is_some() { CARS_GO_M - 20.0 } else { CITY_M - 80.0 };
        for _ in 0..60 {
            block = self.block(within_m, from_m);
            m = self.dice.part() * Way::around(block, self.guest, LANE_M).length();
            let near = self.apart.is_none() || self.is_within(block, LANE_M, m, within_m);
            if near && self.room_there(block, m) {
                break;
            }
        }
        let cruises = self.dice.between(8.0, 20.0);
        let speed = self.dice.between(4.0, CORNER_MPS);
        let car = Car { block, m, speed, cruises, stops_s: 0.0, waits_s: 0.0, startled_s: 0.0 };
        let model = self.dice.one_of(&self.models.cars);
        self.add(model, true, Moves::Drives(car));
    }

    /// Whether that place on the way round a block is within so far of the middle.
    fn is_within(&self, block: [i32; 2], in_m: f32, m: f32, far_m: f32) -> bool {
        let (at, middle) = (Way::around(block, self.guest, in_m).at(m).0, self.middle());
        (at[0] - middle[0]).hypot(at[1] - middle[1]) <= far_m
    }

    /// Whether a car can be put there: none is near it on its way round.
    fn room_there(&self, block: [i32; 2], m: f32) -> bool {
        let length = Way::around(block, self.guest, LANE_M).length();
        self.all.values().all(|one| match &one.moves {
            Moves::Drives(car) if car.block == block => {
                let ahead = (car.m - m).rem_euclid(length);
                ahead.min(length - ahead) > APART_M + 30.0
            }
            _ => true,
        })
    }

    fn somebody_comes(&mut self, from_m: f32) {
        let within_m = if self.apart.is_some() { PEOPLE_ARE_M - 5.0 } else { PEOPLE_WITHIN_M };
        let (mut block, mut m) = ([0, 0], 0.0);
        for _ in 0..60 {
            block = self.block(within_m, from_m);
            m = self.dice.part() * Way::around(block, self.guest, WALK_M).length();
            if self.apart.is_none() || self.is_within(block, WALK_M, m, within_m) {
                break;
            }
        }
        let pace = if self.dice.part() < 0.06 { 3.4 } else { self.dice.between(1.0, 1.7) };
        let walker = Walker { block, m, back: self.dice.part() < 0.5, pace, goes: pace, stands_s: 0.0 };
        let model = self.dice.one_of(&self.models.people);
        self.add(model, false, Moves::Walks(walker));
    }

    /// Along the kerbs of the nearer blocks, one behind the other.
    fn what_is_parked(&mut self) {
        let mut places = Vec::new();
        for (x, y) in (-4..=4).flat_map(|x| (-2..=2).map(move |y| (x, y))) {
            let way = Way::around([x, y], self.guest, KERB_M);
            for i in 0..(way.length() / 7.5) as i32 {
                let (at, yaw, corner) = way.at(7.5 * i as f32);
                let away = (at[0] - self.guest[0]).hypot(at[1] - self.guest[1]);
                if corner > 6.0 && (12.0..350.0).contains(&away) && self.dice.part() < 0.4 {
                    places.push((away + 60.0 * self.dice.part(), at, yaw));
                }
            }
        }
        places.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, at, yaw) in places.into_iter().take(self.counts.parked as usize) {
            let model = self.dice.one_of(&self.models.cars);
            self.add(model, true, Moves::Stands);
            if let Some(one) = self.all.get_mut(&self.last_id) {
                (one.is.pos, one.is.heading_deg) = ([at[0], at[1], self.guest[2] - DROP_M], yaw);
            }
        }
    }

    fn what_flies_and_sails(&mut self) {
        let [x, y, z] = self.guest;
        let air = [([x, y, z + 90.0], 260.0, 32.0), ([x + 500.0, y, z + 160.0], 420.0, 55.0), ([x, y - 600.0, z + 230.0], 700.0, 70.0)];
        for (middle, radius, speed) in air {
            let model = self.dice.one_of(&self.models.aircraft);
            if model != 0 {
                self.add(model, true, Moves::Circles(Circles { middle, radius, speed, m: 0.0, flies: true }));
            }
        }
        for i in 0..5 {
            let model = self.dice.one_of(&self.models.boats);
            if model != 0 {
                let middle = [x + 700.0, y - 300.0 + 150.0 * i as f32, z - 1.0];
                let speed = 4.0 + 2.0 * i as f32;
                self.add(model, true, Moves::Circles(Circles { middle, radius: 45.0, speed, m: 0.0, flies: false }));
            }
        }
    }

    /// The host is at `host` now and the guest at `guest`, who has the host's street or not (`shares`: how far around the
    /// host what stands is its own). What is as far from the host as its game has nothing any more goes, and as many come.
    pub fn follows(&mut self, host: [f32; 3], guest: [f32; 3], shares: Option<u16>) {
        let begins = self.apart.is_none();
        let parked = self.apart.map_or([f32::INFINITY; 2], |was| was.parked);
        self.apart = Some(Apart { host, guest, shares, parked });
        let away = |one: &One, from: [f32; 3]| (one.is.pos[0] - from[0]).hypot(one.is.pos[1] - from[1]);
        let far: Vec<(u32, usize)> = self
            .all
            .iter()
            .filter_map(|(id, one)| {
                let (which, far_m) = match one.moves {
                    Moves::Drives(_) => (0, CARS_GO_M),
                    Moves::Walks(_) => (1, PEOPLE_ARE_M),
                    Moves::Stands => (2, CARS_GO_M),
                    Moves::Circles(_) => return None,
                };
                (away(one, host) > far_m).then_some((*id, which))
            })
            .collect();
        for (id, which) in far {
            self.all.remove(&id);
            self.went += 1;
            // (At the edge of what the host's game has, but for the first time.)
            match which {
                0 => self.a_car_comes(if begins { 0.0 } else { CARS_GO_M - 100.0 }),
                1 => self.somebody_comes(if begins { 0.0 } else { PEOPLE_ARE_M - 60.0 }),
                _ => {}
            }
        }
        if !((host[0] - parked[0]).hypot(host[1] - parked[1]) < PARKS_EVERY_M) {
            self.park_around(host);
        }
        for one in self.all.values_mut() {
            let on = match one.moves {
                Moves::Circles(_) => true,
                _ if shares.is_none() => false,
                _ => {
                    let (from, until) = LISTED_M[usize::from(!one.is.is_veh)];
                    away(one, guest) <= if one.on { until } else { from }
                }
            };
            if on != one.on {
                (one.on, one.told) = (on, Told::default());
                self.another_list = true;
            }
        }
    }

    /// Along the kerbs within what the host's game parks around it, where nothing stands yet. The same places are taken each
    /// time the host comes by, by other cars.
    fn park_around(&mut self, host: [f32; 3]) {
        if let Some(apart) = &mut self.apart {
            apart.parked = [host[0], host[1]];
        }
        let stand = |crowd: &Self| -> Vec<[f32; 3]> {
            crowd.all.values().filter(|one| matches!(one.moves, Moves::Stands)).map(|one| one.is.pos).collect()
        };
        let stand = stand(self);
        let block = [0, 1].map(|i| (host[i] - self.guest[i]) / BLOCK[i]).map(|b| b.round() as i32);
        let mut places = Vec::new();
        for (x, y) in (-4..=4).flat_map(|x| (-2..=2).map(move |y| (block[0] + x, block[1] + y))) {
            let way = Way::around([x, y], self.guest, KERB_M);
            for i in 0..(way.length() / 7.5) as i32 {
                let (at, yaw, corner) = way.at(7.5 * i as f32);
                let away = (at[0] - host[0]).hypot(at[1] - host[1]);
                let of_the_guest = (at[0] - self.guest[0]).hypot(at[1] - self.guest[1]);
                let taken = Dice((x as u64).wrapping_mul(0x9E37_79B9) ^ (y as u64).wrapping_mul(0x85EB_CA6B) ^ (i as u64 + 1) << 40).part() < 0.4;
                let free = stand.iter().all(|s| (s[0] - at[0]).hypot(s[1] - at[1]) > 5.0);
                if corner > 6.0 && of_the_guest > 12.0 && away < CARS_GO_M - 5.0 && taken && free {
                    places.push((away, at, yaw));
                }
            }
        }
        places.sort_by(|a, b| a.0.total_cmp(&b.0));
        let room = (self.counts.parked as usize).saturating_sub(stand.len());
        for (_, at, yaw) in places.into_iter().take(room) {
            let model = self.dice.one_of(&self.models.cars);
            self.add(model, true, Moves::Stands);
            if let Some(one) = self.all.get_mut(&self.last_id) {
                (one.is.pos, one.is.heading_deg) = ([at[0], at[1], self.guest[2] - DROP_M], yaw);
            }
        }
    }

    /// `dt` seconds later.
    pub fn step(&mut self, dt: f32) {
        self.others_come(dt);
        // Where the cars of each block are on their way round.
        let mut round: BTreeMap<[i32; 2], Vec<f32>> = BTreeMap::new();
        for one in self.all.values() {
            if let Moves::Drives(car) = &one.moves {
                round.entry(car.block).or_default().push(car.m);
            }
        }
        let Self { all, dice, guest, .. } = self;
        for one in all.values_mut() {
            match &mut one.moves {
                Moves::Drives(car) => {
                    let way = Way::around(car.block, *guest, LANE_M);
                    let length = way.length();
                    let gaps = round[&car.block].iter().map(|m| (m - car.m).rem_euclid(length)).filter(|gap| *gap > 0.001);
                    let gap = gaps.fold(length, f32::min);
                    car.step(&way, gap, dice, dt);
                }
                Moves::Walks(walker) => walker.step(dice, dt),
                Moves::Circles(round) => round.m += round.speed * dt,
                Moves::Stands => continue,
            }
            one.is_where(*guest);
        }
    }

    /// Some of them go and others come: most of them far from the guest, as it is at the edge of what a host tells.
    fn others_come(&mut self, dt: f32) {
        for (which, part, edge_m) in [(0, 1.0, 140.0), (1, 0.9, 70.0)] {
            self.turned_over[which] += self.counts.turnover * part * dt;
            while self.turned_over[which] >= 1.0 {
                self.turned_over[which] -= 1.0;
                let from_m = if self.dice.part() < 0.1 { 25.0 } else { edge_m };
                let of = |one: &One| matches!((&one.moves, which), (Moves::Drives(_), 0) | (Moves::Walks(_), 1));
                let middle = self.middle();
                let away = |one: &One| (one.is.pos[0] - middle[0]).hypot(one.is.pos[1] - middle[1]);
                let may: Vec<u32> = self.all.iter().filter(|(_, one)| of(one) && away(one) > from_m).map(|(id, _)| *id).collect();
                let Some(goes) = may.get((self.dice.part() * may.len() as f32) as usize) else { continue };
                self.all.remove(goes);
                self.went += 1;
                if which == 0 { self.a_car_comes(from_m) } else { self.somebody_comes(from_m) }
            }
        }
    }

    /// How many go, and how many of them have somebody beside the driver.
    pub fn who_goes(&self) -> (usize, usize) {
        let drives = || self.all.values().filter(|one| !one.riders.is_empty());
        (drives().count(), drives().filter(|one| one.riders.len() > 1).count())
    }

    /// What the host says of all that at this picture. `now_ms`: its own time, never 0.
    pub fn told(&mut self, host: u32, now_ms: u64) -> Vec<Vec<u8>> {
        let guest = self.apart.map_or(self.guest, |apart| apart.guest);
        let away = |is: &WorldSyncEntity| (is.pos[0] - guest[0]).hypot(is.pos[1] - guest[1]);
        let mut news: Vec<(f32, u32)> =
            self.all.iter().filter(|(_, one)| one.on && one.told.word.is_none()).map(|(id, one)| (away(&one.is), *id)).collect();
        news.sort_by(|a, b| a.0.total_cmp(&b.0));
        let waits: Vec<u32> = news.into_iter().skip(FIRST_AT_ONCE).map(|one| one.1).collect();
        let (mut cars, mut people, mut colours, mut riders, mut states) = (vec![], vec![], vec![], vec![], vec![]);
        for (id, one) in self.all.iter_mut().filter(|(id, one)| one.on && !waits.contains(id)) {
            let far = away(&one.is) > FAR_M;
            let told = &mut one.told;
            let other = told.word.is_none_or(|was| was.pos != one.is.pos || was.vel != one.is.vel);
            let again = match SAID_AGAIN_MS.get(usize::from(told.times)) {
                Some(after) => now_ms >= told.stood_ms + after,
                None => now_ms.saturating_sub(told.ms) >= STANDS_SAID_MS[usize::from(far)],
            };
            if other || again {
                (told.stood_ms, told.times) = if other { (now_ms, 0) } else { (told.stood_ms, told.times.saturating_add(1)) };
                (told.word, told.ms) = (Some(one.is), now_ms);
                if one.is.is_veh { cars.push(one.is) } else { people.push(one.is) }
            }
            if one.is.is_veh {
                if told.colours_ms == 0 || now_ms.saturating_sub(told.colours_ms) >= COLOURS_MS {
                    told.colours_ms = now_ms;
                    colours.push(CarColours { net_id: *id, colours: one.colours });
                }
                let every_ms = RIDERS_MS[usize::from(told.riders >= 3)];
                if !one.riders.is_empty() && (told.riders_ms == 0 || now_ms.saturating_sub(told.riders_ms) >= every_ms) {
                    (told.riders, told.riders_ms) = (told.riders.saturating_add(1), now_ms);
                    riders.push(Riders { net_id: *id, all: one.riders.clone() });
                }
            } else if (told.state_ms == 0 || now_ms.saturating_sub(told.state_ms) >= STATE_MS) && states.len() < STATES_AT_ONCE {
                told.state_ms = now_ms;
                states.push(CoopEventKind::WorldNpcCombatState {
                    net_ent_id: *id,
                    weapon_hash: 0,
                    health_pct: 100,
                    flags: 0,
                    outfit_hash: 0,
                });
            }
        }
        let at_ms = now_ms as u32;
        let mut packets = streets::encode(host, &cars, &people, at_ms);
        packets.extend(self.list(host, now_ms));
        if now_ms.saturating_sub(self.turned_ms) >= TURNED_MS {
            self.turned_ms = now_ms;
            packets.push(TurnedPacket { host_peer_id: host, at_ms, things: self.leans() }.encode());
        }
        packets.extend(colours.chunks(COLOURS_MOST).map(|cars| ColoursPacket { host_peer_id: host, cars: cars.to_vec() }.encode()));
        packets.extend(RidersPacket::of(host, at_ms, riders).iter().map(RidersPacket::encode));
        packets.extend(states.into_iter().map(|kind| CoopEvent { peer_id: host, kind }.encode()));
        packets
    }

    /// All there is, once a second, and soon after it is another.
    fn list(&mut self, host: u32, now_ms: u64) -> Vec<Vec<u8>> {
        let since = now_ms.saturating_sub(self.named_ms);
        if self.named_ms != 0 && since < NAMED_MS && !(self.another_list && since >= CHOSEN_MS) {
            return Vec::new();
        }
        (self.named_ms, self.another_list, self.seq) = (now_ms, false, self.seq.wrapping_add(1));
        let of = |vehicle: bool| self.all.iter().filter(|(_, one)| one.on && one.is.is_veh == vehicle).map(|(id, _)| *id).collect();
        let list = NamedPacket {
            host_peer_id: host,
            seq: self.seq,
            shares: self.apart.is_none_or(|apart| apart.shares.is_some()),
            reach: [WHOLE; 4],
            vehicles: of(true),
            people: of(false),
            long: None,
        };
        let (centre, stands_m) = match self.apart {
            None => (self.guest, CITY_M as u16),
            Some(Apart { host, shares: Some(stands_m), .. }) => (host, stands_m),
            Some(_) => ([0.0; 3], 0),
        };
        list.in_parts([centre[0] as i32, centre[1] as i32], stands_m).iter().map(NamedPacket::encode).collect()
    }

    /// The aircraft lie in their bends.
    fn leans(&self) -> Vec<Turned> {
        let banks = |one: &One| match one.moves {
            Moves::Circles(c) if c.flies => Some([3.0, -(c.speed * c.speed / (9.81 * c.radius)).atan().to_degrees()]),
            _ => None,
        };
        self.all.iter().filter_map(|(id, one)| Some(Turned { net_id: *id, lean: banks(one)? })).collect()
    }
}

impl One {
    fn is_where(&mut self, guest: [f32; 3]) {
        let is = &mut self.is;
        let ahead = |yaw: f32, speed: f32| {
            let (sin, cos) = yaw.to_radians().sin_cos();
            [-sin * speed, cos * speed, 0.0]
        };
        match &self.moves {
            Moves::Drives(car) => {
                let (at, yaw, _) = Way::around(car.block, guest, LANE_M).at(car.m);
                (is.pos, is.heading_deg, is.vel) = ([at[0], at[1], guest[2] - DROP_M], yaw, ahead(yaw, car.speed));
            }
            Moves::Walks(walker) => {
                let (at, yaw, _) = Way::around(walker.block, guest, WALK_M).at(walker.m);
                let yaw = if walker.back { (yaw + 180.0) % 360.0 } else { yaw };
                (is.pos, is.heading_deg, is.vel) = ([at[0], at[1], guest[2]], yaw, ahead(yaw, walker.goes));
            }
            Moves::Circles(c) => {
                let angle = c.m / c.radius;
                let (sin, cos) = angle.sin_cos();
                let yaw = angle.to_degrees().rem_euclid(360.0);
                is.pos = [c.middle[0] + c.radius * cos, c.middle[1] + c.radius * sin, c.middle[2]];
                (is.heading_deg, is.vel) = (yaw, ahead(yaw, c.speed));
            }
            Moves::Stands => {}
        }
    }
}

impl Car {
    /// `gap`: how far ahead the next one is.
    fn step(&mut self, way: &Way, gap: f32, dice: &mut Dice, dt: f32) {
        const PULLS: f32 = 3.0;
        const BRAKES: f32 = 4.5;
        const STARTLED: f32 = 8.0;
        let corner = way.at(self.m).2;
        // What it may go so as to go `then` in `m` metres.
        let by = |m: f32, then: f32| (then * then + 2.0 * (BRAKES - 1.0) * m.max(0.0)).sqrt();
        let mut wanted = if corner == 0.0 { CORNER_MPS } else { self.cruises.min(by(corner - 1.0, CORNER_MPS)) };
        if self.stops_s > 0.0 && corner > 0.0 {
            wanted = wanted.min(by(corner - 3.0, 0.0));
            if corner < 4.0 {
                (self.waits_s, self.stops_s) = (self.stops_s, 0.0);
            }
        }
        if self.waits_s > 0.0 {
            self.waits_s -= dt;
            wanted = 0.0;
        }
        // (With no room left before the one ahead it stands.)
        wanted = wanted.min(by(gap - APART_M, 0.0)).min((gap - APART_M).max(0.0) / 1.2);
        self.startled_s -= dt;
        if self.startled_s <= 0.0 && dice.part() < dt / 45.0 {
            self.startled_s = dice.between(0.8, 1.8);
        }
        let startled = self.startled_s > 0.0;
        let brakes = if startled || gap < APART_M + 1.0 { STARTLED } else { BRAKES };
        let to = if startled { 0.0 } else { wanted };
        self.speed = (self.speed + (to - self.speed).clamp(-brakes * dt, PULLS * dt)).max(0.0);
        self.m = (self.m + self.speed * dt).rem_euclid(way.length());
        if corner > 0.0 && way.at(self.m).2 == 0.0 {
            // Around this corner: whether it stops at the next one.
            self.stops_s = if dice.part() < 0.45 { dice.between(2.0, 10.0) } else { 0.0 };
        }
    }
}

impl Walker {
    fn step(&mut self, dice: &mut Dice, dt: f32) {
        self.stands_s -= dt;
        if self.stands_s <= 0.0 && dice.part() < dt / 25.0 {
            self.stands_s = dice.between(3.0, 20.0);
        }
        self.goes = if self.stands_s > 0.0 { 0.0 } else { self.pace };
        self.m += if self.back { -self.goes } else { self.goes } * dt;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_mp::MAX_RELAY_INNER_PAYLOAD;

    const GUEST: [f32; 3] = [1_000.0, -2_000.0, 30.0];

    fn crowd(cars: u32, people: u32, turnover: f32) -> Crowd {
        let models = Models { cars: vec![1, 2, 3], people: vec![11, 12], aircraft: vec![21], boats: vec![31] };
        Crowd::new(GUEST, Counts { cars, people, parked: 120, turnover }, models)
    }

    #[test]
    fn the_models_are_read_from_a_file() {
        let read = Models::read("# rue\nvoiture 0x1F # une\n\npersonne 0xAB\navion 0x7\n").unwrap();
        assert_eq!(read, Models { cars: vec![0x1F], people: vec![0xAB], aircraft: vec![7], boats: vec![] });
        for wrong in ["voiture 0x1", "voiture 12\npersonne 0x1", "tank 0x1", "personne 0x0\nvoiture 0x2"] {
            assert!(Models::read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_way_round_a_block_is_closed_and_turns_to_the_right() {
        let way = Way::around([0, 0], GUEST, LANE_M);
        let step = 0.5;
        let mut turned = 0.0;
        for i in 0..(way.length() / step) as u32 {
            let ((a, yaw, _), (b, then, _)) = (way.at(i as f32 * step), way.at((i + 1) as f32 * step));
            let went = (b[0] - a[0]).hypot(b[1] - a[1]);
            assert!((0.45..0.502).contains(&went), "{went} m at {i}");
            let (sin, cos) = yaw.to_radians().sin_cos();
            assert!((b[0] - a[0]) * -sin + (b[1] - a[1]) * cos > 0.45, "it looks where it goes, at {i}");
            turned += shortest_angle_delta_deg(yaw, then);
        }
        assert!((turned + 360.0).abs() < 6.0, "{turned}");
        // The nearest lane goes by to the west of the guest.
        assert!((way.at(10.0).0[0] - (GUEST[0] - STREET_M + LANE_M)).abs() < 0.01);
    }

    /// A minute of it: no car runs into another nor jumps, all go as fast as they say, and there are always as many.
    #[test]
    fn the_street_goes_on_like_a_street() {
        let mut crowd = crowd(200, 150, 5.0);
        let there = |crowd: &Crowd| -> BTreeMap<u32, WorldSyncEntity> { crowd.all.iter().map(|(id, one)| (*id, one.is)).collect() };
        let drives = |e: &WorldSyncEntity| e.is_veh && e.flags != 0 && e.model_hash < 10;
        let (dt, mut stood, mut fast, mut harsh) = (1.0 / 30.0, 0, 0, 0);
        for _ in 0..1_800 {
            let was = there(&crowd);
            crowd.step(dt);
            let is = there(&crowd);
            for (id, one) in &is {
                let Some(was) = was.get(id) else { continue };
                let (went, speed) = (vec3_dist(one.pos, was.pos), vec3_len(one.vel));
                assert!((went / dt - speed).abs() < 0.6, "{id:#x} went {went} m at {speed} m/s");
                if drives(one) {
                    stood += u32::from(speed < 0.1);
                    fast += u32::from(speed > 12.0);
                    harsh += u32::from(vec3_len(was.vel) - speed > 6.0 * dt);
                }
            }
            let goes: Vec<[f32; 3]> = is.values().filter(|e| drives(e)).map(|e| e.pos).collect();
            assert_eq!(goes.len(), 200);
            for (i, a) in goes.iter().enumerate() {
                assert!(goes[..i].iter().all(|b| vec3_dist(*a, *b) > 3.3), "two cars in one place: {a:?}");
            }
        }
        // They stop, they go fast, and some brake hard.
        assert!(stood > 20_000 && fast > 20_000 && harsh > 500, "{stood}, {fast}, {harsh}");
        assert!((540..=580).contains(&crowd.came) && crowd.came == crowd.went, "{} came in a minute", crowd.came);
        let (go, with) = crowd.who_goes();
        assert!(go == 208 && (50..90).contains(&with), "{with} of {go} with passengers");
    }

    /// The host goes from 50 m to 800 m and back, at 100 km/h: its street goes with it, as much as it was; the guest is told
    /// of what they may see of it and of nothing once the street is their own, and of all of it anew when the host is back.
    #[test]
    fn the_street_goes_with_a_host_that_leaves() {
        let mut crowd = crowd(60, 80, 5.0);
        let at = |m: f32| [GUEST[0] + 8.0, GUEST[1] + m, GUEST[2]];
        let mut places: BTreeMap<u32, WorldSyncEntity> = BTreeMap::new();
        let mut parts: Vec<NamedPacket> = Vec::new();
        let (mut now_ms, mut lists) = (1_000u64, Vec::new());
        let mut meters: Vec<f32> = (0..800).map(|i| 50.0 + 0.93 * i as f32).collect();
        meters.extend(meters.clone().into_iter().rev());
        for (i, m) in meters.iter().enumerate() {
            let (host, shares) = (at(*m), *m < 600.0);
            crowd.step(1.0 / 30.0);
            crowd.follows(host, GUEST, shares.then_some(300));
            let count = |is: fn(&Moves) -> bool, far_m: f32| {
                let those = crowd.all.values().filter(|one| is(&one.moves));
                let away: Vec<f32> = those.map(|one| (one.is.pos[0] - host[0]).hypot(one.is.pos[1] - host[1])).collect();
                (away.len(), away.iter().all(|m| *m <= far_m))
            };
            assert_eq!(count(|m| matches!(m, Moves::Drives(_)), CARS_GO_M), (60, true), "at {m} m");
            assert_eq!(count(|m| matches!(m, Moves::Walks(_)), PEOPLE_ARE_M), (80, true), "at {m} m");
            let (parked, near) = count(|m| matches!(m, Moves::Stands), CARS_GO_M);
            assert!((90..=120).contains(&parked) && near, "{parked} parked at {m} m");
            now_ms += 33;
            for packet in crowd.told(7, now_ms) {
                match MycpPacket::decode(&packet).expect("a game reads it") {
                    MycpPacket::WorldSync(w) => places.extend(w.entities.iter().map(|e| (e.net_id, *e))),
                    MycpPacket::Named(n) => {
                        parts.retain(|p| p.seq == n.seq);
                        parts.push(n);
                        if parts.len() == usize::from(parts[0].long.unwrap().parts) {
                            let listed: Vec<u32> = parts.iter().flat_map(|p| p.vehicles.iter().chain(&p.people)).copied().collect();
                            places.retain(|id, _| listed.contains(id));
                            lists.push((i, parts[0].shares, listed.len(), places.len()));
                        }
                    }
                    _ => {}
                }
            }
        }
        let of = |from: usize, to: usize| lists.iter().filter(move |l| (from..to).contains(&l.0));
        // (Three aircraft and five boats are told all the time.)
        assert!(of(0, 200).all(|l| l.1 && l.2 > 200), "{:?}", of(0, 200).next());
        assert!(of(620, 980).all(|l| !l.1 && l.2 == 8 && l.3 <= 8));
        let (_, shares, listed, told) = *lists.last().unwrap();
        assert!(shares && listed > 200 && told + 12 >= listed, "{told} of {listed}");
    }

    /// What is said of it is what a game reads: all that is on the list is told, who drives is known, and what stands is not
    /// said at every picture.
    #[test]
    fn a_guest_is_told_all_of_it() {
        let mut crowd = crowd(120, 80, 5.0);
        let (mut places, mut drivers) = (BTreeMap::new(), BTreeMap::new());
        let (mut parts, mut bytes, mut words) = (Vec::new(), 0, 0);
        for i in 0..150u64 {
            crowd.step(1.0 / 30.0);
            let now_ms = 1_000 + i * 33;
            for packet in crowd.told(7, now_ms) {
                assert!(packet.len() <= MAX_RELAY_INNER_PAYLOAD, "{} bytes", packet.len());
                bytes += packet.len();
                match MycpPacket::decode(&packet).expect("a game reads it") {
                    MycpPacket::WorldSync(w) => {
                        assert_eq!(streets::at_ms(&packet), Some(now_ms as u32));
                        words += w.entities.len();
                        places.extend(w.entities.iter().map(|e| (e.net_id, *e)));
                    }
                    MycpPacket::Riders(r) => drivers.extend(r.cars.into_iter().map(|c| (c.net_id, c.all))),
                    MycpPacket::Named(n) => {
                        parts.retain(|p: &NamedPacket| p.seq == n.seq);
                        parts.push(n);
                    }
                    MycpPacket::Turned(t) => assert_eq!(t.things.len(), 3),
                    MycpPacket::Colours(_) | MycpPacket::Event(_) => {}
                    other => panic!("{other:?}"),
                }
            }
        }
        let listed: Vec<u32> = parts.iter().flat_map(|p| p.vehicles.iter().chain(&p.people)).copied().collect();
        assert_eq!(listed.len(), 120 + 80 + 120 + 8);
        assert!(listed.iter().all(|id| places.contains_key(id)));
        let goes = |id: &u32| places[id].is_veh && places[id].flags & WORLD_ENT_FLAG_HAS_DRIVER != 0;
        assert!(listed.iter().filter(|id| goes(id)).all(|id| drivers[id].iter().any(|r| r.seat == 0 && r.model != 0)));
        // Two hundred that go and a few words on the others, thirty times a second.
        assert!((150 * 130..150 * 230).contains(&words), "{words} words");
        assert!((60_000..400_000).contains(&(bytes / 5)), "{} bytes a second", bytes / 5);
    }
}
