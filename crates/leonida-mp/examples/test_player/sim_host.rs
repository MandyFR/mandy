//! A host without the game: answers as `leonida-coop`'s direct host does (`host_lobby` and its
//! network step) and notes what each player sent. Written from that code, it is not that code.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use leonida_invite::{Door, Secret, Way};
use leonida_mp::doors::{DoorSaid, DoorsPacket};
use leonida_mp::*;

const HOST_ID: u32 = 0x00C0_FFEE;
/// The host's lobby holds eight, itself included.
const MAX_GUESTS: usize = 7;
/// Forgets a silent player after this long; the game waits 20 s, and 30 s after a join.
pub const SILENCE: Duration = Duration::from_secs(4);

/// What one player sent.
#[derive(Clone, Debug)]
pub struct Guest {
    pub name: String,
    addr: SocketAddr,
    id: u32,
    last_rx: Instant,
    last_seq: Option<u16>,
    first_state: Option<Instant>,
    last_state: Option<Instant>,
    pub hellos: u32,
    pub pings: u32,
    pub states: u32,
    pub lost: u32,
    pub walking: u32,
    pub running: u32,
    pub driving: u32,
    pub aiming: u32,
    /// States that name no weapon.
    pub empty_handed: u32,
    pub trigger: u32,
    pub jumping: u32,
    pub tumbling: u32,
    pub climbing: u32,
    /// The states on the way down at more than 5 m/s.
    pub falling: u32,
    /// How they were in the air, one after the other.
    pub air: Vec<u8>,
    pub shots: u32,
    pub cars: Vec<u64>,
    pub weapons: Vec<u32>,
    pub models: Vec<u64>,
    pub chats: Vec<String>,
    /// The race as the player told it: the way left, whether it arrived, its time.
    pub race: Vec<(f32, bool, u32)>,
    /// The things the player said it has, by kind, each time the number changed.
    pub things: Vec<(ThingKind, usize)>,
    pub offers: Vec<Offer>,
    /// The packets of what it shares that were read.
    pub shared: u32,
    /// The seat the player said it was in, -1 on foot, each time it changed.
    pub seats: Vec<i8>,
    /// The states of a passenger that a game would not send, and how far the vehicle they name was from the host's.
    pub odd_rides: u32,
    pub ride_off: f32,
    /// What the player said it wears, each time it did: the number, and whether it said it again.
    pub outfits: Vec<(u16, bool, BagKind)>,
    /// Nearest and farthest from the host, flat distance.
    pub near: f32,
    pub far: f32,
    /// The most above the host.
    pub high: f32,
    pub top_speed: f32,
    /// The longest way between two states, in metres.
    pub biggest_step: f32,
    /// The longest wait between two states, in seconds.
    pub longest_wait: f32,
    /// How each door it said stood: its number, how far open, whether at rest.
    pub doors: Vec<(u64, f32, bool)>,
    /// The states of a driver whose boot stands open.
    pub boot_open: u32,
    /// The life of the engine of their vehicle, each time it was said.
    pub engines: Vec<u8>,
    /// The marks of its harm, each time they were.
    pub harms: Vec<u8>,
    last_pos: Option<[f32; 3]>,
    pub said_bye: bool,
    pub timed_out: bool,
}

impl Guest {
    /// States a second.
    pub fn rate(&self) -> f32 {
        match (self.first_state, self.last_state) {
            (Some(a), Some(b)) if b > a => {
                self.states.saturating_sub(1) as f32 / b.duration_since(a).as_secs_f32()
            }
            _ => 0.0,
        }
    }
}

/// What the host does besides strolling.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Plays {
    Nothing,
    /// Starts a race a second after the first player came, as the game's host does.
    Race,
    /// Is in a car of its own for [`IN_CAR`] from then on, gets out and leaves it there.
    Car,
    /// Goes to the first player after [`VISITS_AFTER`].
    Visits,
    /// Gets in a car, stands, drives, stands, gets out and in again ([`rides`]).
    Rides,
    /// Says once a second, for [`DOOR_SAID_FOR`], that it opened a door.
    Door,
}

const IN_CAR: Duration = Duration::from_secs(2);
const VISITS_AFTER: Duration = Duration::from_secs(2);
const DOOR_SAID_FOR: Duration = Duration::from_secs(4);
pub const HOST_CAR: u64 = 0x0CA2;
pub const HOSTS_DOOR: u64 = 0xD00F_0001;
/// How far the host's car goes, and when the host changes clothes.
pub const DRIVES: f32 = 16.0;
const CHANGES_AFTER: Duration = Duration::from_secs(5);

/// The host of [`Plays::Rides`], `t` seconds after the first player came: how far the car is, how fast, and whether
/// they are in it.
fn rides(t: f32) -> (f32, f32, bool) {
    let speed = if (7.0..9.0).contains(&t) { DRIVES / 2.0 } else { 0.0 };
    ((t - 7.0).clamp(0.0, 2.0) * DRIVES / 2.0, speed, (1.0..12.0).contains(&t) || t >= 14.0)
}

/// What the host wears, before and after it changed: numbers of nothing in the game.
pub fn clothes(changed: bool) -> BagKind {
    let pieces = if changed { 7 } else { 5 };
    BagKind::PedAppearance {
        ped_model_hash: crate::player::PROTAGONISTS[0],
        outfit_hash: 0x0F17,
        walk_arch_hash: 0,
        items: (1..=pieces).map(|i| OutfitSlotItem { slot_hash: 0, item_hash: 0x0C10_0000 + i }).collect(),
        body: PedBodyParams::DEFAULT,
        donor_model_hash: 0,
        donor_outfit_handle: 0,
        hair_color_primary: 3,
        appearance_flags: 0,
    }
}

pub struct SimHost {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Vec<Guest>>,
}

/// How far ahead of the host the finish of its race is.
pub const RACE_LENGTH: f32 = 60.0;

impl SimHost {
    /// `secret`: what its invitation has behind the address.
    pub fn start(plays: Plays, secret: Secret) -> std::io::Result<Self> {
        Self::start_late(plays, secret, Duration::ZERO)
    }

    /// The same, of a host that says nothing before that long.
    pub fn start_late(plays: Plays, secret: Secret, late: Duration) -> std::io::Result<Self> {
        let door = Door::host(secret, &[], HOST_ID).ok_or(std::io::ErrorKind::Other)?;
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        sock.set_nonblocking(true)?;
        let addr = sock.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(late);
            serve(&sock, &stopped, plays, door)
        });
        Ok(Self { addr, stop, thread })
    }

    /// Stops the host and gives what it noted, the players that left included.
    pub fn finish(self) -> Vec<Guest> {
        self.stop.store(true, Ordering::Release);
        self.thread
            .join()
            .expect("the simulated host stopped on an error")
    }
}

fn serve(sock: &UdpSocket, stop: &AtomicBool, plays: Plays, mut door: Door) -> Vec<Guest> {
    let start = Instant::now();
    let mut guests: Vec<Guest> = Vec::new();
    let mut gone: Vec<Guest> = Vec::new();
    let mut seq = 0u16;
    let mut next_state = start;
    let mut race_at: Option<Instant> = None;
    let mut met: Option<Instant> = None;
    let (mut visiting, mut health) = (None, 100u8);
    let mut races = 0;
    let mut buf = [0u8; MAX_UDP_PAYLOAD + 64];
    while !stop.load(Ordering::Acquire) {
        let now = Instant::now();
        let t = now.duration_since(start).as_secs_f32();
        let ms = now.duration_since(start).as_millis() as u64 + 1_000;
        // Strolls along X.
        let strolls = [100.0 + 0.5 * t, 200.0, 10.0];
        if met.is_none() && guests.iter().any(|g| g.states > 0) {
            met = Some(now);
        }
        let since = met.map(|at| now.duration_since(at));
        if plays == Plays::Visits && visiting.is_none() && since.is_some_and(|s| s > VISITS_AFTER) {
            visiting = guests.first().and_then(|g| g.last_pos).map(|[x, y, z]| [x + 2.0, y, z]);
        }
        let mut pos = visiting.unwrap_or(strolls);
        let mut in_car = plays == Plays::Car && since.is_none_or(|s| s < IN_CAR);
        let mut vel = [0.5, 0.0, 0.0];
        if plays == Plays::Rides {
            let (x, speed, sits) = rides(since.map_or(0.0, |s| s.as_secs_f32()));
            (pos, vel, in_car) = ([100.0 + x, 200.0, 10.0], [speed, 0.0, 0.0], sits);
        }
        let mut answer_now = false;
        for _ in 0..256 {
            // A player that closed its port makes Windows fail a receive: go on with the others.
            let (n, src) = match sock.recv_from(&mut buf) {
                Ok(got) => got,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => continue,
            };
            let bytes = &buf[..n];
            // As the game's direct host: nobody is heard, or sent anything, who has not shown the
            // invitation.
            let way = Way::Straight(src);
            if leonida_invite::is_ours(bytes) {
                door.hear(way, false, bytes, ms);
                continue;
            }
            if door.at(src).is_none() {
                if let Some(MycpPacket::State(s)) = MycpPacket::decode(bytes) {
                    door.stranger(way, s.peer_id, ms);
                }
                continue;
            }
            let Some(opened) = door.opens(way, bytes, ms) else { continue };
            let bytes = opened.as_slice();
            if let Some(RelayMessage::Ping { nonce, client_ms }) = RelayMessage::decode(bytes) {
                send(sock, &door, src, &RelayMessage::Pong { nonce, client_ms }.encode());
                if let Some(g) = guests.iter_mut().find(|g| g.addr == src) {
                    g.pings += 1;
                }
                continue;
            }
            let Some(packet) = MycpPacket::decode(bytes) else {
                continue;
            };
            match packet {
                MycpPacket::State(s) if s.peer_id == 0 || s.peer_id == HOST_ID => {}
                MycpPacket::State(s) if s.kind == PKT_BYE => {
                    if let Some(i) = guests.iter().position(|g| g.id == s.peer_id) {
                        let mut g = guests.remove(i);
                        g.said_bye = true;
                        gone.push(g);
                    }
                }
                MycpPacket::State(s) => {
                    if s.kind == PKT_STATE {
                        pass_on(sock, &door, &guests, s.peer_id, &s.encode());
                    }
                    if !guests.iter().any(|g| g.id == s.peer_id) {
                        // One player for one address: a new id from the same one replaces it.
                        guests.retain(|g| g.addr != src);
                        if guests.len() < MAX_GUESTS {
                            guests.push(new_guest(&s, src, now));
                            answer_now = true;
                        }
                    }
                    if let Some(g) = guests.iter_mut().find(|g| g.id == s.peer_id) {
                        g.last_rx = now;
                        g.addr = src;
                        if s.kind == PKT_HELLO {
                            g.hellos += 1;
                            answer_now = true;
                        } else {
                            note_state(g, &s, pos, now);
                        }
                    }
                }
                MycpPacket::Event(e) => {
                    pass_on(sock, &door, &guests, e.peer_id, bytes);
                    if let CoopEventKind::DamageHit { target_peer_id: HOST_ID, damage, .. } = e.kind {
                        health = health.saturating_sub(damage as u8);
                    }
                    if let CoopEventKind::VehDamage { net_ent_id: 0, damage_flags, .. } = e.kind
                        && let Some(g) = guests.iter_mut().find(|g| g.id == e.peer_id)
                    {
                        g.harms.push(damage_flags);
                    }
                    if let CoopEventKind::Gunshot {
                        target,
                        weapon_hash,
                        ..
                    } = e.kind
                        && let Some(g) = guests.iter_mut().find(|g| g.id == e.peer_id)
                        && weapon_hash != 0
                        && target[2] > pos[2] + 5.0
                    {
                        g.shots += 1;
                    }
                }
                MycpPacket::StateBag(b) => {
                    pass_on(sock, &door, &guests, b.peer_id, bytes);
                    if let Some(g) = guests.iter_mut().find(|g| g.id == b.peer_id) {
                        g.outfits.push((b.bag_seq, b.flags & BAG_FLAG_RETRANSMIT != 0, b.bag));
                    }
                }
                MycpPacket::Chat(c) => {
                    pass_on(sock, &door, &guests, c.sender_peer_id, bytes);
                    if let Some(g) = guests.iter_mut().find(|g| g.id == c.sender_peer_id) {
                        g.chats.push(c.text);
                    }
                }
                MycpPacket::PartySync(p) => {
                    pass_on(sock, &door, &guests, p.peer_id, bytes);
                    if let PartySyncMsg::RaceProgress {
                        race_id: 1,
                        dist_to_finish_m,
                        finished,
                        elapsed_ms,
                    } = p.msg
                        && let Some(g) = guests.iter_mut().find(|g| g.id == p.peer_id)
                    {
                        g.race.push((dist_to_finish_m, finished, elapsed_ms));
                    }
                }
                MycpPacket::Looks(p) => {
                    pass_on(sock, &door, &guests, p.peer_id, bytes);
                    if let Some(g) = guests.iter_mut().find(|g| g.id == p.peer_id)
                        && g.air.last().copied().unwrap_or(0) != p.air()
                    {
                        g.air.push(p.air());
                    }
                }
                MycpPacket::Lives(p) => {
                    pass_on(sock, &door, &guests, p.peer_id, bytes);
                    if let Some(g) = guests.iter_mut().find(|g| g.id == p.peer_id) {
                        g.engines.push(p.lives.engine);
                    }
                }
                MycpPacket::Doors(p) => {
                    pass_on(sock, &door, &guests, p.peer_id, bytes);
                    if let Some(g) = guests.iter_mut().find(|g| g.id == p.peer_id) {
                        g.doors.extend(p.doors.iter().map(|d| (d.key, d.open, p.still)));
                    }
                }
                MycpPacket::Share(p) => {
                    pass_on(sock, &door, &guests, p.peer_id, bytes);
                    if let Some(g) = guests.iter_mut().find(|g| g.id == p.peer_id && g.addr == src) {
                        g.shared += 1;
                        if let Some(answer) = note_share(g, &p) {
                            send(sock, &door, src, &answer.encode());
                        }
                    }
                }
                _ => {}
            }
        }
        door.step(ms);
        for (way, bytes) in door.take_out() {
            if let Way::Straight(to) = way {
                let _ = sock.send_to(&bytes, to);
            }
        }
        // The start is said twice, the second time with what is left of the countdown.
        if plays == Plays::Race && races < 2 && guests.iter().any(|g| g.states > 0) {
            let since = now.duration_since(*race_at.get_or_insert(now)).as_millis();
            if since >= 1_000 + 500 * races {
                let msg = PartySyncMsg::RaceControl {
                    phase: RACE_PHASE_COUNTDOWN,
                    start_pos: pos,
                    // (A point placed on the map has no height.)
                    finish_pos: [100.0, 200.0 + RACE_LENGTH, 0.0],
                    countdown_ms: 3_000 - 500 * races as u16,
                    race_id: 1,
                };
                races += 1;
                let said = PartySyncPacket { peer_id: HOST_ID, seq: races as u16, flags: 0, msg };
                pass_on(sock, &door, &guests, HOST_ID, &said.encode());
            }
        }
        while let Some(i) = guests
            .iter()
            .position(|g| now.duration_since(g.last_rx) > SILENCE)
        {
            let mut g = guests.remove(i);
            g.timed_out = true;
            gone.push(g);
        }
        if answer_now || now >= next_state {
            next_state = now + Duration::from_millis(33);
            seq = seq.wrapping_add(1);
            if plays == Plays::Car && seq.is_multiple_of(30) {
                let car = Thing { id: 1, model: HOST_CAR, pos, ..Thing::default() };
                let msg = ShareMsg::Things { kind: ThingKind::Vehicle, things: vec![car] };
                pass_on(sock, &door, &guests, HOST_ID, &SharePacket { peer_id: HOST_ID, seq, msg }.encode());
            }
            if plays == Plays::Door && seq.is_multiple_of(30) && since.is_some_and(|s| s < DOOR_SAID_FOR) {
                let doors = vec![DoorSaid { key: HOSTS_DOOR, open: 0.8 }];
                let said = DoorsPacket { peer_id: HOST_ID, seq, still: true, doors };
                pass_on(sock, &door, &guests, HOST_ID, &said.encode());
            }
            if seq % 30 == 1 {
                let bag = clothes(since.is_some_and(|s| s > CHANGES_AFTER));
                let said = StateBagPacket { peer_id: HOST_ID, bag_seq: seq, flags: BAG_FLAG_FULL_SNAPSHOT, bag };
                pass_on(sock, &door, &guests, HOST_ID, &said.encode());
            }
            let state = CoopStatePacket {
                veh_model: if in_car { HOST_CAR } else { 0 },
                seat_idx: if in_car { 0 } else { -1 },
                veh_pos: pos,
                // (A car that drives looks where it goes.)
                veh_heading_deg: if plays == Plays::Rides { -90.0 } else { 90.0 },
                health_pct: health,
                flags: FLAG_IS_HOST | FLAG_WORLD_POLICY_AUTH | if in_car { FLAG_IN_VEHICLE } else { 0 },
                peer_id: HOST_ID,
                name: "Hote".to_owned(),
                ped_model: crate::player::PROTAGONISTS[0],
                pos,
                vel,
                tx_stamp_ms: (t * 1000.0) as u32,
                seq,
                ..CoopStatePacket::default()
            };
            pass_on(sock, &door, &guests, HOST_ID, &state.encode());
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    gone.append(&mut guests);
    gone
}

/// Sends a packet to every player but the one it comes from.
fn pass_on(sock: &UdpSocket, door: &Door, guests: &[Guest], from: u32, bytes: &[u8]) {
    for g in guests.iter().filter(|g| g.id != from) {
        send(sock, door, g.addr, bytes);
    }
}

/// To a player who is in, sealed; to nobody else.
fn send(sock: &UdpSocket, door: &Door, to: SocketAddr, bytes: &[u8]) {
    if let Some(sealed) = door.at(to).and_then(|id| door.seals(id, bytes)) {
        let _ = sock.send_to(&sealed, to);
    }
}

fn new_guest(s: &CoopStatePacket, addr: SocketAddr, now: Instant) -> Guest {
    Guest {
        name: s.name.clone(),
        addr,
        id: s.peer_id,
        last_rx: now,
        last_seq: None,
        first_state: None,
        last_state: None,
        hellos: 0,
        pings: 0,
        states: 0,
        lost: 0,
        walking: 0,
        running: 0,
        driving: 0,
        aiming: 0,
        empty_handed: 0,
        trigger: 0,
        jumping: 0,
        tumbling: 0,
        climbing: 0,
        falling: 0,
        air: Vec::new(),
        shots: 0,
        cars: Vec::new(),
        weapons: Vec::new(),
        models: Vec::new(),
        chats: Vec::new(),
        race: Vec::new(),
        things: Vec::new(),
        offers: Vec::new(),
        shared: 0,
        seats: Vec::new(),
        odd_rides: 0,
        ride_off: 0.0,
        outfits: Vec::new(),
        near: f32::MAX,
        far: 0.0,
        high: 0.0,
        top_speed: 0.0,
        biggest_step: 0.0,
        longest_wait: 0.0,
        doors: Vec::new(),
        boot_open: 0,
        engines: Vec::new(),
        harms: Vec::new(),
        last_pos: None,
        said_bye: false,
        timed_out: false,
    }
}

/// Notes what a player shares. A gift is taken the second time it is held out, money never.
fn note_share(g: &mut Guest, p: &SharePacket) -> Option<SharePacket> {
    match &p.msg {
        ShareMsg::Things { kind, things } => {
            let last = g.things.iter().rev().find(|t| t.0 == *kind).map_or(0, |t| t.1);
            if things.len() != last {
                g.things.push((*kind, things.len()));
            }
            None
        }
        ShareMsg::Offer { to: HOST_ID, id, offer } => {
            g.offers.push(*offer);
            let reply = if offer.kind == OfferKind::Money { Reply::No } else { Reply::Yes };
            let again = g.offers.iter().filter(|o| *o == offer).count() == 2;
            let msg = ShareMsg::Answer { to: g.id, id: *id, reply };
            again.then_some(SharePacket { peer_id: HOST_ID, seq: *id, msg })
        }
        _ => None,
    }
}

fn note_state(g: &mut Guest, s: &CoopStatePacket, host: [f32; 3], now: Instant) {
    if let Some(prev) = g.last_seq {
        match s.seq.wrapping_sub(prev) {
            0 | 32_768.. => return,
            ahead => g.lost += u32::from(ahead) - 1,
        }
    }
    g.last_seq = Some(s.seq);
    g.first_state.get_or_insert(now);
    if let Some(last) = g.last_state.replace(now) {
        g.longest_wait = g.longest_wait.max(now.duration_since(last).as_secs_f32());
    }
    g.states += 1;
    let is = |flag: u16| u32::from(s.action_flags & flag != 0);
    g.walking += is(ACT_WALK);
    g.running += is(ACT_RUN);
    g.aiming += is(ACT_AIM);
    g.trigger += is(ACT_FIRE);
    g.jumping += is(ACT_JUMP);
    g.tumbling += is(ACT_RAGDOLL);
    g.climbing += u32::from(s.ext_action_flags & EXT_ACT_CLIMB != 0);
    g.falling += u32::from(s.vel[2] < -5.0);
    if s.flags & FLAG_IN_VEHICLE != 0 && s.seat_idx == 0 {
        g.driving += 1;
        g.boot_open += u32::from(s.door_mask == DOOR_BIT_TRUNK);
        note(&mut g.cars, s.veh_model);
    }
    if g.seats.last() != Some(&s.seat_idx) {
        g.seats.push(s.seat_idx);
    }
    if s.seat_idx > 0 {
        let whole = s.flags & (FLAG_IN_VEHICLE | FLAG_PASSENGER) == FLAG_IN_VEHICLE | FLAG_PASSENGER
            && s.action_flags == ACT_IN_VEH | ACT_PASSENGER
            && s.ride_host_peer_id == HOST_ID
            && s.veh_model == HOST_CAR;
        g.odd_rides += u32::from(!whole);
        g.ride_off = g.ride_off.max(vec3_dist(s.veh_pos, host));
    }
    if s.weapon_hash != 0 {
        note(&mut g.weapons, s.weapon_hash);
    } else {
        g.empty_handed += 1;
    }
    note(&mut g.models, s.ped_model);
    let away = (s.pos[0] - host[0]).hypot(s.pos[1] - host[1]);
    g.near = g.near.min(away);
    g.far = g.far.max(away);
    g.high = g.high.max(s.pos[2] - host[2]);
    g.top_speed = g.top_speed.max(vec3_len(s.vel));
    if let Some(was) = g.last_pos {
        g.biggest_step = g.biggest_step.max(vec3_dist(was, s.pos));
    }
    g.last_pos = Some(s.pos);
}

fn note<T: PartialEq>(seen: &mut Vec<T>, value: T) {
    if !seen.contains(&value) {
        seen.push(value);
    }
}
