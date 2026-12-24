//! One pretend player: its socket, what it knows of the host, and where it stands.

use std::collections::BTreeSet;
use std::f32::consts::TAU;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use leonida_invite::{Door, News, Way, Why};
use leonida_mp::looks::{AIR_FREE, AIR_NONE, AIR_OPEN, AIR_OPENS, LooksPacket};
use leonida_mp::*;

use crate::burning::Burning;
use crate::doors::{Doors, drives_until};
use crate::line::Line;
use crate::race::Race;
use crate::ride::{Ride, Riding};
use crate::share::Share;
use crate::spoken::Spoken;
use crate::throws::Throws;
use crate::visit::{Borrowed, TURN, Visit};
use crate::wears::Wears;
use crate::brawl::Brawl;
use crate::carry::Carry;
use crate::ram::Ram;
use crate::far_off::FarOff;
use crate::skid::{Skid, Slid};
use crate::{Config, Scenario};

/// The two protagonists' models (`protag_model_hash_0` and `_1` of `leonida-coop`'s address table).
pub const PROTAGONISTS: [u64; 2] = [0x6b13_b6b4_3f95_9856, 0xfbf1_dae4_1545_b75d];
/// The '98 Vapid Stanier and the Duke 1922 pistol, from the keys of `leonida-menu`'s lists.
pub const CAR: u64 = 0x7237_3068_D9E0_599E;
/// The Buckingham Maverick, from the same lists.
pub const HELICOPTER: u64 = 0x7261_F9EA_A39B_720E;
pub const PISTOL: u32 = 0x6370_1876;

pub const RADIUS_ON_FOOT: f32 = 4.0;
pub const RADIUS_WITH_CAR: f32 = 12.0;
pub const RADIUS_WITH_HELICOPTER: f32 = 30.0;
/// The flight: up to this height, then out to this distance and back. The game takes a player's
/// vehicle away past 260 m, height included, and makes it again within 245 m.
pub const FLIGHT_HEIGHT: f32 = 40.0;
pub const FLIGHT_FAR: f32 = 260.0;
const CLIMB_SPEED: f32 = 5.0;
const AWAY_SPEED: f32 = 25.0;
/// Leaves for the far point at this moment, and stays there this long.
const AWAY_AT: f32 = 20.0;
const AWAY_FOR: f32 = 3.0;
const HELICOPTER_SPEED: f32 = 12.0;
const WALK_SPEED: f32 = 1.4;
const RUN_SPEED: f32 = 4.5;
const CAR_SPEED: f32 = 8.0;
/// Walks this long, then runs this long, and again.
const GAIT_SECONDS: f32 = 8.0;
/// On foot this long before getting in the car, and after getting out of it.
pub const FOOT_BEFORE_CAR: f32 = 3.0;
pub const FOOT_AFTER_CAR: f32 = 4.0;
/// A shot every so often, the trigger held a moment.
const SHOT_EVERY: f32 = 1.5;
const TRIGGER_HELD: f32 = 0.2;
const CHAT_AT: f32 = 3.0;
const MUTE_AFTER: f32 = 1.0;
/// A car's origin sits lower than a standing person's.
pub const CAR_ORIGIN_DROP: f32 = 0.35;
/// Without a packet from the host for this long, the player calls itself disconnected.
const HOST_SILENCE: Duration = Duration::from_secs(3);

struct Host {
    pos: [f32; 3],
    heading: f32,
    model: u64,
    slot: u8,
}

const AIR_SAID_EVERY: Duration = Duration::from_millis(100);

/// What the player does at a moment of its scenario.
#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Walk,
    Run,
    Aim { trigger: bool },
    Drive,
    Fly,
    Jump,
    /// Knocked down, and lying there.
    Tumble,
    Climb,
    /// Where the player is put, at whatever pace that takes.
    Stand,
    /// In the host's vehicle, or on the way to its door.
    Ride,
}

/// How long the round of heights is; it starts again after that.
pub const HEIGHTS_SECONDS: f32 = 19.0;
/// The step up made at once.
pub const HEIGHTS_STEP: f32 = 3.0;
const SLOPE_SPEED: f32 = 1.5;
const JUMP_SPEED: f32 = 4.6;
const GRAVITY: f32 = 9.81;

/// One moment of the round of heights.
#[derive(Clone, Copy)]
struct Moment {
    height: f32,
    rising: f32,
    doing: Doing,
    /// The player's packets are lost.
    silent: bool,
}

/// What the player does `t` seconds into the scenario `hauteur`: up and down a slope at a run, a
/// jump, a drive, 3 m up at once and down again, then a jump cut off for a second near its top.
fn heights(t: f32) -> Moment {
    let t = t % HEIGHTS_SECONDS;
    let at = |height, rising, doing| Moment { height, rising, doing, silent: false };
    let jump = |since: f32| {
        let height = JUMP_SPEED * since - GRAVITY / 2.0 * since * since;
        (height >= 0.0).then(|| at(height, JUMP_SPEED - GRAVITY * since, Doing::Jump))
    };
    let flat = at(0.0, 0.0, Doing::Walk);
    match t {
        1.0..3.0 => at((t - 1.0) * SLOPE_SPEED, SLOPE_SPEED, Doing::Run),
        3.0..5.0 => at((5.0 - t) * SLOPE_SPEED, -SLOPE_SPEED, Doing::Run),
        5.5..7.0 => jump(t - 5.5).unwrap_or(flat),
        7.0..10.0 => at(0.0, 0.0, Doing::Drive),
        11.0..13.0 => at(HEIGHTS_STEP, 0.0, Doing::Walk),
        13.0..15.0 => at((15.0 - t) * HEIGHTS_STEP / 2.0, -HEIGHTS_STEP / 2.0, Doing::Walk),
        16.0..17.3 => Moment {
            silent: t >= 16.3,
            ..jump(t - 16.0).unwrap_or(flat)
        },
        _ => flat,
    }
}

/// How long the round of falls is, and from how high the last one is.
pub const FALLS_SECONDS: f32 = 29.0;
pub const FALLS_HIGH: f32 = 40.0;
/// So far ahead of the host, where they look as each round begins.
pub const FALLS_AHEAD: f32 = 8.0;

/// [`FALLS_AHEAD`] before somebody at `pos` who looks along `heading`.
fn before(pos: [f32; 3], heading: f32) -> [f32; 3] {
    let (sin, cos) = heading.to_radians().sin_cos();
    vec3_add(pos, [-sin * FALLS_AHEAD, cos * FALLS_AHEAD, 0.0])
}

/// What the player does `t` seconds into the scenario `chute`: is 6 m up at once and falls, the same from 15 m and from
/// [`FALLS_HIGH`], is thrown into the air by a car and gets up, climbs a wall and comes down.
fn falls(t: f32) -> Moment {
    let t = t % FALLS_SECONDS;
    let at = |height, rising, doing| Moment {
        height,
        rising,
        doing,
        silent: false,
    };
    let flat = at(0.0, 0.0, Doing::Stand);
    let thrown = |from: f32, up: f32, since: f32, doing| {
        let height = from + up * since - GRAVITY / 2.0 * since * since;
        (height > 0.0).then(|| at(height, up - GRAVITY * since, doing))
    };
    match t {
        // (Up there at once, and falling at once: whoever stood on nothing for two seconds had a character here that had
        // long begun to fall.)
        3.0..6.0 => thrown(6.0, 0.0, t - 3.0, Doing::Stand).unwrap_or(flat),
        8.0..12.0 => thrown(15.0, 0.0, t - 8.0, Doing::Stand).unwrap_or(flat),
        14.0..18.0 => thrown(FALLS_HIGH, 0.0, t - 14.0, Doing::Stand).unwrap_or(flat),
        20.0..23.0 => {
            thrown(0.0, 4.0, t - 20.0, Doing::Tumble).unwrap_or(at(0.0, 0.0, Doing::Tumble))
        }
        25.0..26.5 => at((t - 25.0) * 2.5 / 1.5, 2.5 / 1.5, Doing::Climb),
        26.5..28.0 => thrown(2.5, 0.0, t - 26.5, Doing::Stand).unwrap_or(flat),
        _ => flat,
    }
}

/// How long the round of the parachute is, and from how high the jump.
pub const JUMP_SECONDS: f32 = 32.0;
pub const JUMP_HIGH: f32 = 200.0;
/// Its moments: when it begins, how the player is in the air from then on, how fast they come down by its end, and how
/// long that takes to change.
const JUMP: [(f32, u8, f32, f32); 7] = [
    (3.0, AIR_FREE, 28.0, 3.0),
    (6.0, AIR_OPENS, 8.0, 1.0),
    (7.0, AIR_OPEN, 6.0, 1.0),
    (12.0, AIR_FREE, 20.0, 1.5),
    (13.5, AIR_OPENS, 8.0, 1.0),
    (14.5, AIR_OPEN, 6.0, 1.0),
    (40.0, AIR_NONE, 0.0, 1.0),
];

/// How high a player is `t` seconds into the scenario `parachute`, how fast they go up, and how they are in the air.
pub fn jump(t: f32) -> (f32, f32, u8) {
    let t = t % JUMP_SECONDS;
    if t < 1.0 {
        return (0.0, 0.0, AIR_NONE);
    }
    let (mut height, mut down, mut air) = (JUMP_HIGH, 0.0f32, AIR_NONE);
    for (i, (from, is, to, over)) in JUMP.iter().enumerate() {
        if t < *from {
            break;
        }
        let ends = JUMP.get(i + 1).map_or(f32::MAX, |next| next.0).min(t);
        let (was, long) = (down, ends - from);
        // The speed changes evenly over that time, and then holds.
        let changes = long.min(*over);
        down = was + (to - was) * (changes / over);
        height -= (was + down) / 2.0 * changes + down * (long - changes);
        air = *is;
    }
    if height <= 0.0 {
        return (0.0, 0.0, AIR_NONE);
    }
    (height, -down, air)
}

/// Whether the car of the scenario `epave` is a wreck, `t` seconds after its player was met.
fn is_burnt(t: f32) -> bool {
    (8.0..14.0).contains(&((t - FOOT_BEFORE_CAR).max(0.0) % 24.0))
}

/// The life of the engine of the scenario `usure`, `t` seconds after the car was boarded: from 1 to nearly nothing in
/// half a minute, ten seconds like that, and whole again.
fn engine_worn(t: f32) -> f32 {
    let t = t.max(0.0) % 45.0;
    if t < 40.0 { 1.0 - 0.95 * (t / 30.0).min(1.0) } else { 1.0 }
}

/// Where the helicopter is `t` seconds into a run of `seconds`: its distance to the host over the
/// ground and its height. On the ground until it is boarded and again from when it is left.
pub fn flight(t: f32, seconds: f32) -> (f32, f32) {
    let way = (FLIGHT_FAR - RADIUS_WITH_HELICOPTER) / AWAY_SPEED;
    let since = t - AWAY_AT;
    let out = since.min(2.0 * way + AWAY_FOR - since).clamp(0.0, way);
    let up = (t - FOOT_BEFORE_CAR).min(seconds - FOOT_AFTER_CAR - t).max(0.0);
    (
        RADIUS_WITH_HELICOPTER + out * AWAY_SPEED,
        (up * CLIMB_SPEED).min(FLIGHT_HEIGHT),
    )
}

pub struct Player {
    pub name: String,
    id: u32,
    index: usize,
    scenario: Scenario,
    seconds: f32,
    line: Line,
    /// The host's address, and the door it is shown the invitation at; without one, an older game.
    to: SocketAddr,
    door: Option<Door>,
    born: Instant,

    host_id: Option<u32>,
    host: Option<Host>,
    met_at: Option<Instant>,
    last_rx: Option<Instant>,
    others: BTreeSet<u32>,
    out: Option<&'static str>,
    port_closed: bool,

    /// The followed host position: glides after the real one, so a step of the host is not a jump.
    center: [f32; 3],
    angle: f32,
    /// The circle's radius and the height over the host.
    radius: f32,
    height: f32,
    pos: Option<[f32; 3]>,
    heading: f32,
    last_tick: Instant,
    last_hello: Option<Instant>,
    last_ping: Option<Instant>,
    seq: u16,
    shots: u32,
    chat_sent: bool,
    race: Race,
    pub share: Share,
    streets: crate::streets::Streets,
    looks: crate::dress::Looks,
    pub visit: Visit,
    pub borrowed: Borrowed,
    pub ride: Ride,
    pub doors: Doors,
    /// Where they fall, in which round.
    falls_at: Option<(u32, [f32; 3])>,
    air_said: Instant,
    air_seq: u16,
    riding: Option<Riding>,
    /// Where the player is instead of on the circle.
    placed: Option<[f32; 3]>,
    pub wears: Wears,
    throws: Throws,
    burning: Burning,
    spoken: Spoken,
    /// Writes down what the host tells of its street.
    record: Option<crate::tape::Recorder>,
    /// How many packets with places of it came, and the newest time in one, as a game says it to the host.
    heard: (u32, u32),
    news: Vec<String>,
    /// The model of the car driven.
    car: u64,
    skid: Skid,
    far_off: FarOff,
    ram: Ram,
    brawl: Brawl,
    carry: Carry,
    slid: Option<Slid>,
    /// When the engine's life was said last.
    lives_said: Option<f32>,
    /// When it was said last that the car is a wreck, or whole, and which.
    harm_said: Option<(f32, bool)>,

    sent: u64,
    received: u64,
    ping_ms: Option<u64>,
}

impl Player {
    pub fn new(config: &Config, index: usize, name: String) -> std::io::Result<Self> {
        // Its own port for each, and on this PC its own address too (127.0.0.2, .3...), as
        // separate PCs would have: the host lets only so many new players in from one address.
        // Connected, so only the host's packets get in.
        let from = if config.to.ip().is_loopback() {
            Ipv4Addr::new(127, 0, 0, 1 + index as u8)
        } else {
            Ipv4Addr::UNSPECIFIED
        };
        let sock = UdpSocket::bind(SocketAddr::from((from, 0)))?;
        sock.connect(config.to)?;
        sock.set_nonblocking(true)?;
        let now = Instant::now();
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.subsec_nanos());
        let port = u32::from(sock.local_addr()?.port());
        let id = ((port << 16) ^ clock ^ std::process::id().wrapping_mul(0x9E37_79B9)).max(1);
        let record = config.record.as_deref().filter(|_| index == 0).map(crate::tape::Recorder::new).transpose()?;
        Ok(Self {
            name,
            id,
            record,
            heard: (0, 0),
            index,
            scenario: config.scenario,
            seconds: config.seconds as f32,
            line: Line::new(sock, config.line),
            to: config.to,
            door: config
                .secret
                .clone()
                .and_then(|s| Door::guest(s, &[], id, Way::Straight(config.to), 0)),
            born: now,
            host_id: None,
            host: None,
            met_at: None,
            last_rx: None,
            others: BTreeSet::new(),
            out: None,
            port_closed: false,
            center: [0.0; 3],
            angle: TAU * index as f32 / config.players as f32,
            radius: RADIUS_ON_FOOT,
            height: 0.0,
            pos: None,
            heading: 0.0,
            last_tick: now,
            last_hello: None,
            last_ping: None,
            seq: 0,
            shots: 0,
            chat_sent: false,
            race: Race::default(),
            share: Share::new(config.object),
            streets: crate::streets::Streets::default(),
            looks: crate::dress::Looks::default(),
            visit: Visit::default(),
            borrowed: Borrowed::default(),
            ride: Ride::new(index, config.places, config.ride),
            doors: Doors::default(),
            falls_at: None,
            air_said: now,
            air_seq: 0,
            riding: None,
            placed: None,
            wears: Wears::new(config.outfit),
            throws: Throws::new(config.object, config.weapon),
            burning: Burning::default(),
            spoken: Spoken::default(),
            news: Vec::new(),
            car: CAR,
            skid: Skid::default(),
            far_off: FarOff::default(),
            ram: Ram::default(),
            brawl: Brawl::new(config.blow),
            carry: Carry::default(),
            slid: None,
            lives_said: None,
            harm_said: None,
            sent: 0,
            received: 0,
            ping_ms: None,
        })
    }

    /// How the writing goes, if this player writes.
    pub fn tape(&mut self) -> Option<String> {
        self.record.as_mut().map(crate::tape::Recorder::says)
    }

    /// The host answered and gave its position.
    /// When the host was met, if it was.
    pub fn met_at(&self) -> Option<Instant> {
        self.met_at
    }

    pub fn met_host(&self) -> bool {
        self.host.is_some()
    }

    /// The host closed the session or kicked the player.
    pub fn is_out(&self) -> bool {
        self.out.is_some()
    }

    pub fn others_seen(&self) -> usize {
        self.others.len()
    }

    fn connected(&self, now: Instant) -> bool {
        self.out.is_none()
            && self
                .last_rx
                .is_some_and(|t| now.duration_since(t) < HOST_SILENCE)
    }

    pub fn has_ping(&self) -> bool {
        self.ping_ms.is_some()
    }

    fn clock_ms(&self, now: Instant) -> u64 {
        // Never zero, which some readers take for "no stamp".
        now.duration_since(self.born).as_millis() as u64 + 1
    }

    /// To the host, sealed as the game does; as it is, with no invitation (an older game).
    fn send(&mut self, bytes: &[u8]) {
        let sealed = match &self.door {
            Some(door) => door.at(self.to).and_then(|host| door.seals(host, bytes)),
            None => Some(bytes.to_vec()),
        };
        if let Some(bytes) = sealed {
            self.send_as_it_is(&bytes);
        }
    }

    fn send_as_it_is(&mut self, bytes: &[u8]) {
        match self.line.send_to(bytes, self.to, Instant::now()) {
            Ok(()) => self.sent += 1,
            Err(e) => self.note_error(e.kind()),
        }
    }

    fn note_error(&mut self, kind: ErrorKind) {
        // Windows reports a closed port on the next call of the socket.
        if matches!(
            kind,
            ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
        ) {
            self.port_closed = true;
        }
    }

    pub fn receive(&mut self, now: Instant) {
        if let Err(e) = self.line.step(now) {
            self.note_error(e.kind());
        }
        for _ in 0..256 {
            match self.line.recv_from(now) {
                Ok((bytes, _)) => self.take(&bytes, now),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => self.note_error(e.kind()),
            }
        }
        self.at_the_door(now);
    }

    /// What is said at the host's door, and how that went.
    fn at_the_door(&mut self, now: Instant) {
        let ms = self.clock_ms(now);
        let Some(door) = self.door.as_mut().filter(|_| self.out.is_none()) else { return };
        door.step(ms);
        let (out, news) = (door.take_out(), door.take_news());
        for (_, bytes) in out {
            self.send_as_it_is(&bytes);
        }
        for said in news {
            if let News::Refused(why) = said {
                self.out = Some(match why {
                    Why::Short | Why::Wrong => "refusé : cette invitation n'est pas celle de la partie",
                    Why::Full => "refusé : la partie est complète",
                    Why::Over => "la partie de cette invitation est finie",
                    Why::Version => "refusé : l'hôte a une autre version du jeu en ligne",
                    Why::Silent => "l'hôte ne répond pas",
                });
            }
        }
    }

    /// Whether the host may be spoken to: it was shown the invitation, or there is none to show.
    fn may_speak(&self) -> bool {
        self.door.as_ref().is_none_or(Door::is_in)
    }

    fn take(&mut self, bytes: &[u8], now: Instant) {
        if leonida_invite::is_ours(bytes) {
            (self.received, self.port_closed) = (self.received + 1, false);
            let (ms, way) = (self.clock_ms(now), Way::Straight(self.to));
            match &mut self.door {
                Some(door) => door.hear(way, false, bytes, ms),
                None => self.out = Some("refusé : l'hôte demande l'invitation entière (--invite)"),
            }
            return;
        }
        let opened = match &self.door {
            Some(door) => door.opens(Way::Straight(self.to), bytes, self.clock_ms(now)),
            None => Some(bytes.to_vec()),
        };
        let Some(opened) = opened else { return };
        let bytes = opened.as_slice();
        // As the game does, whoever asks: a direct host lets nobody in who does not answer.
        if let Some(RelayMessage::Ping { nonce, client_ms }) = RelayMessage::decode(bytes) {
            self.send(&RelayMessage::Pong { nonce, client_ms }.encode());
            return;
        }
        if let Some(RelayMessage::Pong { client_ms, .. }) = RelayMessage::decode(bytes) {
            self.received += 1;
            self.last_rx = Some(now);
            self.ping_ms = Some(self.clock_ms(now).saturating_sub(client_ms));
            return;
        }
        let Some(packet) = MycpPacket::decode(bytes) else {
            if let Some(record) = &mut self.record {
                record.heard(self.host_id, self.id, bytes, false, now);
            }
            return;
        };
        self.received += 1;
        self.last_rx = Some(now);
        self.port_closed = false;
        let ms = self.clock_ms(now) as u32;
        let (packet, inside) = match self.spoken.hear(self.id, &packet, ms) {
            None => (packet, None),
            Some(heard) => {
                for answer in heard.answers {
                    self.send(&answer);
                }
                let Some((packet, inside)) = heard.inside.and_then(|b| Some((MycpPacket::decode(&b)?, b))) else {
                    return;
                };
                (packet, Some(inside))
            }
        };
        if let Some(record) = &mut self.record {
            record.heard(self.host_id, self.id, inside.as_deref().unwrap_or(bytes), inside.is_some(), now);
        }
        if let Some(at_ms) = streets::at_ms(bytes) {
            let newer = self.heard.0 == 0 || at_ms.wrapping_sub(self.heard.1) as i32 > 0;
            self.heard = (self.heard.0.wrapping_add(1), if newer { at_ms } else { self.heard.1 });
        }
        match packet {
            // The host passes the other players' states on: only its own carries the host flag.
            MycpPacket::State(s) if s.flags & FLAG_IS_HOST != 0 => {
                self.host_id = Some(s.peer_id);
                // At the title screen the host has no character and sends zeros.
                if s.kind == PKT_STATE && s.pos.iter().any(|v| v.abs() > 0.25) {
                    if self.host.is_none() {
                        self.center = s.pos;
                        self.met_at = Some(now);
                    }
                    self.host = Some(Host {
                        pos: s.pos,
                        heading: s.heading_deg,
                        model: s.ped_model,
                        slot: s.protag_slot,
                    });
                    self.visit.host(&s, now);
                    self.borrowed.host(&s, now);
                    self.ride.host(&s, now);
                }
            }
            MycpPacket::State(s) if s.kind == PKT_BYE => {
                self.others.remove(&s.peer_id);
                if self.host_id == Some(s.peer_id) {
                    self.out = Some("l'hôte a fermé la partie ou renvoyé le joueur");
                }
            }
            MycpPacket::State(s) if s.peer_id != self.id => {
                if self.others.insert(s.peer_id) {
                    self.wears.somebody_came();
                }
            }
            MycpPacket::StateBag(b) if self.host_id == Some(b.peer_id) => {
                if let Some(pieces) = self.wears.host(&b.bag) {
                    self.news.push(format!("tenue de l'hôte entendue, {pieces} pièces mises"));
                }
            }
            MycpPacket::Event(CoopEvent {
                kind:
                    CoopEventKind::PeerKicked {
                        target_peer_id,
                        banned,
                    },
                ..
            }) if target_peer_id == self.id => {
                self.out = Some(if banned {
                    "banni par l'hôte"
                } else {
                    "renvoyé par l'hôte"
                });
            }
            MycpPacket::Share(p) => self.share.heard(&p, self.id, self.host_id),
            MycpPacket::WorldSync(_) | MycpPacket::Named(_) => {
                self.news.extend(self.streets.heard(&packet, bytes.len(), self.pos.unwrap_or_default(), now));
            }
            MycpPacket::Busy(p) if self.host_id == Some(p.host_peer_id) => {
                self.news.extend(self.looks.heard_busy(&p, now));
            }
            MycpPacket::Clothes(p) if self.host_id == Some(p.host_peer_id) => {
                self.news.extend(self.looks.heard_clothes(&p, now));
            }
            MycpPacket::Cars(p) if self.host_id == Some(p.host_peer_id) => {
                let seen = self.streets.seen.values().filter(|s| s.vehicle).count();
                self.news.extend(self.looks.heard(&p, seen, now));
            }
            MycpPacket::Doors(p) if self.scenario == Scenario::Doors && self.host_id == Some(p.peer_id) => {
                self.news.extend(self.doors.heard(&p, now));
            }
            MycpPacket::Holds(p) if self.host_id == Some(p.peer_id) => {
                self.carry.heard(&p);
                self.news.extend(self.carry.take_news());
            }
            MycpPacket::Blows(p) if self.host_id == Some(p.peer_id) => {
                self.brawl.heard(&p);
                self.news.extend(self.brawl.take_news());
            }
            MycpPacket::Burns(p) if self.host_id == Some(p.peer_id) => self.throws.heard(&p, &mut self.news),
            // Only the host starts and stops a race.
            MycpPacket::PartySync(p) if self.host_id == Some(p.peer_id) => {
                self.race.told(&p.msg, now);
            }
            _ => {}
        }
    }

    fn doing(&self, t: f32) -> Doing {
        match self.scenario {
            Scenario::Heights => heights(t).doing,
            Scenario::Falls => falls(t).doing,
            Scenario::Parachute if jump(t).0 > 0.0 => Doing::Stand,
            Scenario::Parachute => Doing::Walk,
            Scenario::Aim => Doing::Aim {
                trigger: t % SHOT_EVERY >= SHOT_EVERY - TRIGGER_HELD,
            },
            Scenario::Drive | Scenario::Wear | Scenario::Wreck if t >= FOOT_BEFORE_CAR && t < self.seconds - FOOT_AFTER_CAR => {
                Doing::Drive
            }
            Scenario::Skid | Scenario::FarOff | Scenario::Ram if t >= FOOT_BEFORE_CAR => Doing::Drive,
            Scenario::Fly if t >= FOOT_BEFORE_CAR && t < self.seconds - FOOT_AFTER_CAR => {
                Doing::Fly
            }
            Scenario::Doors if (FOOT_BEFORE_CAR..drives_until(self.seconds)).contains(&t) => Doing::Drive,
            Scenario::Doors => Doing::Walk,
            Scenario::Skid | Scenario::FarOff | Scenario::Ram | Scenario::Brawl | Scenario::Carry | Scenario::Ride => Doing::Stand,
            Scenario::Throw | Scenario::Cloud(_) => Doing::Stand,
            Scenario::Drive | Scenario::Wear | Scenario::Wreck | Scenario::Fly | Scenario::Chat | Scenario::Far | Scenario::Borrow => Doing::Walk,
            _ if (t / GAIT_SECONDS) as u32 % 2 == 1 => Doing::Run,
            _ => Doing::Walk,
        }
    }

    /// One step: a HELLO until the host's position is known, then a state.
    pub fn tick(&mut self, now: Instant) {
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.25);
        self.last_tick = now;
        if self.is_out() || !self.may_speak() {
            return;
        }
        let t = self.met_at.map(|m| now.duration_since(m).as_secs_f32());
        if self.scenario == Scenario::Mute && t.is_some_and(|t| t > MUTE_AFTER) {
            return;
        }
        // Once the host answered: before that it may not have heard of the player.
        if self.last_rx.is_some()
            && self
                .last_ping
                .is_none_or(|p| now.duration_since(p) >= Duration::from_secs(1))
        {
            self.last_ping = Some(now);
            let says = crate::streets::Streets::says(self.id);
            self.send(&says);
            if let (came @ 1.., newest_ms) = self.heard {
                self.send(&heard::HeardPacket { peer_id: self.id, came, newest_ms, late_ms: 0, drawn_ms: 0 }.encode());
            }
            let nonce = self.sent as u32;
            let ping = RelayMessage::Ping {
                nonce,
                client_ms: self.clock_ms(now),
            };
            self.send(&ping.encode());
        }
        if self.last_rx.is_some() && let Some(asks) = self.looks.ask(&self.streets.seen, self.id, now) {
            self.send(&asks);
        }
        let (Some(t), Some(host)) = (t, &self.host) else {
            if self
                .last_hello
                .is_none_or(|h| now.duration_since(h) >= Duration::from_secs(1))
            {
                self.last_hello = Some(now);
                let hello = self.blank(PKT_HELLO, now);
                self.send(&hello.encode());
            }
            return;
        };
        let (host_pos, host_model, host_slot) = (host.pos, host.model, host.slot);
        let host_looks = host.heading;
        let doing = self.doing(t);
        (self.radius, self.height) = match self.scenario {
            Scenario::Drive | Scenario::Wear | Scenario::Wreck | Scenario::Ram => (RADIUS_WITH_CAR, 0.0),
            Scenario::Doors if doing == Doing::Drive => (RADIUS_WITH_CAR, 0.0),
            Scenario::Fly => flight(t, self.seconds),
            Scenario::Heights => (RADIUS_WITH_CAR, heights(t).height),
            Scenario::Falls => (RADIUS_WITH_CAR, falls(t).height),
            Scenario::Parachute => (RADIUS_WITH_CAR, jump(t).0),
            _ => (RADIUS_ON_FOOT, 0.0),
        };
        let mut doing = doing;
        let mut fights = false;
        if self.scenario == Scenario::Race
            && let Some(at) = self.race.step(self.pos, host_pos[2], now)
        {
            // The path instead of the circle, and beside the finish once there.
            (self.center, self.radius) = (at, 0.0);
            doing = Doing::Drive;
        } else if self.scenario == Scenario::Borrow
            && self.index == 0
            && let Some((model, middle, angle)) = self.borrowed.drives(now)
        {
            // The first player takes the car, the others watch.
            (self.car, self.angle, self.radius) = (model, angle % TAU, TURN);
            self.center = [middle[0], middle[1], middle[2] + CAR_ORIGIN_DROP];
            doing = Doing::Drive;
        } else if self.scenario == Scenario::Skid {
            // (On foot where the car will be, until they get in.)
            let is = self.skid.step(host_pos, host_looks, if doing == Doing::Drive { dt } else { 0.0 });
            self.placed = Some(vec3_add(is.pos, [0.0, 0.0, CAR_ORIGIN_DROP]));
            self.slid = Some(is);
            self.news.extend(self.skid.take_news());
        } else if self.scenario == Scenario::FarOff {
            let is = self.far_off.step(host_pos, host_looks, if doing == Doing::Drive { dt } else { 0.0 });
            self.placed = Some(vec3_add(is.pos, [0.0, 0.0, CAR_ORIGIN_DROP]));
            self.slid = Some(is);
            self.news.extend(self.far_off.take_news());
        } else if self.scenario == Scenario::Carry {
            let ms = self.clock_ms(now) as u32;
            let (at, packet) = self.carry.step(&self.streets.seen, host_pos, t, self.id, ms);
            self.placed = at;
            if at.is_none() {
                self.step(host_pos, doing, dt);
            }
            packet.into_iter().for_each(|packet| self.send(&packet));
            self.news.extend(self.carry.take_news());
        } else if self.scenario == Scenario::Brawl {
            let is = self.brawl.step(&self.streets.seen, host_pos, t, self.id);
            self.placed = is.at;
            if is.at.is_some() {
                self.heading = is.looks;
            } else {
                self.step(host_pos, doing, dt);
            }
            fights = is.fights;
            is.packets.iter().for_each(|packet| self.send(packet));
            self.news.extend(self.brawl.take_news());
        } else if self.scenario == Scenario::Ram {
            // (Beside the host until the cars around are known.)
            let begun = doing == Doing::Drive;
            let at = if begun { self.ram.step(&self.streets.seen, host_pos, t - FOOT_BEFORE_CAR, now) } else { None };
            self.placed = at.map(|at| vec3_add(at, [0.0, 0.0, CAR_ORIGIN_DROP]));
            if at.is_none() {
                self.step(host_pos, doing, dt);
            }
            self.news.extend(self.ram.take_news());
        } else if self.scenario == Scenario::Falls {
            // Before the host's eyes, and there for the whole round wherever they turn.
            let round = (t / FALLS_SECONDS) as u32;
            let (_, at) = *self.falls_at.get_or_insert_with(|| (round, before(host_pos, host_looks)));
            if self.falls_at.is_some_and(|f| f.0 != round) {
                self.falls_at = Some((round, before(host_pos, host_looks)));
            }
            self.placed = Some([at[0], at[1], at[2] + self.height]);
        } else if self.scenario == Scenario::Ride {
            self.step(host_pos, doing, dt);
            let (at, riding) = self.ride.step(self.on_the_circle(), now, dt);
            (self.placed, self.riding) = (Some(at), riding);
            if riding.is_some() {
                doing = Doing::Ride;
            }
            self.news.extend(self.ride.take_news());
        } else {
            let around = self.visit.place.filter(|_| self.scenario == Scenario::Far);
            // (A wreck stands where it burned out.)
            let burnt = self.scenario == Scenario::Wreck && is_burnt(t);
            self.step(around.unwrap_or(host_pos), doing, if burnt { 0.0 } else { dt });
        }
        if let Some(msg) = self.race.progress(self.pos, now) {
            let seq = self.seq;
            self.send(&PartySyncPacket { peer_id: self.id, seq, flags: 0, msg }.encode());
        }
        let mut state = self.state(doing, host_model, t, dt, now);
        self.pos = Some(state.pos);
        if fights {
            state.action_flags |= ACT_MELEE;
        }
        if self.scenario == Scenario::Throw {
            let (weapon, does) = self.throws.arm(t, (host_pos, host_looks));
            state.weapon_hash = weapon;
            if let Some((does, to)) = does {
                state.action_flags |= does;
                state.aim_pos = to;
                // (Who throws faces that way, and stays so.)
                self.heading = (state.pos[0] - to[0]).atan2(to[1] - state.pos[1]).to_degrees();
                state.heading_deg = self.heading;
            }
        }
        if self.wears.as_the_host() {
            // Of the same person: a piece made for the other's body is not in the game for this one.
            (state.ped_model, state.protag_slot) = (host_model, host_slot);
        }
        if let Some(bag) = self.wears.due(self.id, self.clock_ms(now) as u32) {
            self.send(&bag);
        }
        state.state_bag_rev = self.wears.revision();
        if self.scenario == Scenario::Heights && heights(t).silent {
            // As if the network had no packet at all: the next one follows the last.
            self.seq = self.seq.wrapping_sub(1);
            return;
        }
        self.send(&state.encode());

        let host_id = self.host_id.unwrap_or(0);
        if self.scenario == Scenario::Far
            && let Some(hit) = self.visit.hit(self.id, host_id, now)
        {
            self.send(&hit);
        }
        if self.scenario == Scenario::Borrow && self.index == 0 && self.borrowed.is_over(now) {
            self.say_goodbye();
            self.out = Some("parti avec la voiture de l'hôte");
            return;
        }
        if self.scenario == Scenario::Parachute && now.duration_since(self.air_said) >= AIR_SAID_EVERY {
            self.air_said = now;
            self.air_seq = self.air_seq.wrapping_add(1);
            let (peer_id, seq) = (self.id, self.air_seq);
            let looks = LooksPacket { peer_id, seq, ..LooksPacket::default() };
            self.send(&looks.in_the_air(jump(t).2).encode());
        }
        if self.scenario == Scenario::Doors && t >= drives_until(self.seconds) {
            let (packet, news) = self.doors.due(self.id, now);
            self.news.extend(news);
            if let Some(packet) = packet {
                self.send(&packet);
            }
        }
        for bytes in self.share.due(self.scenario, (t, self.seconds), (self.id, host_id), host_pos, now) {
            self.send(&bytes);
        }
        if self.scenario == Scenario::Throw {
            let ms = self.clock_ms(now) as u32;
            for bytes in self.throws.due(t, (self.id, state.pos), (host_pos, host_looks), ms, &mut self.news) {
                self.send(&bytes);
            }
        }
        let ms = self.clock_ms(now) as u32;
        let burns = match self.scenario {
            Scenario::Burn => self.burning.alight(t, self.id, ms, &mut self.news),
            Scenario::Cloud(kind) => {
                self.burning.cloud(kind, t, self.id, (host_pos, host_looks), ms, &mut self.news)
            }
            _ => None,
        };
        if let Some(packet) = burns {
            self.send(&packet);
        }
        if self.scenario == Scenario::Wreck && doing == Doing::Drive {
            self.say_harm(t);
        }
        if self.scenario == Scenario::Wear && doing == Doing::Drive && self.lives_said.is_none_or(|s| t - s >= 0.25) {
            let since = t - FOOT_BEFORE_CAR;
            let engine = engine_worn(since);
            let quarters = |life: f32| (life * 4.0).ceil() as u8;
            if self.lives_said.is_none() || quarters(engine) != quarters(engine_worn(since - 0.25)) {
                self.news.push(format!("moteur à {:.0} %", engine * 100.0));
            }
            self.lives_said = Some(t);
            let lives = lives::Lives { engine: lives::said(Some(engine)), tank: lives::WHOLE, body: lives::WHOLE };
            let packet = lives::LivesPacket { peer_id: self.id, seq: self.seq, lives };
            self.send(&packet.encode());
        }
        if doing == (Doing::Aim { trigger: true }) && self.shots <= (t / SHOT_EVERY) as u32 {
            self.shots += 1;
            let origin = [state.pos[0], state.pos[1], state.pos[2] + 0.6];
            let kind = CoopEventKind::Gunshot {
                origin,
                target: state.aim_pos,
                weapon_hash: PISTOL,
                damage: 1.0,
            };
            self.send(
                &CoopEvent {
                    peer_id: self.id,
                    kind,
                }
                .encode(),
            );
        }
        if self.scenario == Scenario::Chat && t >= CHAT_AT && !self.chat_sent {
            self.chat_sent = true;
            let chat = ChatPacket {
                sender_peer_id: self.id,
                platform: PlatformTag::PcWindows,
                flags: 0,
                seq: 1,
                name: self.name.clone(),
                text: format!("Bonjour, ici {} : message de test.", self.name),
            };
            self.send(&chat.encode());
        }
    }

    /// Moves the circle after the host and the player along it.
    fn step(&mut self, host: [f32; 3], doing: Doing, dt: f32) {
        if vec3_dist(host, self.center) > 50.0 {
            self.center = host;
            self.pos = None;
        } else {
            let k = 1.0 - (-4.0 * dt).exp();
            self.center = vec3_add(self.center, vec3_scale(vec3_sub(host, self.center), k));
        }
        let speed = match doing {
            Doing::Walk | Doing::Tumble => WALK_SPEED,
            Doing::Run | Doing::Jump => RUN_SPEED,
            Doing::Drive => CAR_SPEED,
            Doing::Fly => HELICOPTER_SPEED,
            Doing::Aim { .. } | Doing::Stand | Doing::Climb | Doing::Ride => 0.0,
        };
        self.angle = (self.angle + speed / self.radius * dt) % TAU;
    }

    fn on_the_circle(&self) -> [f32; 3] {
        let (sin, cos) = self.angle.sin_cos();
        vec3_add(self.center, [cos * self.radius, sin * self.radius, self.height])
    }

    fn blank(&self, kind: u8, now: Instant) -> CoopStatePacket {
        CoopStatePacket {
            kind,
            peer_id: self.id,
            name: self.name.clone(),
            tx_stamp_ms: self.clock_ms(now) as u32,
            ..CoopStatePacket::default()
        }
    }

    fn state(
        &mut self,
        doing: Doing,
        host_model: u64,
        t: f32,
        dt: f32,
        now: Instant,
    ) -> CoopStatePacket {
        let (sin, cos) = self.angle.sin_cos();
        let r = self.radius;
        let pos = self.placed.unwrap_or_else(|| self.on_the_circle());
        let vel = self.pos.map_or([0.0; 3], |was| {
            let v = vec3_scale(vec3_sub(pos, was), 1.0 / dt);
            let fast = vec3_len(v) / 60.0;
            if fast > 1.0 {
                vec3_scale(v, 1.0 / fast)
            } else {
                v
            }
        });
        // The title gives a character's speed, which a step up made at once has none of.
        let vel = match self.scenario {
            Scenario::Heights => [vel[0], vel[1], heights(t).rising],
            Scenario::Falls => [vel[0], vel[1], falls(t).rising],
            Scenario::Parachute => [vel[0], vel[1], jump(t).1],
            _ => vel,
        };
        let speed = vel[0].hypot(vel[1]);
        let was_heading = self.heading;
        // The title's headings: 0 looks along +Y and they grow counter-clockwise.
        if let Doing::Aim { .. } = doing {
            self.heading = (-cos).atan2(sin).to_degrees();
        } else if speed > 0.3 {
            self.heading = (-vel[0]).atan2(vel[1]).to_degrees();
        }
        self.seq = self.seq.wrapping_add(1);
        let slot = (self.index + usize::from(host_model == PROTAGONISTS[0])) % 2;
        let mut s = self.blank(PKT_STATE, now);
        s.ped_model = PROTAGONISTS[slot];
        s.protag_slot = slot as u8;
        s.pos = pos;
        s.vel = vel;
        s.heading_deg = self.heading;
        s.seq = self.seq;
        s.aim_pos = [pos[0], pos[1], pos[2] + 1.0];
        match doing {
            Doing::Walk => s.action_flags = ACT_WALK,
            Doing::Run => s.action_flags = ACT_RUN,
            Doing::Jump => s.action_flags = ACT_RUN | ACT_JUMP,
            Doing::Tumble => (s.action_flags, s.ragdoll_vel) = (ACT_RAGDOLL, vel),
            Doing::Climb => s.ext_action_flags = EXT_ACT_CLIMB,
            Doing::Stand => {
                // (The speeds at which the game says each.)
                s.action_flags = match speed {
                    4.6.. => ACT_SPRINT,
                    2.2.. => ACT_RUN,
                    0.35.. => ACT_WALK,
                    _ => 0,
                }
            }
            Doing::Ride => {
                if let Some(Riding { seat, car, sits }) = self.riding {
                    s.flags |= FLAG_IN_VEHICLE | FLAG_PASSENGER;
                    s.action_flags = ACT_IN_VEH | ACT_PASSENGER;
                    s.seat_idx = seat;
                    s.ride_host_peer_id = self.host_id.unwrap_or(0);
                    (s.veh_model, s.veh_pos, s.vel) = (car.model, car.pos, car.vel);
                    [s.veh_heading_deg, s.veh_pitch_deg, s.veh_roll_deg] = car.turned;
                    if sits {
                        self.heading = car.turned[0];
                        s.heading_deg = self.heading;
                        s.veh_yaw_rate_deg_s = car.yaw_rate;
                        (s.veh_rgb, s.has_veh_rgb) = (car.rgb.unwrap_or_default(), car.rgb.is_some());
                    }
                }
            }
            Doing::Aim { trigger } => {
                s.weapon_hash = PISTOL;
                s.action_flags = ACT_AIM;
                if trigger {
                    s.action_flags |= ACT_FIRE;
                }
                if speed > 0.3 {
                    s.action_flags |= ACT_WALK;
                }
                // Up, and away from the host.
                s.aim_pos = [pos[0] + cos * 15.0, pos[1] + sin * 15.0, pos[2] + 25.0];
            }
            Doing::Drive => {
                s.flags |= FLAG_IN_VEHICLE;
                s.action_flags = ACT_IN_VEH;
                s.seat_idx = 0;
                s.veh_model = self.car;
                s.veh_pos = [pos[0], pos[1], pos[2] - CAR_ORIGIN_DROP];
                s.veh_heading_deg = self.heading;
                s.veh_yaw_rate_deg_s = if r > 0.0 { (CAR_SPEED / r).to_degrees() } else { 0.0 };
                // (Another player's car keeps its colour.)
                if self.scenario != Scenario::Borrow {
                    s.veh_rgb = [255, 64, 160];
                    s.has_veh_rgb = true;
                }
                if self.scenario == Scenario::Doors {
                    s.door_mask = DOOR_BIT_TRUNK;
                }
                s.veh_steer_rad = 0.24;
                s.veh_throttle_brake = 72;
                s.veh_flags = VEH_FLAG_ENGINE_ON | VEH_FLAG_HEADLIGHTS;
                if self.scenario == Scenario::Wreck && is_burnt(t) {
                    (s.veh_steer_rad, s.veh_throttle_brake, s.veh_flags, s.veh_yaw_rate_deg_s) = (0.0, 0, 0, 0.0);
                }
                if let Some(is) = self.slid {
                    (s.vel, s.veh_heading_deg, s.veh_yaw_rate_deg_s) = (is.vel, is.heading, is.yaw_rate);
                    (s.heading_deg, self.heading) = (is.heading, is.heading);
                    (s.veh_steer_rad, s.veh_throttle_brake) = (is.steer, is.pedals);
                    if is.handbrake {
                        s.veh_flags |= VEH_FLAG_HANDBRAKE | VEH_FLAG_BRAKE_LIGHTS;
                    } else if is.pedals < 0 {
                        s.veh_flags |= VEH_FLAG_BRAKE_LIGHTS;
                    }
                }
            }
            Doing::Fly => {
                s.flags |= FLAG_IN_VEHICLE;
                s.action_flags = ACT_IN_VEH;
                s.seat_idx = 0;
                s.veh_model = HELICOPTER;
                s.veh_pos = [pos[0], pos[1], pos[2] - CAR_ORIGIN_DROP];
                s.veh_heading_deg = self.heading;
                // Nose down the faster it goes.
                s.veh_pitch_deg = -0.5 * speed;
                let turned = (self.heading - was_heading + 540.0).rem_euclid(360.0) - 180.0;
                s.veh_yaw_rate_deg_s = (turned / dt).clamp(-90.0, 90.0);
                s.veh_rgb = [255, 64, 160];
                s.has_veh_rgb = true;
                s.veh_flags = VEH_FLAG_ENGINE_ON | VEH_FLAG_HEADLIGHTS;
            }
        }
        if self.scenario == Scenario::Chat && (CHAT_AT - 2.0..CHAT_AT).contains(&t) {
            s.flags |= FLAG_TYPING_CHAT;
        }
        s
    }

    /// What became of the car, as a game says it: when it changes, and again every second.
    fn say_harm(&mut self, t: f32) {
        let burnt = is_burnt(t);
        let changed = self.harm_said.map_or(burnt, |said| said.1 != burnt);
        if !changed && self.harm_said.is_none_or(|said| t - said.0 < 1.0) {
            return;
        }
        if changed {
            self.news.push(if burnt { "la voiture explose" } else { "la voiture est réparée" }.to_owned());
        }
        self.harm_said = Some((t, burnt));
        let kind = CoopEventKind::VehDamage {
            net_ent_id: 0,
            doors_broken_mask: 0,
            doors_open_mask: 0,
            windows_broken_mask: 0,
            lights_state_mask: 0,
            tire_burst_mask: 0,
            damage_flags: if burnt { VEH_DMG_FLAG_WRECKED } else { VEH_DMG_FLAG_REPAIRED },
        };
        self.send(&CoopEvent { peer_id: self.id, kind }.encode());
    }

    pub fn say_goodbye(&mut self) {
        if !self.is_out() && self.may_speak() {
            let bye = self.blank(PKT_BYE, Instant::now());
            self.send(&bye.encode());
        }
    }

    /// What happened since the last look, for a line each.
    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }

    pub fn status(&self, now: Instant) -> String {
        let link = match (self.out, self.connected(now)) {
            (Some(why), _) => why,
            (None, true) => "connecté",
            (None, false) if self.port_closed => "non connecté (aucun hôte sur ce port)",
            (None, false) => "non connecté",
        };
        let host = self.host.as_ref().map_or_else(
            || "position pas encore reçue".to_owned(),
            |h| format!("({:.1}, {:.1}, {:.1})", h.pos[0], h.pos[1], h.pos[2]),
        );
        let ping = self
            .ping_ms
            .map_or_else(|| "?".to_owned(), |ms| ms.to_string());
        let mut line = format!(
            "{} : {link} | hôte {host} | envoyés {} | reçus {} | ping {ping} ms | autres joueurs {}",
            self.name,
            self.sent,
            self.received,
            self.others_seen()
        );
        if self.share.host_things > 0 {
            line.push_str(&format!(" | choses de l'hôte {}", self.share.host_things));
        }
        match self.scenario {
            Scenario::Far => line.push_str(&format!(" | {}", self.visit.says())),
            Scenario::Borrow if self.index == 0 => line.push_str(&format!(" | {}", self.borrowed.says())),
            Scenario::Borrow => line.push_str(&format!(" | {}", self.share.says_cars())),
            Scenario::Ride => line.push_str(&format!(" | {}", self.ride.says())),
            Scenario::Doors => line.push_str(&format!(" | {}", self.doors.says())),
            Scenario::Throw => line.push_str(&format!(" | {}", self.throws.says())),
            Scenario::Burn | Scenario::Cloud(_) => line.push_str(&format!(" | {}", self.burning.says())),
            _ => {}
        }
        line.push_str(&self.wears.says());
        for reply in &self.share.answers {
            line.push_str(match reply {
                Reply::Yes => " | cadeau pris",
                Reply::No => " | cadeau refusé",
                Reply::Failed => " | cadeau accepté, mais leur jeu n'a pas pu le donner",
            });
        }
        line
    }

    pub fn verdict(&self) -> String {
        let what = match (self.met_host(), self.host_id.is_some()) {
            (true, _) => "OK : l'hôte a répondu et envoyé sa position".to_owned(),
            (false, true) => {
                "ÉCHEC : l'hôte répond mais n'a pas de position (pas encore en jeu ?)".to_owned()
            }
            (false, false) => match self.out {
                Some(why) => format!("ÉCHEC : {why}"),
                None if self.port_closed => "ÉCHEC : aucun hôte n'écoute sur ce port".to_owned(),
                None => "ÉCHEC : aucune réponse de l'hôte".to_owned(),
            },
        };
        let seen = match self.scenario {
            Scenario::Far => format!(" ; {}", self.visit.says()),
            Scenario::Borrow if self.index == 0 => format!(" ; {}", self.borrowed.says()),
            Scenario::Borrow => format!(" ; {}", self.share.says_cars()),
            Scenario::Ride => format!(" ; {}", self.ride.says()),
            Scenario::Doors => format!(" ; {}", self.doors.says()),
            _ => String::new(),
        };
        let seen = seen + &self.wears.says();
        format!(
            "{} : {what}{seen} ({} envoyés, {} reçus)",
            self.name, self.sent, self.received
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_round_of_heights_moves_as_it_says() {
        let step = 0.001;
        let mut was = heights(0.0);
        let (mut jumps, mut steps, mut silent) = (0, 0, 0.0);
        for i in 1..=(HEIGHTS_SECONDS / step) as u32 {
            let now = heights(i as f32 * step);
            let rise = now.height - was.height;
            if rise.abs() > 0.5 {
                steps += 1;
                assert!((rise - HEIGHTS_STEP).abs() < 0.01, "{rise} m at once");
            } else {
                let said = was.rising * step;
                assert!((rise - said).abs() < 0.01, "{rise} m, {said} said");
            }
            jumps += u32::from(now.doing == Doing::Jump && was.doing != Doing::Jump);
            silent += if now.silent { step } else { 0.0 };
            assert!(now.doing != Doing::Drive || now.height == 0.0);
            was = now;
        }
        assert_eq!((jumps, steps), (2, 1));
        assert!((silent - 1.0).abs() < 0.01, "{silent} s without a packet");
        assert!(heights(16.31).height > 0.9, "cut off near the top of the jump");
    }

    #[test]
    fn the_flight_goes_past_the_far_limit_and_comes_back_without_a_jump() {
        const SECONDS: f32 = 60.0;
        let step = 0.033;
        let mut was = flight(0.0, SECONDS);
        assert_eq!(was, (RADIUS_WITH_HELICOPTER, 0.0), "on foot first");
        let (mut far, mut high, mut left, mut back) = (0.0f32, 0.0f32, false, false);
        for i in 1..=(SECONDS / step) as u32 {
            let t = i as f32 * step;
            let now = flight(t, SECONDS);
            let speed = (now.0 - was.0).hypot(now.1 - was.1) / step;
            assert!(speed < AWAY_SPEED + CLIMB_SPEED, "{speed} m/s at {t} s");
            if t < FOOT_BEFORE_CAR || t >= SECONDS - FOOT_AFTER_CAR {
                assert_eq!(now.1, 0.0, "on foot in the air at {t} s");
            }
            let away = now.0.hypot(now.1);
            left |= away > 260.0;
            back |= left && away < 245.0;
            (far, high) = (far.max(now.0), high.max(now.1));
            was = now;
        }
        assert!((far - FLIGHT_FAR).abs() < 0.1 && high == FLIGHT_HEIGHT);
        assert!(left && back, "gone past where it is taken away, and back where it is made");
        assert_eq!(was.0, RADIUS_WITH_HELICOPTER);
    }
}
