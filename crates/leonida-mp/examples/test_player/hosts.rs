//! A pretend host that a real game joins, to see on one PC what a **guest** sees: `--heberge`.
//!
//! It opens a direct session on this PC, waits for the first guest's place and plays beside it, the same round of a
//! minute again and again ([`round`]): on foot, by car, at the trigger, with cars and passers-by of its streets around.
//! Its frames are those of a game: as many states a second as `--images` says, and a hitch now and then.

use std::f32::consts::TAU;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use leonida_invite::{Door, News, Secret, Way};
use leonida_mp::blows::BlowsPacket;
use leonida_mp::burns::{BurnsMsg, BurnsPacket};
use leonida_mp::*;

use crate::crowd::{Counts, Crowd, Models};
use crate::jumps::{Does, Jumps, Wanted};
use crate::leaves::Leaves;
use crate::line::{Line, Quality};
use crate::player::{CAR, PISTOL, PROTAGONISTS};
use crate::spoken::Spoken;
use crate::tape::{Between, Replay, Tape, flat};

const HOST_ID: u32 = 0x00C0_FFEE;
const SILENCE: Duration = Duration::from_secs(25);
/// The middle of the host's round is this far from where the first guest was met.
const ASIDE_M: f32 = 17.0;
const BY_CAR_M: f32 = 12.0;
/// On foot it walks around as the car drives, at the door on its inner side.
const ON_FOOT_M: f32 = BY_CAR_M - 1.8;
/// A car's middle is lower than a standing person's.
const CAR_DROP_M: f32 = 0.35;
const CAR_RGB: [u8; 3] = [255, 64, 160];
/// The host's car comes no nearer to a guest than this.
const CLEAR_M: f32 = 6.0;
/// How hard it brakes, in m/s².
const BRAKES: f32 = 7.0;
/// How far the key that gets into a car reaches.
const KEY_REACHES_M: f32 = 8.0;

#[derive(Debug, PartialEq)]
pub struct Hosting {
    pub port: u16,
    pub secret: Secret,
    pub seconds: u64,
    pub frames: u32,
    pub line: Quality,
    /// The model of the passers-by, by its key; without one there are only cars.
    pub people: Option<u64>,
    /// The model of what takes off 800 m away, and how many cars are parked around besides (`streets.rs`).
    pub aircraft: u64,
    pub parked: u32,
    /// Some of them, and a car, burn now and then.
    pub burns: bool,
    /// Whether some of the passers-by fall and die (`brawl.rs`).
    pub brawls: bool,
    /// Whether the host has one of them in its arms now and then (`carry.rs`).
    pub carries: bool,
    /// Instead of all these, a full street (`crowd.rs`): how many of each, and their models.
    pub street: Option<(Counts, Models)>,
    /// With it: the host leaves the guest and comes back, this fast, in km/h (`leaves.rs`).
    pub leaves: Option<u32>,
    /// Whether its game stands still now and then.
    pub freezes: bool,
    /// Instead of all that, the street of a real host, from this file (`tape.rs`).
    pub tape: Option<PathBuf>,
    /// The host calls the guest across the map to it, so many times (`jumps.rs`); it then goes on until that is done.
    pub jumps: Option<Wanted>,
}

/// It does so for this long, this often.
const FREEZES_S: f32 = 0.3;
const FREEZE_EVERY_S: f32 = 4.0;

/// What the host does at a moment of its round.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Stands,
    Walks,
    Runs,
    Jumps,
    /// Straight to the door of its car.
    ToTheCar,
    Aims {
        trigger: bool,
    },
    Drives,
}

/// How long the round is.
const ROUND_S: f32 = 60.0;
/// (From when on, what, and how fast: on foot in m/s at once, by car what it speeds up or brakes to.)
const ROUND: [(f32, Doing, f32); 17] = [
    (0.0, Doing::Stands, 0.0),
    (3.0, Doing::Walks, 1.4),
    (9.0, Doing::Runs, 4.5),
    (14.0, Doing::Stands, 0.0),
    (15.0, Doing::Runs, 4.5),
    (16.0, Doing::Stands, 0.0),
    (18.0, Doing::ToTheCar, 0.0),
    (22.0, Doing::Drives, 0.0),
    (24.0, Doing::Drives, 11.0),
    (37.0, Doing::Drives, 0.0),
    (41.0, Doing::Stands, 0.0),
    (44.0, Doing::Aims { trigger: false }, 0.0),
    (46.0, Doing::Aims { trigger: true }, 0.0),
    (49.0, Doing::Stands, 0.0),
    (51.0, Doing::Jumps, 0.0),
    (51.95, Doing::Stands, 0.0),
    (54.0, Doing::Walks, 1.4),
];
const TO_THE_CAR_S: f32 = 4.0;

fn round(t: f32) -> (Doing, f32) {
    let t = t % ROUND_S;
    let (_, doing, speed) = ROUND.iter().rev().find(|r| t >= r.0).unwrap_or(&ROUND[0]);
    (*doing, *speed)
}

struct Guest {
    id: u32,
    /// What their game says it can do (`leonida_mp::able`).
    marks: u32,
    addr: SocketAddr,
    heard: Instant,
    pos: [f32; 3],
    /// What was said of them last: on foot, driving, in the host's car.
    said: &'static str,
    states: u32,
    shots: u32,
    hits: u32,
}

/// The host as it moves.
struct Me {
    middle: [f32; 3],
    /// Along the circle, in metres, and the car's place on its own.
    way_m: f32,
    car_m: f32,
    speed: f32,
    height: f32,
    rising: f32,
    was: Doing,
    /// On the way to the car: from where, how far it got, and the speed.
    leaves: Option<([f32; 3], f32)>,
}

/// A place on a circle around `middle`, `m` metres along it, with the way ahead in degrees.
pub fn on_circle(middle: [f32; 3], radius: f32, m: f32) -> ([f32; 3], f32) {
    let angle = m / radius;
    let (sin, cos) = angle.sin_cos();
    (
        [
            middle[0] + cos * radius,
            middle[1] + sin * radius,
            middle[2],
        ],
        (angle.to_degrees()).rem_euclid(360.0),
    )
}

pub fn ahead(yaw: f32, speed: f32) -> [f32; 3] {
    let (sin, cos) = yaw.to_radians().sin_cos();
    [-sin * speed, cos * speed, 0.0]
}

impl Me {
    fn new(middle: [f32; 3]) -> Self {
        let (way_m, car_m) = (0.0, 0.0);
        Self {
            middle,
            way_m,
            car_m,
            speed: 0.0,
            height: 0.0,
            rising: 0.0,
            was: Doing::Stands,
            leaves: None,
        }
    }

    /// Where the host's own car is, whoever sits in it.
    fn car(&self) -> ([f32; 3], f32) {
        let (mut at, yaw) = on_circle(self.middle, BY_CAR_M, self.car_m);
        at[2] -= CAR_DROP_M;
        (at, yaw)
    }

    /// Whether one of `guests` is where the car would come too near before it stood.
    fn is_in_the_way(&self, guests: &[[f32; 3]]) -> bool {
        let to =
            |m: f32, guest: &[f32; 3]| vec3_dist(on_circle(self.middle, BY_CAR_M, m).0, *guest);
        let stands_in = self.speed * self.speed / (2.0 * BRAKES) + 1.0;
        guests.iter().any(|g| {
            let now = to(self.car_m, g);
            // (One it drives away from does not hold it up.)
            (1..=(stands_in * 2.0).ceil() as u32)
                .map(|half| to(self.car_m + half as f32 * 0.5, g))
                .any(|then| then < CLEAR_M && then < now)
        })
    }

    fn step(&mut self, doing: Doing, wanted: f32, dt: f32, guests: &[[f32; 3]]) {
        if doing == Doing::Drives {
            let wanted = if self.is_in_the_way(guests) {
                0.0
            } else {
                wanted
            };
            let pull = if wanted > self.speed { 4.0 } else { BRAKES };
            self.speed += (wanted - self.speed).clamp(-pull * dt, pull * dt);
            self.car_m += self.speed * dt;
        } else if doing == Doing::ToTheCar {
            let from = on_circle(self.middle, ON_FOOT_M, self.way_m).0;
            let (from, s) = self.leaves.unwrap_or((from, 0.0));
            self.leaves = Some((from, (s + dt).min(TO_THE_CAR_S)));
            self.speed = 0.0;
        } else {
            self.speed = wanted;
            self.way_m += self.speed * dt;
        }
        if self.was == Doing::ToTheCar && doing != Doing::ToTheCar || doing == Doing::Drives {
            // Beside the car, wherever it is.
            (self.way_m, self.leaves) = (self.car_m * ON_FOOT_M / BY_CAR_M, None);
        }
        if doing == Doing::Jumps && self.was != Doing::Jumps {
            self.rising = 4.6;
        }
        if self.rising != 0.0 || self.height > 0.0 {
            self.height = (self.height + self.rising * dt).max(0.0);
            self.rising = if self.height > 0.0 {
                self.rising - 9.81 * dt
            } else {
                0.0
            };
        }
        self.was = doing;
    }

    fn state(&self, doing: Doing, target: [f32; 3]) -> CoopStatePacket {
        let (mut pos, mut yaw) = on_circle(self.middle, ON_FOOT_M, self.way_m);
        let mut vel = ahead(yaw, self.speed);
        if let Some((from, s)) = self.leaves {
            let door = on_circle(self.middle, ON_FOOT_M, self.car_m * ON_FOOT_M / BY_CAR_M).0;
            let way = vec3_sub(door, from);
            pos = vec3_add(from, vec3_scale(way, s / TO_THE_CAR_S));
            if s < TO_THE_CAR_S && vec3_len(way) > 0.5 {
                vel = vec3_scale(way, 1.0 / TO_THE_CAR_S);
                yaw = (-way[0]).atan2(way[1]).to_degrees().rem_euclid(360.0);
            }
        }
        pos[2] += self.height;
        vel[2] = self.rising;
        let car = self.car();
        // As a game tells it: in the car from the press of the key on, and not once the seat is taken.
        let pressed = doing == Doing::ToTheCar && vec3_dist(pos, car.0) < KEY_REACHES_M;
        let mut s = CoopStatePacket {
            flags: FLAG_IS_HOST | FLAG_WORLD_POLICY_AUTH | FLAG_SYNC_WORLD,
            peer_id: HOST_ID,
            name: "Hote".to_owned(),
            ped_model: PROTAGONISTS[0],
            pos,
            vel,
            heading_deg: yaw,
            seat_idx: -1,
            weather_id: 1,
            hour: 14,
            aim_pos: [pos[0], pos[1], pos[2] + 1.0],
            ..CoopStatePacket::default()
        };
        match doing {
            Doing::Walks => s.action_flags = ACT_WALK,
            Doing::Runs => s.action_flags = ACT_RUN,
            Doing::ToTheCar if pressed => {
                s.flags |= FLAG_IN_VEHICLE;
                (s.action_flags, s.seat_idx, s.veh_model) = (ACT_IN_VEH, 0, CAR);
                (s.veh_pos, s.veh_heading_deg) = car;
                (s.vel, s.veh_rgb, s.has_veh_rgb) = ([0.0; 3], CAR_RGB, true);
            }
            Doing::ToTheCar => {
                s.action_flags = if vec3_len(vel) > 2.2 {
                    ACT_RUN
                } else {
                    ACT_WALK
                };
            }
            Doing::Jumps => s.action_flags = ACT_RUN | ACT_JUMP,
            Doing::Aims { trigger } => {
                s.weapon_hash = PISTOL;
                s.action_flags = ACT_AIM | if trigger { ACT_FIRE } else { 0 };
                s.aim_pos = target;
                s.heading_deg = (pos[0] - target[0]).atan2(target[1] - pos[1]).to_degrees();
            }
            Doing::Drives => {
                let (at, yaw) = self.car();
                s.flags |= FLAG_IN_VEHICLE;
                (s.action_flags, s.seat_idx, s.veh_model) = (ACT_IN_VEH, 0, CAR);
                (s.veh_pos, s.veh_heading_deg, s.heading_deg) = (at, yaw, yaw);
                (s.pos, s.vel) = ([at[0], at[1], at[2] + CAR_DROP_M], ahead(yaw, self.speed));
                s.veh_yaw_rate_deg_s = (self.speed / BY_CAR_M).to_degrees();
                (s.veh_rgb, s.has_veh_rgb) = (CAR_RGB, true);
                s.veh_steer_rad = if self.speed > 0.1 { 0.24 } else { 0.0 };
                s.veh_throttle_brake = if self.speed > 0.1 { 72 } else { 0 };
                s.veh_flags = VEH_FLAG_ENGINE_ON | VEH_FLAG_HEADLIGHTS;
            }
            Doing::Stands => {}
        }
        s
    }
}

/// The number of the first of the passers-by.
const PASSERS_BY: u32 = 300;

/// Of the streets, by their numbers there, what burns `t` seconds after the start: two of the people and a car that stands.
fn burning(t: f32) -> &'static [u32] {
    if (10.0..20.0).contains(&(t % 30.0)) { &[200, 300, 301] } else { &[] }
}

/// The cars and passers-by of the host's streets, `t` seconds after the start: four cars that drive one behind the
/// other, three that stand, and people who walk around.
fn around(middle: [f32; 3], t: f32, people: Option<u64>) -> Vec<WorldSyncEntity> {
    const LOOP_M: f32 = 26.0;
    let mut all = Vec::new();
    let low = [middle[0], middle[1], middle[2] - CAR_DROP_M];
    for i in 0..4u32 {
        let (pos, heading_deg) = on_circle(low, LOOP_M, 7.0 * t + i as f32 * LOOP_M * TAU / 4.0);
        all.push(WorldSyncEntity {
            net_id: 100 + i,
            is_veh: true,
            model_hash: CAR,
            pos,
            heading_deg,
            vel: ahead(heading_deg, 7.0),
            flags: WORLD_ENT_FLAG_HAS_DRIVER,
        });
    }
    for i in 0..3u32 {
        let pos = [low[0] - 34.0, low[1] + 6.0 * i as f32, low[2]];
        all.push(WorldSyncEntity {
            net_id: 200 + i,
            is_veh: true,
            model_hash: CAR,
            pos,
            ..Default::default()
        });
    }
    for i in 0..6u32 {
        let Some(model_hash) = people else { break };
        let (pos, heading_deg) = on_circle(middle, 20.0, 1.3 * t + i as f32 * 20.0 * TAU / 6.0);
        let vel = ahead(heading_deg, 1.3);
        all.push(WorldSyncEntity {
            net_id: PASSERS_BY + i,
            model_hash,
            pos,
            heading_deg,
            vel,
            ..Default::default()
        });
    }
    all
}

struct Host {
    line: Line,
    door: Door,
    guests: Vec<Guest>,
    born: Instant,
    spoken: Spoken,
    /// The number of the last blow of a guest's: each is said three times over.
    blow_seq: Option<u16>,
    /// Whom a guest has in their arms.
    held: Option<leonida_mp::holds::Held>,
    /// What the vehicle a guest is in looks like.
    look: Option<leonida_mp::cars::CarLook>,
}

impl Host {
    /// To a guest who is in, sealed; to nobody else.
    fn send(&mut self, to: SocketAddr, bytes: &[u8], now: Instant) {
        if let Some(sealed) = self.door.at(to).and_then(|id| self.door.seals(id, bytes)) {
            let _ = self.line.send_to(&sealed, to, now);
        }
    }

    /// To every guest but the one it comes from.
    fn pass_on(&mut self, from: u32, bytes: &[u8], now: Instant) {
        let all: Vec<_> = self
            .guests
            .iter()
            .filter(|g| g.id != from)
            .map(|g| g.addr)
            .collect();
        for to in all {
            self.send(to, bytes, now);
        }
    }

    fn says_goodbye(&mut self) {
        let bye = CoopStatePacket { kind: PKT_BYE, peer_id: HOST_ID, flags: FLAG_IS_HOST, ..Default::default() };
        self.pass_on(HOST_ID, &bye.encode(), Instant::now());
    }

    fn ms(&self, now: Instant) -> u64 {
        now.duration_since(self.born).as_millis() as u64 + 1_000
    }

    fn receive(&mut self, now: Instant) {
        let ms = self.ms(now);
        match self.line.changed(now) {
            Some(true) => say("la ligne est coupée : plus rien ne part ni n'arrive"),
            Some(false) => say("la ligne est revenue"),
            None => {}
        }
        for _ in 0..256 {
            let (bytes, src) = match self.line.recv_from(now) {
                Ok(got) => got,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                // (A guest that closed its port makes Windows fail a receive.)
                Err(_) => continue,
            };
            let way = Way::Straight(src);
            if leonida_invite::is_ours(&bytes) {
                self.door.hear(way, false, &bytes, ms);
            } else if self.door.at(src).is_none() {
                if let Some(MycpPacket::State(s)) = MycpPacket::decode(&bytes) {
                    self.door.stranger(way, s.peer_id, ms);
                }
            } else if let Some(opened) = self.door.opens(way, &bytes, ms) {
                self.hear(&opened, src, now);
            }
        }
        self.door.step(ms);
        for (way, bytes) in self.door.take_out() {
            if let Way::Straight(to) = way {
                let _ = self.line.send_to(&bytes, to, now);
            }
        }
        for news in self.door.take_news() {
            if matches!(news, News::In { new: true, .. }) {
                say("un invité a montré l'invitation");
            }
        }
        let _ = self.line.step(now);
    }

    fn hear(&mut self, bytes: &[u8], src: SocketAddr, now: Instant) {
        if let Some(RelayMessage::Ping { nonce, client_ms }) = RelayMessage::decode(bytes) {
            return self.send(src, &RelayMessage::Pong { nonce, client_ms }.encode(), now);
        }
        let Some(packet) = MycpPacket::decode(bytes) else {
            return;
        };
        let who = self.guests.iter().position(|g| g.addr == src);
        // (What is inside was said to this host alone: it passes it on to nobody.)
        let mut to_all = true;
        let packet = match self.spoken.hear(HOST_ID, &packet, self.ms(now) as u32) {
            None => packet,
            Some(heard) => {
                for answer in heard.answers {
                    self.send(src, &answer, now);
                }
                let other = self.guests.iter().find(|g| heard.for_another == Some(g.id));
                if let Some(to) = other.map(|g| g.addr) {
                    self.send(to, bytes, now);
                }
                let Some(inside) = heard.inside.and_then(|b| MycpPacket::decode(&b)) else {
                    return;
                };
                to_all = false;
                inside
            }
        };
        match packet {
            MycpPacket::State(s) if s.kind == PKT_BYE => {
                if let Some(i) = who {
                    self.guests.remove(i);
                    say("un invité est parti");
                }
            }
            MycpPacket::State(s) if s.peer_id != 0 && s.peer_id != HOST_ID => {
                let real = s.pos.iter().any(|v| v.abs() > 0.25);
                let i = who.unwrap_or_else(|| {
                    let (id, addr, pos) = (s.peer_id, src, [0.0; 3]);
                    self.guests.push(Guest {
                        id,
                        marks: 0,
                        addr,
                        heard: now,
                        pos,
                        said: "",
                        states: 0,
                        shots: 0,
                        hits: 0,
                    });
                    self.guests.len() - 1
                });
                let g = &mut self.guests[i];
                (g.id, g.heard) = (s.peer_id, now);
                if s.kind == PKT_STATE && real {
                    (g.pos, g.states) = (s.pos, g.states + 1);
                    let is = match s.seat_idx {
                        _ if s.flags & FLAG_IN_VEHICLE == 0 => "à pied",
                        _ if s.ride_host_peer_id == HOST_ID => "dans la voiture de l'hôte",
                        0 => "au volant",
                        _ => "passager",
                    };
                    if std::mem::replace(&mut g.said, is) != is {
                        say(&format!("l'invité {} est {is}", i + 1));
                    }
                }
                self.pass_on(s.peer_id, bytes, now);
            }
            MycpPacket::Event(e) => {
                if let Some(i) = who {
                    let g = &mut self.guests[i];
                    match e.kind {
                        CoopEventKind::Gunshot { .. } => g.shots += 1,
                        CoopEventKind::DamageHit {
                            target_peer_id: HOST_ID,
                            ..
                        } => g.hits += 1,
                        CoopEventKind::WorldNpcDamage { net_ent_id, damage, lethal, .. } => {
                            say(&format!("l'invité {} prend {damage:.0} de vie au passant {net_ent_id:#x}, mortel : {lethal}", i + 1));
                        }
                        _ => {}
                    }
                }
                if to_all {
                    self.pass_on(e.peer_id, bytes, now);
                }
            }
            MycpPacket::Able(a) => {
                if let Some(g) = who.map(|i| &mut self.guests[i]).filter(|g| g.id == a.peer_id)
                    && std::mem::replace(&mut g.marks, a.marks) != a.marks
                {
                    let both = a.marks & leonida_mp::able::KEEPS_ITS_OWN != 0;
                    say(if both { "l'invité garde sa rue à côté de celle de l'hôte" } else { "l'invité a une rue à la fois" });
                }
            }
            MycpPacket::Holds(h) => {
                if self.held != h.held {
                    self.held = h.held;
                    say(&format!("l'invité tient {:?}", h.held));
                }
                self.pass_on(h.peer_id, bytes, now);
            }
            MycpPacket::Blows(b) => {
                for one in b.blows.iter().filter(|one| self.blow_seq != Some(one.seq)) {
                    say(&format!("coup {:#x} de {:?} contre {:?}", one.blow, one.who, one.whom));
                }
                self.blow_seq = b.blows.last().map(|one| one.seq).or(self.blow_seq);
                for one in &b.downs {
                    say(&format!("l'invité a mis le passant {:#x} au sol, à {:.0} m/s", one.net_id, vec3_len(one.vel)));
                }
                let others = BlowsPacket { downs: Vec::new(), ..b };
                self.pass_on(others.peer_id, &others.encode(), now);
            }
            // Its own cars look as the guest's: what a guest puts on is seen by eye (`dress.rs`).
            MycpPacket::Cars(c) => {
                let own = c.cars.first().filter(|car| car.net_id == leonida_mp::cars::PLAYERS_OWN);
                if own.map(|car| &car.items) != self.look.as_ref().map(|car| &car.items) && own.is_some() {
                    let items = own.map_or(0, |car| car.items.len());
                    let same = own.is_some_and(|car| car.model == CAR);
                    let then = if same { "les voitures d'ici lui ressemblent" } else { "un autre modèle que les voitures d'ici" };
                    say(&format!("le véhicule de l'invité : {items} pièces ; {then}"));
                }
                self.look = own.cloned().or(self.look.take());
                self.pass_on(c.host_peer_id, bytes, now);
            }
            MycpPacket::Asks(asked) => {
                for packet in crate::dress::like_the_guests(&asked, self.look.as_ref(), CAR, HOST_ID) {
                    self.send(src, &packet, now);
                }
            }
            MycpPacket::StateBag(b) => self.pass_on(b.peer_id, bytes, now),
            MycpPacket::Chat(c) if to_all => self.pass_on(c.sender_peer_id, bytes, now),
            MycpPacket::Share(p) => self.pass_on(p.peer_id, bytes, now),
            _ => {}
        }
    }
}

const LINE_EVERY: Duration = Duration::from_secs(5);

fn say(what: &str) {
    println!("[{} UTC] {what}", crate::time_of_day(SystemTime::now()));
}

/// The address and invitation a game joins with.
pub fn invitation(port: u16, secret: &Secret) -> String {
    leonida_invite::whole(&format!("127.0.0.1:{port}"), secret)
}

/// A guest who is called across the map has this long to join, and nothing goes on while they said nothing for the second.
const JOINS_WITHIN: Duration = Duration::from_secs(1_800);
const SAYS_NOTHING: Duration = Duration::from_secs(4);

/// A session is open, and how to come in is said.
fn open(with: &Hosting) -> std::io::Result<Host> {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, with.port))?;
    sock.set_nonblocking(true)?;
    let port = sock.local_addr()?.port();
    let door = Door::host(with.secret.clone(), &[], HOST_ID).ok_or(std::io::ErrorKind::Other)?;
    let host = Host {
        line: Line::new(sock, with.line),
        door,
        guests: Vec::new(),
        born: Instant::now(),
        spoken: Spoken::default(),
        blow_seq: None,
        held: None,
        look: None,
    };
    println!(
        "Partie ouverte sur ce PC. Dans le jeu : online join:{}",
        invitation(port, &with.secret)
    );
    Ok(host)
}

/// The guest is where the tape begins when they are this near; and they are called again when the host stops this far away.
const NEAR_M: f32 = 40.0;
const RECALL_M: f32 = 300.0;
const CALLED_EVERY: Duration = Duration::from_secs(15);
/// The tape begins all the same once the guest had this long to come.
const COMES_WITHIN: Duration = Duration::from_secs(20);
const SAID_AGAIN_EVERY: Duration = Duration::from_millis(100);

/// Tells a guest the street of a tape, round after round, until its time is over. Whether one came.
fn replays(with: &Hosting, path: &Path) -> std::io::Result<bool> {
    let tape = Tape::read(path).map_err(|e| std::io::Error::other(format!("{} : {e}", path.display())))?;
    println!("{}", tape.says());
    let mut host = open(with)?;
    let mut replay = Replay::new(tape);
    let (born, mut line_at, mut again_at) = (host.born, host.born, host.born);
    let (mut met, mut called, mut hangs): (Option<Instant>, Option<Instant>, Option<Instant>) = (None, None, None);
    let mut round = 0;
    while born.elapsed() < Duration::from_secs(with.seconds) {
        std::thread::sleep(Duration::from_millis(1));
        let now = Instant::now();
        if with.freezes && born.elapsed().as_secs_f32() % FREEZE_EVERY_S < FREEZES_S {
            hangs.get_or_insert(now);
            let _ = host.line.step(now);
            continue;
        }
        if let Some(since) = hangs.take() {
            replay.stood_still(now.duration_since(since).as_millis() as u64);
        }
        host.receive(now);
        host.guests.retain(|g| now.duration_since(g.heard) < SILENCE);
        let Some((id, at)) = host.guests.iter().find(|g| g.states > 0).map(|g| (g.id, g.pos)) else { continue };
        let ms = host.ms(now);
        let (is, speed) = replay.host;
        let away = flat(at, is);
        let since = *met.get_or_insert_with(|| {
            say(&format!("l'invité a dit où il est : à {away:.0} m du début de l'enregistrement"));
            now
        });
        if !replay.has_begun() && (away <= NEAR_M || now.duration_since(since) > COMES_WITHIN) {
            say(&format!("l'enregistrement commence, l'invité est à {away:.0} m de l'hôte"));
            replay.begin(ms);
        }
        let to = Between { host: HOST_ID, guest: id };
        for (sure, bytes) in replay.due(to, ms) {
            if !sure {
                host.pass_on(HOST_ID, &bytes, now);
                continue;
            }
            for (id, addr) in host.guests.iter().map(|g| (g.id, g.addr)).collect::<Vec<_>>() {
                let packet = host.spoken.say(HOST_ID, id, &bytes, ms as u32).unwrap_or_else(|| bytes.clone());
                host.send(addr, &packet, now);
            }
        }
        if now >= again_at {
            again_at = now + SAID_AGAIN_EVERY;
            for (id, addr) in host.guests.iter().map(|g| (g.id, g.addr)).collect::<Vec<_>>() {
                for packet in host.spoken.again(HOST_ID, id, ms as u32) {
                    host.send(addr, &packet, now);
                }
            }
        }
        let far_m = if replay.has_begun() { RECALL_M } else { NEAR_M };
        // (First its place, then the call: once it stood there for a moment.)
        let stands = speed < 1.0 && now.duration_since(since) > Duration::from_secs(1);
        if away > far_m && stands && called.is_none_or(|c| now.duration_since(c) > CALLED_EVERY) {
            called = Some(now);
            say(&format!("l'invité est à {away:.0} m : l'hôte l'appelle à lui"));
            let kind = CoopEventKind::SummonAll { pos: is };
            host.pass_on(HOST_ID, &CoopEvent { peer_id: HOST_ID, kind }.encode(), now);
        }
        if replay.round != round {
            round = replay.round;
            say(&format!("tour {} de l'enregistrement", round + 1));
        }
        if now >= line_at {
            line_at = now + LINE_EVERY;
            println!(
                "[{:3} s] tour {} | l'invité à {away:.0} m de l'hôte, qui est {} à {speed:.0} m/s",
                born.elapsed().as_secs(),
                round + 1,
                if replay.drives { "en voiture" } else { "à pied" },
            );
        }
    }
    host.says_goodbye();
    Ok(met.is_some())
}

/// Hosts until its time is over. Whether a guest came and said where they are.
pub fn run(with: &Hosting) -> std::io::Result<bool> {
    if let Some(path) = &with.tape {
        return replays(with, path);
    }
    let mut host = open(with)?;
    let born = host.born;
    let frame = Duration::from_secs_f32(1.0 / with.frames as f32);
    let (mut next, mut last, mut line_at) = (born, born, born);
    let (mut seq, mut sent, mut doing_was) = (0u16, 0u32, Doing::Stands);
    let mut me: Option<(Me, Instant)> = None;
    let mut jumps: Option<Jumps> = None;
    let mut leaves: Option<Leaves> = None;
    let mut silent = false;
    let (mut shot, mut met, mut burned) = (0u32, false, 0);
    let mut fallen = (0u32, false, false);
    let mut holds = crate::carry::Says::default();
    let (mut crowd, mut crowd_bytes): (Option<Crowd>, usize) = (None, 0);
    let goes_on = |jumps: &Option<Jumps>, there: bool| match (with.jumps, jumps) {
        (None, _) => born.elapsed() < Duration::from_secs(with.seconds),
        (Some(_), None) => born.elapsed() < JOINS_WITHIN,
        (Some(_), Some(j)) => !j.over && there,
    };
    while goes_on(&jumps, !host.guests.is_empty()) {
        std::thread::sleep(Duration::from_millis(1));
        let now = Instant::now();
        if with.freezes && born.elapsed().as_secs_f32() % FREEZE_EVERY_S < FREEZES_S {
            // (What is on its way already goes on.)
            let _ = host.line.step(now);
            continue;
        }
        host.receive(now);
        if now < next {
            continue;
        }
        next = (next + frame).max(now);
        let dt = now.duration_since(last).as_secs_f32().min(0.1);
        last = now;
        host.guests
            .retain(|g| now.duration_since(g.heard) < SILENCE);
        if me.is_none()
            && let Some(at) = host.guests.iter().find(|g| g.states > 0).map(|g| g.pos)
        {
            let is = match with.jumps {
                None => {
                    say("l'invité a dit où il est : l'hôte joue à côté de lui");
                    [at[0] + ASIDE_M, at[1], at[2]]
                }
                Some(wanted) => {
                    let first = Jumps::new(wanted, [at[0] + ASIDE_M, at[1], at[2]], 0.0);
                    let is = first.place();
                    say(&format!("l'invité a dit où il est : l'hôte est dans une autre rue, à ({:.0}, {:.0}, {:.0})", is[0], is[1], is[2]));
                    jumps = Some(first);
                    is
                }
            };
            me = Some((Me::new(is), now));
            crowd = with.street.clone().map(|(counts, models)| Crowd::new(at, counts, models));
            leaves = with.leaves.map(|kmh| Leaves::new(at, kmh));
            met = true;
        }
        let Some((who, since)) = &mut me else {
            continue;
        };
        let t = now.duration_since(*since).as_secs_f32();
        let (doing, wanted) = round(t);
        if doing != doing_was && with.leaves.is_none() {
            say(&format!("l'hôte : {doing:?}"));
            doing_was = doing;
        }
        let mut calls = false;
        // Whether the guest's streets are the host's: always, but for one who is far away between two jumps.
        let mut shares = true;
        if let Some(j) = &mut jumps {
            let heard = host.guests.first().map(|g| now.duration_since(g.heard));
            let quiet = heard.is_some_and(|ago| ago > SAYS_NOTHING);
            if quiet != std::mem::replace(&mut silent, quiet) {
                let of = format!("saut {}", j.called);
                say(&if quiet { format!("{of} : PLUS RIEN de l'invité depuis {SAYS_NOTHING:?} : planté ?") } else { format!("{of} : l'invité parle de nouveau") });
            }
            let guest = host.guests.first().filter(|_| !quiet).map(|g| g.pos);
            for does in j.step(t, guest) {
                match does {
                    Does::Goes(to) => *who = Me::new(to),
                    Does::Calls => calls = true,
                    Does::Says(what) => say(&what),
                }
            }
            shares = j.shares(host.guests.first().map(|g| g.pos));
        }
        let guests: Vec<_> = host.guests.iter().map(|g| g.pos).collect();
        who.step(doing, wanted, dt, &guests);
        // Beside the guest, on their side of the host: a round that comes near, and hurts nobody.
        let target = host
            .guests
            .first()
            .map_or(who.middle, |g| [g.pos[0], g.pos[1] + 3.0, g.pos[2] - 0.9]);
        seq = seq.wrapping_add(1);
        let mut state = CoopStatePacket {
            seq,
            tx_stamp_ms: host.ms(now) as u32,
            ..who.state(doing, target)
        };
        if let Some(l) = &mut leaves {
            let mut says = vec![l.step(dt)];
            state = l.state(state);
            if let Some((guest, marks)) = host.guests.first().map(|g| (g.pos, g.marks)) {
                let (stands, of_the_street) = l.shares(guest, marks, host.ms(now));
                shares = stands.is_some();
                says.push(of_the_street);
                if let Some(crowd) = &mut crowd {
                    crowd.follows(l.place(), guest, stands);
                }
            }
            says.into_iter().flatten().for_each(|what| say(&what));
        }
        host.pass_on(HOST_ID, &state.encode(), now);
        sent += 1;
        if calls {
            // (The menu's "Bring everybody to me".)
            let kind = CoopEventKind::SummonAll { pos: state.pos };
            host.pass_on(HOST_ID, &CoopEvent { peer_id: HOST_ID, kind }.encode(), now);
        }
        if shares && leaves.is_none() && doing == (Doing::Aims { trigger: true }) && (t * 4.0) as u32 != shot {
            shot = (t * 4.0) as u32;
            let origin = [state.pos[0], state.pos[1], state.pos[2] + 0.6];
            let kind = CoopEventKind::Gunshot {
                origin,
                target,
                weapon_hash: PISTOL,
                damage: 1.0,
            };
            host.pass_on(
                HOST_ID,
                &CoopEvent {
                    peer_id: HOST_ID,
                    kind,
                }
                .encode(),
                now,
            );
        }
        if let Some(crowd) = &mut crowd {
            crowd.step(dt);
            for packet in crowd.told(HOST_ID, host.ms(now)) {
                crowd_bytes += packet.len();
                host.pass_on(HOST_ID, &packet, now);
            }
        }
        let mut around = match &jumps {
            Some(j) if shares => crate::jumps::street(who.middle, t, j.street(), with.people),
            Some(_) => Vec::new(),
            None => around(who.middle, t, with.people),
        };
        if jumps.is_none() {
            around.extend(crate::streets::from_afar(who.middle, t, with.aircraft, with.parked));
        }
        if with.carries && with.people.is_some() {
            let held = crate::carry::host_holds(t).then_some(leonida_mp::holds::Held { net_id: PASSERS_BY + 2, place: 0 });
            if let Some(one) = around.iter_mut().find(|e| held.is_some_and(|h| h.net_id == e.net_id)) {
                *one = WorldSyncEntity { pos: state.pos, vel: state.vel, ..*one };
            }
            if let Some(packet) = holds.due(HOST_ID, held, host.ms(now) as u32) {
                host.pass_on(HOST_ID, &packet, now);
            }
        }
        if with.brawls && with.people.is_some() {
            // (Who lies there stays where they fell.)
            let fell = [(t / 30.0).floor() * 30.0 + 5.0, 15.0];
            for which in 0..2u32 {
                let (loose, dead) = crate::brawl::how_they_are(which, t);
                let there = self::around(who.middle, fell[which as usize], with.people);
                let is = there.into_iter().find(|e| e.net_id == PASSERS_BY + which).filter(|_| loose || dead);
                if let (Some(is), Some(one)) = (is, around.iter_mut().find(|e| e.net_id == PASSERS_BY + which)) {
                    *one = WorldSyncEntity { vel: [0.0; 3], ..is };
                }
            }
            let downs = crate::brawl::downs(PASSERS_BY, t);
            if !downs.is_empty() && seq.is_multiple_of((with.frames / 10).max(1) as u16) {
                for d in downs.iter().filter(|d| (d.net_id, d.loose, d.dead) != fallen) {
                    println!("[{t:5.1} s] le passant {:#x} : au sol {}, mort {}", d.net_id, d.loose, d.dead);
                }
                fallen = downs.last().map_or(fallen, |d| (d.net_id, d.loose, d.dead));
                host.pass_on(HOST_ID, &BlowsPacket { peer_id: HOST_ID, blows: Vec::new(), downs }.encode(), now);
            }
        }
        let burn = if with.burns { burning(t) } else { &[] };
        around.iter_mut().filter(|e| e.is_veh && burn.contains(&e.net_id)).for_each(|e| e.flags |= WORLD_ENT_FLAG_VEH_ON_FIRE);
        if with.burns && crowd.is_none() && seq.is_multiple_of((with.frames / 2).max(1) as u16) {
            if burn.len() != burned {
                burned = burn.len();
                println!("[{t:5.1} s] {burned} choses et gens de la rue brûlent");
            }
            let msg = BurnsMsg::Streets(burn.to_vec());
            host.pass_on(HOST_ID, &BurnsPacket { peer_id: HOST_ID, at_ms: host.ms(now) as u32, msg }.encode(), now);
        }
        let (car_at, car_yaw) = leaves.as_ref().map_or_else(|| who.car(), Leaves::car);
        if crowd.is_none() && seq.is_multiple_of((with.frames / 10).max(1) as u16) {
            let (cars, people): (Vec<_>, Vec<_>) = around.iter().partition(|e| e.is_veh);
            // (What stands is said once a second.)
            let all = seq.is_multiple_of(with.frames.max(1) as u16);
            let cars: Vec<WorldSyncEntity> =
                cars.into_iter().filter(|c: &WorldSyncEntity| all || c.vel != [0.0; 3]).collect();
            for chunk in leonida_mp::streets::encode(HOST_ID, &cars, &people, host.ms(now) as u32) {
                host.pass_on(HOST_ID, &chunk, now);
            }
            if jumps.is_none() {
                let turned = crate::streets::turned(HOST_ID, host.ms(now) as u32, t, with.parked);
                host.pass_on(HOST_ID, &turned.encode(), now);
            }
        }
        if crowd.is_none() && seq.is_multiple_of(with.frames.max(1) as u16) {
            let names = leonida_mp::named::NamedPacket { shares, ..crate::streets::names(HOST_ID, seq, &around) };
            host.pass_on(HOST_ID, &names.encode(), now);
            host.pass_on(HOST_ID, &crate::streets::colours(HOST_ID, &around).encode(), now);
        }
        // The car it drives is one it made appear: there before it gets in and after it is out.
        if seq.is_multiple_of(with.frames.max(1) as u16) {
            let car = Thing {
                id: 1,
                model: CAR,
                pos: car_at,
                turn: [car_yaw, 0.0, 0.0],
                ..Thing::default()
            };
            let msg = ShareMsg::Things {
                kind: ThingKind::Vehicle,
                things: vec![car],
            };
            host.pass_on(
                HOST_ID,
                &SharePacket {
                    peer_id: HOST_ID,
                    seq,
                    msg,
                }
                .encode(),
                now,
            );
        }
        if now >= line_at {
            line_at = now + LINE_EVERY;
            if let Some(crowd) = &crowd {
                let ((go, with), rate) = (crowd.who_goes(), crowd_bytes as f32 / LINE_EVERY.as_secs_f32() / 1_000.0);
                println!(
                    "[{:3} s] rue : {go} véhicules avec conducteur, {with} avec passagers ; {} choses arrivées et {} parties \
                     depuis le début ; {rate:.0} ko/s dits",
                    born.elapsed().as_secs(),
                    crowd.came,
                    crowd.went,
                );
                if let Some((l, g)) = leaves.as_ref().zip(host.guests.first()) {
                    println!("[{:3} s] l'hôte est à {:.0} m de l'invité", born.elapsed().as_secs(), l.apart(g.pos));
                }
                crowd_bytes = 0;
            }
            for (i, g) in host.guests.iter().enumerate() {
                println!(
                    "[{:3} s] invité {} : {} | positions reçues {} | tirs {} | coups sur l'hôte {} | envoyés {sent}",
                    born.elapsed().as_secs(),
                    i + 1,
                    g.said,
                    g.states,
                    g.shots,
                    g.hits
                );
            }
        }
    }
    host.says_goodbye();
    if let Some(j) = &jumps {
        let there = !host.guests.is_empty() && !silent;
        if !there {
            say(&format!("{} ; il s'est TU après le saut {}", j.verdict(), j.called));
        }
        return Ok(there && j.came == j.called);
    }
    Ok(met)
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_mp::able::{AblePacket, KEEPS_ITS_OWN};

    #[test]
    fn the_car_stops_before_a_guest_and_drives_away_from_one() {
        let me = || Me::new([0.0; 3]);
        let nearest = |guest: [f32; 3]| {
            let (mut me, mut nearest) = (me(), f32::MAX);
            for _ in 0..600 {
                me.step(Doing::Drives, 11.0, 0.033, &[guest]);
                nearest = nearest.min(vec3_dist(me.car().0, guest));
            }
            (nearest, me.car_m, me.speed)
        };
        // On its way, a third of the way round; and beside it.
        for m in [25.0, 40.0] {
            let guest = on_circle([0.0; 3], BY_CAR_M + 1.0, m).0;
            let (near, went, speed) = nearest(guest);
            assert!((CLEAR_M - 0.1..CLEAR_M + 2.5).contains(&near), "{near} m");
            assert!(went < m && speed < 0.1, "{went} m, {speed} m/s");
        }
        // Right behind it: it leaves, and stops when it comes round again.
        let (_, went, _) = nearest(on_circle([0.0; 3], BY_CAR_M, -2.0).0);
        assert!(went > 50.0, "{went} m");
    }

    #[test]
    fn the_round_has_no_jump_from_one_place_to_another() {
        let mut me = Me::new([0.0; 3]);
        let mut was = me.state(Doing::Stands, [0.0; 3]);
        let step = 0.033;
        let (mut top, mut high, mut before) = (0.0f32, 0.0f32, Doing::Stands);
        for i in 1..(2.0 * ROUND_S / step) as u32 {
            let (doing, speed) = round(i as f32 * step);
            let sits_down = before == Doing::ToTheCar && doing != before;
            before = doing;
            me.step(doing, speed, step, &[]);
            let now = me.state(doing, [0.0; 3]);
            // (Into the car and out of it is a way on foot that nobody shows.)
            if now.seat_idx == was.seat_idx && !sits_down {
                let went = vec3_dist(now.pos, was.pos);
                let on_the_way = doing == Doing::ToTheCar && now.seat_idx == 0;
                let speed = if on_the_way {
                    5.0
                } else {
                    vec3_len(now.vel).max(vec3_len(was.vel))
                };
                assert!(went <= speed * step + 0.05, "{went} m, {doing:?}");
            } else {
                assert!(
                    vec3_dist(now.pos, was.pos) < 2.5,
                    "beside the car: {doing:?}"
                );
            }
            (top, high) = (top.max(vec3_len(now.vel)), high.max(now.pos[2]));
            was = now;
        }
        assert!(
            (10.9..11.1).contains(&top) && (0.9..1.2).contains(&high),
            "{top} m/s, {high} m up"
        );
    }

    #[test]
    fn the_streets_go_on_and_fit_a_packet() {
        let now = around([100.0, 200.0, 30.0], 5.0, Some(1));
        let then = around([100.0, 200.0, 30.0], 5.1, Some(1));
        assert_eq!(
            (
                now.len(),
                encode_world_sync_chunks(HOST_ID, &now, &[]).len()
            ),
            (13, 1)
        );
        for (a, b) in now.iter().zip(&then) {
            let went = vec3_scale(vec3_sub(b.pos, a.pos), 10.0);
            assert_eq!(a.net_id, b.net_id);
            assert!(
                vec3_dist(went, a.vel) < 0.2,
                "{went:?} m/s, {:?} said",
                a.vel
            );
        }
    }

    fn hosting(seconds: u64) -> Hosting {
        Hosting {
            port: 0,
            secret: Secret::random().unwrap(),
            seconds,
            frames: 28,
            line: Quality { ping_ms: 20, jitter_ms: 5, loss_pct: 2, cut_s: 0 },
            people: Some(0xAB),
            aircraft: 7,
            parked: 0,
            burns: true,
            brawls: true,
            carries: true,
            street: None,
            leaves: None,
            jumps: None,
            freezes: false,
            tape: None,
        }
    }

    /// A guest comes to such a host and hears it, until `done` with what came at a look or a second after the host's time.
    ///
    /// The host waits for the guest's place before it says its own: the pretend player says theirs only once they know the
    /// host's, so a bare socket plays the guest here.
    fn joins(with: Hosting, mut done: impl FnMut(Vec<MycpPacket>) -> bool) {
        let port = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        let (secret, seconds, both) = (with.secret.clone(), with.seconds, with.leaves.is_some());
        let host = std::thread::spawn(move || run(&Hosting { port, ..with }).unwrap());
        let to = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sock.set_nonblocking(true).unwrap();
        let mut door = Door::guest(secret, &[], 7, Way::Straight(to), 0).unwrap();
        let (began, mut buf) = (Instant::now(), [0; 2048]);
        while began.elapsed() < Duration::from_secs(seconds + 1) {
            let ms = began.elapsed().as_millis() as u64 + 1;
            let mut came = Vec::new();
            while let Ok((n, _)) = sock.recv_from(&mut buf) {
                if leonida_invite::is_ours(&buf[..n]) {
                    door.hear(Way::Straight(to), false, &buf[..n], ms);
                } else if let Some(p) = door.opens(Way::Straight(to), &buf[..n], ms) {
                    came.extend(MycpPacket::decode(&p));
                }
            }
            if done(came) {
                break;
            }
            door.step(ms);
            for (_, bytes) in door.take_out() {
                sock.send_to(&bytes, to).unwrap();
            }
            if let Some(id) = door.at(to) {
                let state = CoopStatePacket { peer_id: 7, pos: [50.0, 60.0, 20.0], ..Default::default() };
                sock.send_to(&door.seals(id, &state.encode()).unwrap(), to).unwrap();
                if both {
                    let able = AblePacket { peer_id: 7, marks: KEEPS_ITS_OWN }.encode();
                    sock.send_to(&door.seals(id, &able).unwrap(), to).unwrap();
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(host.join().unwrap());
    }

    #[test]
    fn a_player_with_the_invitation_meets_the_host() {
        let (mut states, mut cars) = (0, 0);
        // Whom the host has in its arms, where it is, and whether they are there too.
        let (mut held, mut is, mut there) = (None, [0.0; 3], false);
        joins(hosting(6), |came| {
            for packet in came {
                match packet {
                    MycpPacket::State(s) if s.flags & FLAG_IS_HOST != 0 => (states, is) = (states + 1, s.pos),
                    MycpPacket::Holds(h) => held = h.held,
                    MycpPacket::WorldSync(w) => {
                        cars = cars.max(w.entities.iter().filter(|e| e.is_veh).count());
                        let one = w.entities.iter().find(|e| held.is_some_and(|h: leonida_mp::holds::Held| h.net_id == e.net_id));
                        there |= one.is_some_and(|e| vec3_dist(e.pos, is) < 3.0);
                    }
                    _ => {}
                }
            }
            states >= 30 && cars > 0 && there
        });
        assert!(states >= 30 && cars == 8, "{states} states, {cars} cars");
        assert!(there, "whom the host carries is where the host is: {held:?}");
    }

    /// The host that leaves drives, has its street around it, and tells a guest whose own goes on beside it that what is
    /// parked is the host's within 300 m.
    #[test]
    fn a_host_that_leaves_goes_by_what_the_guests_game_can() {
        let models = Models { cars: vec![1], people: vec![2], aircraft: vec![3], boats: vec![4] };
        let counts = Counts { cars: 40, people: 30, parked: 40, turnover: 5.0 };
        let (mut stands, mut drives) = (Vec::new(), false);
        joins(Hosting { street: Some((counts, models)), leaves: Some(100), frames: 30, ..hosting(6) }, |came| {
            for packet in came {
                match packet {
                    MycpPacket::State(s) if s.flags & FLAG_IS_HOST != 0 => drives |= s.flags & FLAG_IN_VEHICLE != 0,
                    MycpPacket::Named(n) => stands.extend(n.long.map(|l| (n.shares, l.stands_m, l.centre))),
                    _ => {}
                }
            }
            drives && stands.last().is_some_and(|s| s.1 == 300)
        });
        assert_eq!(stands.last(), Some(&(true, 300, [58, 110])), "{stands:?}");
    }

    /// A street on tape is told to whoever comes, again and again, with what is said until it is there; a guest far from it is
    /// called.
    #[test]
    fn a_guest_gets_the_street_of_a_tape() {
        for (x, near) in [(50.0, true), (900.0, false)] {
            let path = std::env::temp_dir().join(format!("leonida_host_tape_{}_{x}.rue", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let mut tape = crate::tape::Recorder::new(&path).unwrap();
            let began = Instant::now();
            for i in 0..30u32 {
                let state = CoopStatePacket { peer_id: 5, seq: i as u16, tx_stamp_ms: i * 33, pos: [x, 60.0, 20.0], ..Default::default() };
                let car = WorldSyncEntity { net_id: 77, is_veh: true, model_hash: 7, pos: [x, 90.0 + i as f32, 20.0], ..Default::default() };
                let kind = CoopEventKind::VehDamage {
                    net_ent_id: 77,
                    doors_broken_mask: 1,
                    doors_open_mask: 0,
                    windows_broken_mask: 0,
                    lights_state_mask: 0,
                    tire_burst_mask: 0,
                    damage_flags: 0,
                };
                let mut words = vec![(state.encode().to_vec(), false), (streets::encode(5, &[car], &[], i * 33).remove(0), false)];
                words.extend((i == 10).then(|| (CoopEvent { peer_id: 5, kind }.encode(), true)));
                for (word, sure) in words {
                    tape.heard(Some(5), 6, &word, sure, began + Duration::from_millis(u64::from(i) * 33));
                }
            }
            drop(tape);
            let (mut places, mut sure, mut called) = (std::collections::BTreeMap::<u32, u32>::new(), 0, 0);
            joins(Hosting { tape: Some(path.clone()), ..hosting(8) }, |came| {
                for packet in came {
                    match packet {
                        MycpPacket::WorldSync(w) => *places.entry(w.entities[0].net_id).or_default() += 1,
                        MycpPacket::Sure(s) if !s.inside.is_empty() => sure += 1,
                        MycpPacket::Event(CoopEvent { kind: CoopEventKind::SummonAll { pos }, .. }) => {
                            assert_eq!(pos, [x, 60.0, 20.0]);
                            called += 1;
                        }
                        _ => {}
                    }
                }
                false
            });
            std::fs::remove_file(&path).unwrap();
            // (One in fifty is lost on this line, and what must come goes again until it is answered.)
            let first = places.get(&77).copied().unwrap_or(0);
            assert_eq!((first >= 25, places.len() >= 2, sure >= 2, called >= 1), (near, near, near, !near), "{places:?}, {sure}, {called}");
        }
    }

    /// The full street comes through a bad line and through the host's hitches.
    #[test]
    fn a_guest_gets_the_full_street() {
        let models = Models { cars: vec![1], people: vec![2], aircraft: vec![3], boats: vec![4] };
        let counts = Counts { cars: 100, people: 60, parked: 80, turnover: 5.0 };
        let (mut there, mut driven, mut listed) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new(), 0);
        joins(Hosting { street: Some((counts, models)), freezes: true, frames: 30, ..hosting(9) }, |came| {
            for packet in came {
                match packet {
                    MycpPacket::WorldSync(w) => there.extend(w.entities.iter().map(|e| (e.is_veh, e.net_id))),
                    MycpPacket::Riders(r) => driven.extend(r.cars.iter().filter(|c| !c.all.is_empty()).map(|c| c.net_id)),
                    MycpPacket::Named(n) => listed = listed.max(n.vehicles.len() + n.people.len()),
                    _ => {}
                }
            }
            false
        });
        let of = |vehicle: bool| there.iter().filter(|t| t.0 == vehicle).count();
        assert!(of(true) >= 100 + 80 + 8 && of(false) >= 60, "{} vehicles, {} people", of(true), of(false));
        assert!(driven.len() >= 108 && listed == 100 + 80 + 8 + 60, "{} driven, {listed} listed", driven.len());
    }
}
