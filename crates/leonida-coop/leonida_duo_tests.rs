// Two engines face to face, without the game: each in a process of its own, as each is made to be alone in its process,
// with the network between them and both clocks by hand (`clock.rs`). Included into `coop.rs`. Written for Leonida.
//
// What one player does is known at every millisecond, so what the other's PC shows of it is compared with the truth:
// how many metres off it is at that moment, how late it is, how often it jumps, how long an action takes to be seen.
//
//     cargo test -p leonida-coop --lib -- --ignored --nocapture duo_the_table
//
// (`MANDY_DUO_ALL=1` for every frame rate on every network.)
//
// The vehicle drawn is the one the game would have: a body that goes where the engine's correction of it sends it
// (`hook.rs`), without the title's own physics. A character's walk is the title's, so it is taken where it is wanted.

use super::*;
use std::process::{Child, Command, Stdio};

/// Set for the process that is one of the engines: where its orders come from.
const ORDERS: &str = "MANDY_DUO_ORDERS";
const CAR: u64 = 0x7237_3068_D9E0_599E;
/// No player drives one of these.
const STREET_CAR: u64 = CAR ^ 0x51;
const GUN: u32 = 0x6370_1876;
const FIST: u32 = 0xA271_9263;
/// The place in memory of the one vehicle the engines claim, the same in each.
const ONE_CAR: u64 = 0x5_0000;

struct Say(Vec<u8>);

impl Say {
    fn n(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn f(&mut self, v: &[f32]) -> &mut Self {
        v.iter()
            .for_each(|c| self.0.extend_from_slice(&c.to_le_bytes()));
        self
    }

    fn b(&mut self, v: &[u8]) -> &mut Self {
        self.n(v.len() as u64).0.extend_from_slice(v);
        self
    }

    fn send(&self, to: &mut TcpStream) -> std::io::Result<()> {
        to.write_all(&[&(self.0.len() as u32).to_le_bytes(), self.0.as_slice()].concat())
    }
}

struct Hear(Vec<u8>, usize);

impl Hear {
    fn from(to: &mut TcpStream) -> std::io::Result<Self> {
        let mut long = [0; 4];
        to.read_exact(&mut long)?;
        let mut all = vec![0; u32::from_le_bytes(long) as usize];
        to.read_exact(&mut all)?;
        Ok(Self(all, 0))
    }

    fn take(&mut self, n: usize) -> &[u8] {
        self.1 += n;
        &self.0[self.1 - n..self.1]
    }

    fn n(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }

    fn f(&mut self) -> f32 {
        f32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    fn v(&mut self) -> [f32; 3] {
        std::array::from_fn(|_| self.f())
    }

    fn b(&mut self) -> Vec<u8> {
        let n = self.n() as usize;
        self.take(n).to_vec()
    }

    fn s(&mut self) -> String {
        String::from_utf8(self.b()).unwrap()
    }

    fn is_over(&self) -> bool {
        self.1 >= self.0.len()
    }
}

// ------------------------------------------------------------------------------------------------ one of the engines

/// Another player's vehicle as the game would have it.
struct Body {
    id: u32,
    pos: [f32; 3],
    vel: [f32; 3],
    /// Its heading and how fast it turns, in degrees.
    yaw: f32,
    turns: f32,
    placed: u64,
}

/// What `move_coop_vehicle_with_correction` (`hook.rs`) does with a vehicle, on a point.
fn correct(b: &mut Body, to: &EvaluatedPose, turns: f32, dt: f32, tick: u64) {
    let goes = crate::hook::leonida_turn_of((b.yaw, b.turns), (to.yaw_deg, turns), dt);
    let off = dist3(b.pos, to.pos);
    let speed = dist3(to.vel, [0.0; 3]);
    let since = tick.saturating_sub(b.placed);
    let max = SPRING_CONVERGE_MAX_DRIFT_M;
    match SnapshotJitterBuffer::<8>::compute_spring_correction_ex(b.pos, b.vel, to, dt, max, speed)
    {
        CorrectionMode::VelocityBlend(v) => {
            if v.iter().map(|c| c * c).sum::<f32>() > 0.12 {
                if crate::hook::should_hard_snap_veh_with_pd_ang_vel_ex(
                    off * off,
                    goes.off_rad,
                    since,
                    speed,
                    false,
                ) {
                    (b.pos, b.vel, b.placed) = (to.pos, to.vel, tick);
                    (b.yaw, b.turns) = (to.yaw_deg, 0.0);
                } else {
                    (b.vel, b.turns) = (v, goes.deg_s);
                }
            } else {
                if off * off > 0.1225 {
                    b.pos = spring_converge_pos(b.pos, to.pos, to.vel, dt, max);
                    // (`move_coop_entity_smooth_3d` turns it as well.)
                    b.yaw += shortest_angle_delta_deg(b.yaw, to.yaw_deg) * (1.0 - (-10.0 * dt).exp());
                }
                b.vel = [0.0; 3];
                b.turns = goes.at_a_stand_deg_s.unwrap_or(b.turns * 0.85);
            }
        }
        CorrectionMode::SmoothLerp(_) => {
            if crate::hook::should_apply_smooth_lerp_pose_snap(off * off, since) {
                (b.pos, b.vel, b.placed) = (to.pos, to.vel, tick);
            } else {
                b.vel = std::array::from_fn(|i| to.vel[i] + (to.pos[i] - b.pos[i]) * 3.5);
                b.turns = goes.deg_s;
            }
        }
        CorrectionMode::HardSnap(p) => (b.pos, b.vel, b.placed) = (p, to.vel, tick),
    }
}

// A game's part with its vehicles, as far as the session is told of it. It is no more than what `hook.rs` does in this order:
// make, find by number, take over one of the same model nearby (`select_adoptable_coop_vehicle_within`), give up one that
// `coop.rs` asks away, and leave out of the host's streets every one `active_peer_vehicle_exclusions` names. The title's
// own cars, seats, walking in and out and physics are not here.

/// What [`Me::game`] asks of an engine: to keep cars.
const PLAYS: u8 = 1;
/// (The host.) Another thread has the session while the cars of its streets are picked.
const BUSY: u8 = 2;
/// This player gets into a car of their own that no game has yet.
const BRINGS: u8 = 4;
/// The number under which the host's streets would tell of a player's car, which they never are to; and the one of the
/// traffic.
const LISTED_OWN: u32 = 7;
const TRAFFIC: u32 = 8;

/// A vehicle there is in this game. A player's is of the model [`CAR`], the traffic of [`STREET_CAR`].
struct GameCar {
    ptr: u64,
    model: u64,
    pos: [f32; 3],
    /// Made here for another player.
    made: bool,
}

#[derive(Default)]
struct Game {
    cars: Vec<GameCar>,
    /// The one this player sits at the wheel of, and the last one they did.
    sits: Option<u64>,
    sat: Option<u64>,
    next: u64,
    named_ms: u64,
    busy_ms: u64,
}

impl Game {
    fn add(&mut self, model: u64, pos: [f32; 3], made: bool) -> u64 {
        self.next += 1;
        let ptr = 0x10_0000 + self.next * 0x1000;
        self.cars.push(GameCar { ptr, model, pos, made });
        ptr
    }

    /// Before the update: the player gets in or out, as the game does with its own.
    fn before(&mut self, me: &LocalPlayerSnapshot, order: u8, host: bool) {
        if host && self.cars.iter().all(|c| c.model != STREET_CAR) {
            self.add(STREET_CAR, [120.0, 300.0, 18.0], false);
        }
        if !me.in_vehicle {
            if let Some(ptr) = self.sits.take() {
                release_local_vehicle_ownership(ptr);
            }
            return;
        }
        if self.sits.is_none() {
            let there = self.cars.iter().filter(|c| c.model == CAR && dist3(c.pos, me.pos) <= 5.0);
            let there = there.min_by(|a, b| dist3(a.pos, me.pos).total_cmp(&dist3(b.pos, me.pos))).map(|c| c.ptr);
            let ptr = there.or_else(|| (order & BRINGS != 0).then(|| self.add(CAR, me.pos, false)));
            self.sits = Some(ptr.expect("there is a car to get into"));
        }
        let ptr = self.sits.unwrap();
        self.sat = Some(ptr);
        if let Some(c) = self.cars.iter_mut().find(|c| c.ptr == ptr) {
            c.pos = me.pos;
        }
        claim_local_vehicle_ownership(ptr, 1);
    }

    /// The vehicle for a player who drives and has none here: by its number, one taken over, or one made.
    fn vehicle_for(&mut self, p: &RemotePeerRenderState, did: &CoopTickActions) -> u64 {
        let others = did.peers.iter().filter(|o| o.peer_id != p.peer_id).map(|o| o.spawned_veh_ptr);
        let driven: Vec<u64> = others.chain(self.sits).filter(|v| *v != 0).collect();
        let by_number = if p.veh_net_id != 0 { resolve_veh_ptr_by_net_id(p.veh_net_id) } else { 0 };
        if self.cars.iter().any(|c| c.ptr == by_number && c.model == p.veh_model) && !driven.contains(&by_number) {
            return by_number;
        }
        let seen = |c: &GameCar| (c.ptr, c.model, dist3(c.pos, p.interp_veh_pos), false);
        let known = [p.parked_veh_ptr, self.sat.unwrap_or(0)];
        let known: Vec<_> = self.cars.iter().filter(|c| known.contains(&c.ptr)).map(seen).collect();
        let near: Vec<_> = self.cars.iter().map(seen).collect();
        let adopt = crate::hook::select_adoptable_coop_vehicle_within;
        adopt(&known, p.veh_model, &driven, 28.0)
            .or_else(|| adopt(&near, p.veh_model, &driven, 8.0))
            .unwrap_or_else(|| self.add(p.veh_model, p.interp_veh_pos, true))
    }

    /// After the update: the others' characters and vehicles, and what the host tells of its streets. How many of the
    /// players' cars it told of.
    fn after(&mut self, me: &LocalPlayerSnapshot, did: &CoopTickActions, order: u8, host: bool, ms: u64) -> u64 {
        for &ptr in &did.despawn_entities {
            if self.sits != Some(ptr) && self.cars.iter().any(|c| c.ptr == ptr) {
                self.cars.retain(|c| c.ptr != ptr);
                leonida_vehicles_are_gone(&[ptr]);
            }
        }
        for p in &did.peers {
            if !p.has_valid_pose {
                continue;
            }
            let far = dist3(me.pos, if p.in_vehicle { p.interp_veh_pos } else { p.interp_pos });
            let (ped, mut veh) = (p.spawned_ped_ptr, p.spawned_veh_ptr);
            if far > PEER_DESPAWN_BUBBLE_RADIUS_M {
                if ped != 0 || veh != 0 {
                    // (The one they drive goes with them; a parked one stays.)
                    self.cars.retain(|c| !(c.made && c.ptr == veh));
                    clear_peer_entity_ptrs_for_streaming(p.peer_id);
                }
                continue;
            }
            if ped == 0 && veh == 0 && far > PEER_SPAWN_BUBBLE_RADIUS_M {
                continue;
            }
            if p.in_vehicle && veh == 0 && p.seat_idx <= 0 && p.ride_host_peer_id == 0 && p.veh_model != 0 {
                veh = self.vehicle_for(p, did);
            }
            if veh != 0 {
                if p.veh_net_id != 0 && resolve_veh_ptr_by_net_id(p.veh_net_id) != veh {
                    bind_local_veh_net_id(p.veh_net_id, veh);
                }
                if let Some(c) = self.cars.iter_mut().find(|c| c.ptr == veh && p.in_vehicle) {
                    c.pos = p.interp_veh_pos;
                }
            }
            let model = if veh == 0 { 0 } else if p.veh_model != 0 { p.veh_model } else { p.spawned_veh_model };
            set_peer_synced_state(p.peer_id, 0x9_0000 + u64::from(p.peer_id) * 0x100, veh, model, 0);
        }
        if !host {
            return 0;
        }
        // One update in a quarter of a second finds the session with another thread.
        let busy = order & BUSY != 0 && ms.saturating_sub(self.busy_ms) >= 250;
        let kept = if busy {
            self.busy_ms = ms;
            while_held(active_peer_vehicle_exclusions)
        } else {
            active_peer_vehicle_exclusions()
        };
        let listed: Vec<WorldSyncEntity> = self
            .cars
            .iter()
            .filter(|c| self.sits != Some(c.ptr) && !kept.iter().any(|k| k.0 == c.ptr))
            .map(|c| WorldSyncEntity {
                net_id: if c.model == CAR { LISTED_OWN } else { TRAFFIC },
                is_veh: true,
                model_hash: c.model,
                pos: c.pos,
                vel: [0.0; 3],
                heading_deg: 0.0,
                flags: 0,
            })
            .collect();
        let named = (ms.saturating_sub(self.named_ms) >= 1_000)
            .then(|| (listed.iter().map(|c| c.net_id).collect(), Vec::new(), true));
        self.named_ms = if named.is_some() { ms } else { self.named_ms };
        let players = listed.iter().filter(|c| c.model_hash == CAR).count() as u64;
        let news = StreetNews { cars: listed, named, reach: [500.0; 4], ..StreetNews::default() };
        for p in &did.peers {
            leonida_tell_streets(p.peer_id, &news);
        }
        players
    }

    /// How many of the players' cars there are in this game.
    fn players_cars(&self) -> u64 {
        self.cars.iter().filter(|c| c.model == CAR).count() as u64
    }
}

/// `ask`ed while another thread has the session.
fn while_held<T>(ask: impl FnOnce() -> T) -> T {
    let (held, is_held) = std::sync::mpsc::channel();
    let (done, is_done) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|on| {
        on.spawn(move || {
            let _session = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
            let _ = held.send(());
            // (Until asked and answered: the other end is dropped then.)
            let end = is_done.recv_timeout(Duration::from_secs(5));
            assert_eq!(end, Err(std::sync::mpsc::RecvTimeoutError::Disconnected), "the session was held until the answer");
        });
        is_held.recv_timeout(Duration::from_secs(5)).expect("the other thread has the session");
        let told = ask();
        drop(done);
        told
    })
}

/// The session of this process, opened or joined; its invitation and the player's number.
fn begin(host: bool, invite: &str) -> (String, u32) {
    crate::clock::by_hand::carry();
    set_friendly_fire(true);
    let whole = if host {
        let (_, port) = host_lobby_ephemeral("Host").expect("host");
        format!(
            "127.0.0.1:{port}#{}",
            held(&INVITATION).clone().unwrap().text()
        )
    } else {
        let (at, secret) = invite.split_once('#').unwrap();
        leonida_carry(Secret::parse(secret));
        join_lobby(at, "Guest").expect("join");
        invite.to_owned()
    };
    let mut rt = COOP_RUNTIME.lock().unwrap();
    rt.receiver = Some(crate::receive::Receiver::by_hand());
    (whole, rt.local_peer_id)
}

/// One of the two engines, on the orders of the test.
#[test]
#[ignore = "started by the tests of two engines"]
fn duo_engine() {
    let Ok(at) = std::env::var(ORDERS) else {
        return;
    };
    let mut to = TcpStream::connect(at).unwrap();
    to.set_nodelay(true).unwrap();
    DOORS.store(true, Ordering::Relaxed);
    let mut bodies: Vec<Body> = Vec::new();
    let mut streets: Vec<(u32, StreetWay, WorldSyncJitterSlot, Option<Body>)> = Vec::new();
    let (mut tick, mut last_ms, mut looked_ms, mut told_ms, mut named_ms) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut claimed: Option<u64> = None;
    let mut two_cars = 0u8;
    let (mut game, mut hosts) = (Game::default(), false);
    while let Ok(mut m) = Hear::from(&mut to) {
        let mut say = Say(Vec::new());
        let ms = m.n();
        crate::clock::by_hand::set(ms);
        let what = m.n();
        if what < 2 {
            hosts = what == 0;
            let (whole, id) = begin(what == 0, &m.s());
            say.b(whole.as_bytes()).n(u64::from(id));
            say.send(&mut to).unwrap();
            continue;
        }
        let came: Vec<(SocketAddr, u64, Vec<u8>)> = (0..m.n())
            .map(|_| (m.s().parse().unwrap(), m.n(), m.b()))
            .collect();
        for (from, at, bytes) in came {
            // (The session counts from its own start.)
            let at = coop_now_ms() - (ms - at);
            let rt = COOP_RUNTIME.lock().unwrap();
            rt.receiver.as_ref().unwrap().give(from, at, &bytes);
        }
        if what == 3 {
            // No update of the game: only the thread beside it runs.
            watch_for_a_halt();
            let sent = crate::clock::by_hand::take();
            say.n(sent.len() as u64);
            for (dst, bytes) in &sent {
                say.b(dst.to_string().as_bytes()).b(bytes);
            }
            say.send(&mut to).unwrap();
            continue;
        }
        let dt = (ms - last_ms).min(1_000) as f32 / 1000.0;
        (tick, last_ms) = (tick + 1, ms);
        for b in &mut bodies {
            b.pos = std::array::from_fn(|i| b.pos[i] + b.vel[i] * dt);
            b.yaw += b.turns * dt;
        }
        let drawn: Vec<_> = bodies.iter().map(|b| (b.id, b.pos, b.yaw)).collect();
        let mut me = LocalPlayerSnapshot {
            in_vehicle: m.n() != 0,
            ..Default::default()
        };
        me.seat_idx = m.n() as i64 as i8;
        me.ride_host_peer_id = m.n() as u32;
        (me.pos, me.vel, me.heading_deg) = (m.v(), m.v(), m.f());
        me.weapon_hash = m.n() as u32;
        me.action_flags = m.n() as u16;
        let yaw_rate = m.f();
        me.ped_model = 0x6b13_b6b4_3f95_9856;
        if me.in_vehicle {
            (me.veh_model, me.veh_pos, me.veh_heading_deg) = (CAR, me.pos, me.heading_deg);
            me.veh_yaw_rate_deg_s = yaw_rate;
        }
        for _ in 0..m.n() {
            let (from, at) = (m.v(), m.v());
            report_local_gunshot(from, at, GUN, 25.0);
        }
        for _ in 0..m.n() {
            let (who, damage) = (m.n() as u32, m.f());
            send_damage_hit(who, damage, GUN, 0, false);
        }
        let cars: Vec<_> = (0..m.n())
            .map(|_| WorldSyncEntity {
                net_id: m.n() as u32,
                is_veh: true,
                model_hash: STREET_CAR,
                pos: m.v(),
                vel: m.v(),
                heading_deg: m.f(),
                flags: WORLD_ENT_FLAG_HAS_DRIVER,
            })
            .collect();
        let doors: Vec<Here> = (0..m.n())
            .map(|_| Here {
                key: m.n(),
                pos: m.v(),
                open: m.f(),
            })
            .collect();
        let at_it = m.n();
        let (wheel, insists) = (at_it & 1 != 0, at_it & 2 != 0);
        let two = (at_it >> 2) as u8;
        if two == 2 && two_cars != 2 {
            leonida_vehicles_are_gone(&[ONE_CAR]);
        }
        two_cars = two;
        // As the game does with the vehicle its player drives; an earlier version asks nobody first.
        if wheel && (insists || leonida_wheel_is_anothers(ONE_CAR).is_none()) {
            if claimed.is_none_or(|at| tick - at >= 60) {
                claimed = Some(tick);
                claim_local_vehicle_ownership(ONE_CAR, 1);
            }
        } else if claimed.take().is_some() {
            release_local_vehicle_ownership(ONE_CAR);
        }
        for _ in 0..m.n() {
            let (at, tag) = (m.v(), m.n() as i32);
            leonida_blast_is_mine(at);
            report_local_explosion(at, tag, 1.0);
        }
        let fire = |m: &mut Hear| Fire { id: m.n() as u16, pos: m.v(), size: 10 };
        leonida_say_fires((0..m.n()).map(|_| fire(&mut m)).collect());
        let thrown = |m: &mut Hear| Thrown { id: 1, flags: m.n() as u8, model: 0xB0, pos: m.v(), vel: m.v(), ..Thrown::default() };
        leonida_say_thrown((0..m.n()).map(|_| thrown(&mut m)).collect());
        // What the title says itself of its time and of how fast the vehicle turns.
        crate::coop::leonida_title_clock_is(m.n() as u32);
        let title_turns = Some(m.f()).filter(|t| t.is_finite());
        if me.in_vehicle {
            me.veh_yaw_rate_deg_s = crate::hook::leonida_own_turning(title_turns, yaw_rate);
        }
        leonida_say_alight(m.n() != 0);
        let cloud = |m: &mut Hear| Cloud { id: m.n() as u16, kind: 14, pos: m.v(), left_s: m.f() };
        leonida_say_clouds((0..m.n()).map(|_| cloud(&mut m)).collect());
        leonida_say_who_burns_there((0..m.n()).map(|_| m.n() as u32).collect());
        leonida_say_lives(three_lives(m.n()));
        let order = if m.is_over() { 0 } else { m.n() as u8 };
        if order & PLAYS != 0 {
            game.before(&me, order, hosts);
        }
        let began = std::time::Instant::now();
        // As often as the title's are read (`leonida_doors_title.rs`).
        if ms - looked_ms >= 66 {
            looked_ms = ms;
            leonida_doors_seen(&doors, me.pos);
        }
        let did = tick_network_and_peers(&me);
        let mut moves = Vec::new();
        leonida_doors_moves(me.pos, 2.0, |door| moves.push(door));
        let took = began.elapsed().as_nanos() as u64;
        for claim in &did.incoming_veh_ownership {
            if two_cars == 0 && order == 0 {
                bind_local_veh_net_id(claim.veh_net_id, ONE_CAR);
            }
        }
        // (`MANDY_DUO_EVERY`: as often as a host tells one guest of what is near, in ms, and not as an older game.)
        let every = std::env::var("MANDY_DUO_EVERY").ok().and_then(|v| v.parse::<u64>().ok());
        if let Some(every) = every.filter(|_| !cars.is_empty()) {
            if is_due(ms - told_ms, every, 0.02) {
                told_ms = ms;
                // (And once a second which there are, by number.)
                let named = (ms - named_ms >= 1_000).then(|| (cars.iter().map(|c| c.net_id).collect(), Vec::new(), true));
                named_ms = if named.is_some() { ms } else { named_ms };
                let news = StreetNews { cars: cars.clone(), named, reach: [500.0; 4], ..StreetNews::default() };
                for p in &did.peers {
                    leonida_tell_streets(p.peer_id, &news);
                }
            }
        } else if !cars.is_empty() {
            submit_host_world_sync_prioritized(me.pos, &cars, &[]);
        }
        let listed = if order & PLAYS != 0 { game.after(&me, &did, order, hosts, ms) } else { 0 };
        let now = coop_now_ms() as u32;
        for e in did.world_sync_entities.iter().flatten() {
            if streets.iter().all(|s| s.0 != e.net_id) {
                streets.push((e.net_id, StreetWay::new(), WorldSyncJitterSlot::new(), None));
            }
            let (_, way, was, _) = streets.iter_mut().find(|s| s.0 == e.net_id).unwrap();
            way.hear(now, streets_age_ms(), e.pos, e.vel, e.heading_deg);
            was.push(now, e.pos, e.vel, e.heading_deg);
        }
        let sent = crate::clock::by_hand::take();
        say.n(sent.len() as u64);
        for (dst, bytes) in &sent {
            say.b(dst.to_string().as_bytes()).b(bytes);
        }
        say.n(took).n(did.peers.len() as u64);
        let mut yaws = Vec::new();
        bodies.retain(|b| did.peers.iter().any(|p| p.peer_id == b.id && p.in_vehicle));
        for p in &did.peers {
            let shown = if p.in_vehicle {
                p.interp_veh_pos
            } else {
                p.interp_pos
            };
            let drawn = drawn
                .iter()
                .find(|d| d.0 == p.peer_id)
                .filter(|_| p.in_vehicle)
                .map_or((shown, p.interp_veh_heading_deg), |d| (d.1, d.2));
            say.n(u64::from(p.peer_id))
                .n(u64::from(p.in_vehicle))
                .n(p.seat_idx as i64 as u64);
            say.n(u64::from(p.ride_host_peer_id))
                .n(u64::from(p.weapon_hash))
                .n(u64::from(p.action_flags));
            say.f(&shown).f(&drawn.0).f(&p.vel);
            yaws.push([p.interp_veh_heading_deg, drawn.1]);
            say.n(u64::from(drawn_behind_ms(p.peer_id)));
            if let Some(to) = p.evaluated_veh_pose.filter(|_| p.in_vehicle) {
                if bodies.iter().all(|b| b.id != p.peer_id) {
                    bodies.push(Body {
                        id: p.peer_id,
                        pos: to.pos,
                        vel: to.vel,
                        yaw: to.yaw_deg,
                        turns: 0.0,
                        placed: tick,
                    });
                }
                correct(
                    bodies.iter_mut().find(|b| b.id == p.peer_id).unwrap(),
                    &to,
                    p.veh_yaw_rate_deg_s,
                    did.tick_dt_s,
                    tick,
                );
            }
        }
        say.n(did.incoming_gunshots.len() as u64);
        for s in &did.incoming_gunshots {
            say.n(u64::from(s.peer_id)).f(&s.origin).f(&s.target);
        }
        let hits: Vec<_> = did
            .events
            .iter()
            .filter_map(|e| match e.kind {
                CoopEventKind::DamageHit {
                    target_peer_id,
                    damage,
                    ..
                } => Some((e.peer_id, target_peer_id, damage)),
                _ => None,
            })
            .collect();
        say.n(hits.len() as u64);
        for (from, to, damage) in hits {
            say.n(u64::from(from)).n(u64::from(to)).f(&[damage]);
        }
        say.n(streets.len() as u64);
        for (id, way, was, body) in &mut streets {
            // What stands for it in the title, as the picture before had it go; and how it is to go until the next.
            // (`hook.rs`: along its way, or as it was driven there before.)
            if let Some(b) = body.as_mut() {
                b.pos = std::array::from_fn(|i| b.pos[i] + b.vel[i] * dt);
            }
            let to = way.look(now).unwrap();
            let mine = (me.pos, me.vel, me.in_vehicle);
            let seen = leonida_street_seen(true, *id, |at, goes, was| crate::hook::may_be_touched((at, goes), mine, was));
            let (pos, vel) = seen.filter(|_| leonida_true_paths()).map_or((to.pos, to.vel), |s| (s.pos, s.vel));
            let fresh = Body { id: *id, pos, vel, yaw: 0.0, turns: 0.0, placed: tick };
            let b = body.get_or_insert(fresh);
            let off: [f32; 3] = std::array::from_fn(|i| pos[i] - b.pos[i]);
            let (far, speed) = (dist3(pos, b.pos), dist3(vel, [0.0; 3]));
            if leonida_true_paths() {
                if seen.is_some_and(|s| s.put) || far > 4.0 + 0.33 * speed {
                    b.pos = pos;
                }
                b.vel = crate::hook::along_the_path(off, vel, did.tick_dt_s, speed > 60.0);
            } else if speed * speed > 0.12 && far <= 1.2 {
                b.vel = std::array::from_fn(|i| vel[i] + off[i] * 3.0);
            } else {
                b.pos = spring_converge_pos(b.pos, pos, vel, did.tick_dt_s, SPRING_CONVERGE_MAX_DRIFT_M);
                b.vel = vel;
            }
            say.n(u64::from(*id)).f(&b.pos).f(&was.sample_monotonic(now, 110).unwrap().pos);
        }
        let rtt = COOP_RUNTIME.lock().unwrap().last_rtt_ms;
        say.n(rtt.map_or(u64::MAX, u64::from));
        say.n(moves.len() as u64);
        for door in &moves {
            say.n(door.key).f(&[door.open, door.to]).n(u64::from(door.last));
        }
        let anothers = leonida_wheel_is_anothers(ONE_CAR).filter(|_| wheel);
        say.n(u64::from(anothers.unwrap_or(0)));
        say.n(did.incoming_explosions.len() as u64);
        for e in &did.incoming_explosions {
            say.n(u64::from(e.peer_id)).f(&e.pos).n(e.explosion_tag as u64);
        }
        let fires = leonida_fires_of_the_others();
        say.n(fires.iter().map(|f| f.1.len() as u64).sum());
        for (peer, f) in fires.iter().flat_map(|(peer, all)| all.iter().map(move |f| (*peer, *f))) {
            say.n(u64::from(peer)).n(u64::from(f.id)).f(&f.pos);
        }
        let thrown = leonida_thrown_of_the_others();
        say.n(thrown.len() as u64);
        for (peer, age, t) in &thrown {
            say.n(u64::from(*peer)).f(&crate::hook::thrown_carried_on(t, *age).0);
        }
        yaws.iter().for_each(|y| {
            say.f(y);
        });
        for p in &did.peers {
            say.n(leonida_lives_of(p.peer_id).map_or(u64::MAX, |l| one_of_three(l.all())));
        }
        let alight = leonida_others_alight();
        say.n(alight.len() as u64);
        for peer in &alight {
            say.n(u64::from(*peer));
        }
        let clouds = leonida_clouds_of_the_others();
        say.n(clouds.len() as u64);
        for (peer, age, c) in &clouds {
            say.n(u64::from(*peer)).f(&c.pos).f(&[c.left_s - *age as f32 / 1000.0]);
        }
        let streets = leonida_streets_alight();
        say.n(streets.len() as u64);
        for id in &streets {
            say.n(u64::from(*id));
        }
        let marks = [leonida_streets_are_the_hosts(), leonida_named_by_the_host(), did.world_sync_clear];
        say.n(marks.iter().rev().fold(0, |all, one| all * 2 + u64::from(*one)));
        {
            let rt = COOP_RUNTIME.lock().unwrap();
            say.n(rt.peers.len() as u64);
            for p in &rt.peers {
                say.n(u64::from(p.peer_id)).n(u64::from(p.rtt_ms)).n(u64::from(p.rx_expected.saturating_sub(p.rx_lost)));
            }
        }
        if order & PLAYS != 0 {
            say.n(game.players_cars()).n(listed);
        }
        if say.send(&mut to).is_err() {
            break;
        }
    }
    let _ = leave_lobby();
}

// ------------------------------------------------------------------------------------------------ the test's side

/// What a player's game says of them at a moment.
#[derive(Clone, Debug, Default)]
struct Me {
    pos: [f32; 3],
    vel: [f32; 3],
    yaw: f32,
    yaw_rate: f32,
    /// How fast the title says it turns, if it does, and the title's clock (0: not known).
    title_turns: Option<f32>,
    title_ms: u32,
    /// How whole their vehicle's engine, tank and body are, if its game says it.
    lives: Option<Lives>,
    in_vehicle: bool,
    seat: i8,
    rides: u32,
    weapon: u32,
    flags: u16,
    shots: Vec<([f32; 3], [f32; 3])>,
    hits: Vec<(u32, f32)>,
    /// What explodes in this game: where, and its kind.
    blasts: Vec<([f32; 3], i32)>,
    /// The fires of this player's that burn in this game: number and place.
    fires: Vec<(u16, [f32; 3])>,
    /// What this player has in the air: the packet's marks, where and how fast.
    thrown: Vec<(u8, [f32; 3], [f32; 3])>,
    /// Whether they burn.
    alight: bool,
    /// Their smoke and gas: number, place, and how long it goes on.
    clouds: Vec<(u16, [f32; 3], f32)>,
    /// What burns in the streets of this game.
    streets: Vec<u32>,
    /// The cars of this game's streets, if it is the host's: number, place, speed and heading.
    cars: Vec<Car>,
    /// The doors around them that are free.
    doors: Vec<Here>,
    /// They sit at the wheel of the one vehicle there is; and claim it whoever has it, as an earlier version does.
    wheel: bool,
    insists: bool,
    /// 1: there are two vehicles by now, and what the others claim is not the one of this game. 2: and the one of before was
    /// taken away in this game, which has another where it was.
    two_cars: u8,
    /// The engine keeps cars as a game would: [`PLAYS`], [`BUSY`], [`BRINGS`].
    game: u8,
}

/// A packet: when it came, from where.
type Came = (u64, SocketAddr, Vec<u8>);
type Car = (u32, [f32; 3], [f32; 3], f32);

#[derive(Clone, Debug, Default)]
struct SeenPeer {
    id: u32,
    in_vehicle: bool,
    seat: i8,
    rides: u32,
    weapon: u32,
    flags: u16,
    shown: [f32; 3],
    drawn: [f32; 3],
    vel: [f32; 3],
    /// The heading wanted, and the one drawn.
    yaws: [f32; 2],
    lives: Option<Lives>,
    behind_ms: u64,
}

#[derive(Clone, Debug, Default)]
struct Seen {
    took_ns: u64,
    sent: usize,
    sent_bytes: usize,
    peers: Vec<SeenPeer>,
    shots: Vec<(u32, [f32; 3], [f32; 3])>,
    hits: Vec<(u32, u32, f32)>,
    /// The host's cars: where they are drawn, and where they were drawn before (`WorldSyncJitterSlot`).
    cars: Vec<(u32, [f32; 3], [f32; 3])>,
    rtt_ms: Option<u64>,
    /// What the title is to do with the doors.
    doors: Vec<Move>,
    /// Whose the wheel is at which this player sits, if it is not theirs.
    anothers: Option<u32>,
    /// The others' explosions: whose, where, their kind.
    blasts: Vec<(u32, [f32; 3], i32)>,
    /// Their fires: whose, number and place.
    fires: Vec<(u32, u16, [f32; 3])>,
    /// What they have in the air: whose, and where it is by now.
    thrown: Vec<(u32, [f32; 3])>,
    /// Who burns.
    alight: Vec<u32>,
    /// The others' smoke and gas: whose, where, and how long it goes on.
    clouds: Vec<(u32, [f32; 3], f32)>,
    /// Whether the streets are the host's, whether it says by number what there is in them, and whether all went at once.
    theirs: [bool; 3],
    /// What burns in the host's streets.
    streets: Vec<u32>,
    /// Of each of the others: how long a word takes to them and back, by the engine (0: not known), and how many of their places
    /// came so far.
    lines: Vec<(u32, u32, u32)>,
    /// If the engine keeps cars: how many of the players' there are in its game, and how many of them its streets told of.
    game: Option<[u64; 2]>,
}

struct Engine {
    process: Child,
    link: TcpStream,
    id: u32,
    at: SocketAddr,
    /// What its clock shows more than the test's, and how much faster it goes, in millionths.
    ahead_ms: u64,
    skew_ppm: i64,
    fps: f64,
    next: f64,
}

/// This version of the engine: the program the tests are in.
fn this_program() -> Command {
    Command::new(std::env::current_exe().unwrap())
}

impl Engine {
    /// The engine of number `i` of a session, on a PC whose clock is another than the others'.
    fn start(i: usize, mut program: Command) -> Self {
        let (ahead_ms, skew_ppm) = (5_000 + 77_123 * i as u64, [0, 60, -45, 30][i % 4]);
        let orders = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let process = program
            .args(["duo_engine", "--ignored", "--test-threads=1"])
            .env(ORDERS, orders.local_addr().unwrap().to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let link = orders.accept().unwrap().0;
        link.set_nodelay(true).unwrap();
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        Self {
            process,
            link,
            id: 0,
            at,
            ahead_ms,
            skew_ppm,
            fps: 60.0,
            next: 0.0,
        }
    }

    fn clock(&self, t: u64) -> u64 {
        self.ahead_ms + (t as i64 + t as i64 * self.skew_ppm / 1_000_000) as u64
    }

    fn open(&mut self, t: u64, invite: Option<&str>) -> String {
        let mut say = Say(Vec::new());
        say.n(self.clock(t))
            .n(u64::from(invite.is_some()))
            .b(invite.unwrap_or("").as_bytes());
        say.send(&mut self.link).unwrap();
        let mut m = Hear::from(&mut self.link).expect("the engine answers");
        let whole = m.s();
        self.id = m.n() as u32;
        whole
    }

    /// What came for this engine, and when.
    fn brings(&self, say: &mut Say, packets: &[Came]) {
        say.n(packets.len() as u64);
        for (at, from, bytes) in packets {
            say.b(from.to_string().as_bytes())
                .n(self.clock(*at))
                .b(bytes);
        }
    }

    /// The game stands still.
    fn stands(&mut self, t: u64, packets: &[Came]) -> Vec<(SocketAddr, Vec<u8>)> {
        let mut say = Say(Vec::new());
        say.n(self.clock(t)).n(3);
        self.brings(&mut say, packets);
        say.send(&mut self.link).unwrap();
        let mut m = Hear::from(&mut self.link).expect("the engine goes on");
        (0..m.n())
            .map(|_| (m.s().parse().unwrap(), m.b()))
            .collect()
    }

    fn step(&mut self, t: u64, packets: &[Came], me: &Me) -> (Seen, Vec<(SocketAddr, Vec<u8>)>) {
        let mut say = Say(Vec::new());
        say.n(self.clock(t)).n(2);
        self.brings(&mut say, packets);
        say.n(u64::from(me.in_vehicle))
            .n(me.seat as i64 as u64)
            .n(u64::from(me.rides));
        say.f(&me.pos)
            .f(&me.vel)
            .f(&[me.yaw])
            .n(u64::from(me.weapon))
            .n(u64::from(me.flags))
            .f(&[me.yaw_rate]);
        say.n(me.shots.len() as u64);
        for (from, at) in &me.shots {
            say.f(from).f(at);
        }
        say.n(me.hits.len() as u64);
        for (who, damage) in &me.hits {
            say.n(u64::from(*who)).f(&[*damage]);
        }
        say.n(me.cars.len() as u64);
        for (id, pos, vel, yaw) in &me.cars {
            say.n(u64::from(*id)).f(pos).f(vel).f(&[*yaw]);
        }
        say.n(me.doors.len() as u64);
        for door in &me.doors {
            say.n(door.key).f(&door.pos).f(&[door.open]);
        }
        say.n(u64::from(me.wheel) | u64::from(me.insists) << 1 | u64::from(me.two_cars) << 2);
        say.n(me.blasts.len() as u64);
        for (at, tag) in &me.blasts {
            say.f(at).n(*tag as u64);
        }
        say.n(me.fires.len() as u64);
        for (id, at) in &me.fires {
            say.n(u64::from(*id)).f(at);
        }
        say.n(me.thrown.len() as u64);
        for (flags, at, vel) in &me.thrown {
            say.n(u64::from(*flags)).f(at).f(vel);
        }
        say.n(u64::from(me.title_ms)).f(&[me.title_turns.unwrap_or(f32::NAN)]);
        say.n(u64::from(me.alight)).n(me.clouds.len() as u64);
        for (id, at, left_s) in &me.clouds {
            say.n(u64::from(*id)).f(at).f(&[*left_s]);
        }
        say.n(me.streets.len() as u64);
        for id in &me.streets {
            say.n(u64::from(*id));
        }
        say.n(me.lives.map_or(u64::MAX, |l| one_of_three(l.all())));
        say.n(u64::from(me.game));
        say.send(&mut self.link).unwrap();
        let mut m = Hear::from(&mut self.link).expect("the engine goes on");
        let sent: Vec<(SocketAddr, Vec<u8>)> = (0..m.n())
            .map(|_| (m.s().parse().unwrap(), m.b()))
            .collect();
        let sent_bytes = sent.iter().map(|s| s.1.len() + 28).sum();
        let mut seen = Seen {
            sent: sent.len(),
            sent_bytes,
            took_ns: m.n(),
            ..Seen::default()
        };
        for _ in 0..m.n() {
            seen.peers.push(SeenPeer {
                id: m.n() as u32,
                in_vehicle: m.n() != 0,
                seat: m.n() as i64 as i8,
                rides: m.n() as u32,
                weapon: m.n() as u32,
                flags: m.n() as u16,
                shown: m.v(),
                drawn: m.v(),
                vel: m.v(),
                yaws: [0.0; 2],
                lives: None,
                behind_ms: m.n(),
            });
        }
        seen.shots = (0..m.n()).map(|_| (m.n() as u32, m.v(), m.v())).collect();
        seen.hits = (0..m.n())
            .map(|_| (m.n() as u32, m.n() as u32, m.f()))
            .collect();
        seen.cars = (0..m.n()).map(|_| (m.n() as u32, m.v(), m.v())).collect();
        seen.rtt_ms = Some(m.n()).filter(|ms| *ms != u64::MAX);
        // (An engine of an older version says nothing of doors.)
        let doors = if m.is_over() { 0 } else { m.n() };
        seen.doors = (0..doors)
            .map(|_| Move {
                key: m.n(),
                open: m.f(),
                to: m.f(),
                last: m.n() != 0,
            })
            .collect();
        seen.anothers = (!m.is_over()).then(|| m.n() as u32).filter(|id| *id != 0);
        let blasts = if m.is_over() { 0 } else { m.n() };
        seen.blasts = (0..blasts).map(|_| (m.n() as u32, m.v(), m.n() as i32)).collect();
        let fires = if m.is_over() { 0 } else { m.n() };
        seen.fires = (0..fires).map(|_| (m.n() as u32, m.n() as u16, m.v())).collect();
        let thrown = if m.is_over() { 0 } else { m.n() };
        seen.thrown = (0..thrown).map(|_| (m.n() as u32, m.v())).collect();
        if !m.is_over() {
            seen.peers.iter_mut().for_each(|p| p.yaws = [m.f(), m.f()]);
            seen.peers.iter_mut().for_each(|p| p.lives = three_lives(m.n()));
        }
        let alight = if m.is_over() { 0 } else { m.n() };
        seen.alight = (0..alight).map(|_| m.n() as u32).collect();
        let clouds = if m.is_over() { 0 } else { m.n() };
        seen.clouds = (0..clouds).map(|_| (m.n() as u32, m.v(), m.f())).collect();
        let streets = if m.is_over() { 0 } else { m.n() };
        seen.streets = (0..streets).map(|_| m.n() as u32).collect();
        let theirs = if m.is_over() { 0 } else { m.n() };
        seen.theirs = std::array::from_fn(|i| theirs >> i & 1 != 0);
        let lines = if m.is_over() { 0 } else { m.n() };
        seen.lines = (0..lines).map(|_| (m.n() as u32, m.n() as u32, m.n() as u32)).collect();
        seen.game = (!m.is_over()).then(|| [m.n(), m.n()]);
        (seen, sent)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.link.shutdown(std::net::Shutdown::Both);
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The way between two players: there and back, what a packet may take more than that, and how many never come.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Net {
    ping_ms: u64,
    jitter_ms: u64,
    loss_pct: u64,
}

const PERFECT: Net = Net {
    ping_ms: 0,
    jitter_ms: 0,
    loss_pct: 0,
};

/// Draws the same numbers each time.
struct Dice(u64);

impl Dice {
    /// From 0 to below 1, the next one.
    fn part(&mut self) -> f64 {
        (splitmix64_next(&mut self.0) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// From 0 to below 1, for `what`: the same for the same, whatever else was thrown before. (One after the other, a single
    /// packet more, sent by a PC that was busy, gave all after it another line.)
    fn of(&self, what: [u64; 4]) -> f64 {
        let mut mixed = self.0;
        for one in what {
            mixed ^= one;
            mixed = splitmix64_next(&mut mixed);
        }
        (mixed >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A packet on the way: when it is there, for which engine, from where.
type OnTheWay = (u64, usize, SocketAddr, Vec<u8>);

type Loses = Box<dyn Fn(usize, u64, usize) -> bool>;

/// The host and its guests, and what is on the way between them.
struct Session {
    engines: Vec<Engine>,
    invite: String,
    net: Net,
    /// How much longer a word takes there and back on the line of each, in ms.
    slower: [u64; 8],
    /// Nothing goes either way between this one and the others.
    cut: Option<usize>,
    /// These are lost besides: from whom, when, and how long the packet is.
    loses: Option<Loses>,
    dice: Dice,
    /// How long a picture of the first one's takes, at the least and at the most, in ms, if not as `frames` has it.
    uneven: Option<[f64; 2]>,
    t: u64,
    /// When they had met: the dice go by the time since.
    met: u64,
    on_the_way: Vec<OnTheWay>,
}

impl Session {
    fn new(guests: usize, seed: u64) -> Self {
        Self::of(guests, seed, |_| this_program())
    }

    /// The same, `program` being the engine of each.
    fn of(guests: usize, seed: u64, program: impl Fn(usize) -> Command) -> Self {
        let mut host = Engine::start(0, program(0));
        let invite = host.open(0, None);
        host.at = invite.split_once('#').unwrap().0.parse().unwrap();
        let mut s = Self {
            engines: vec![host],
            invite,
            net: PERFECT,
            slower: [0; 8],
            cut: None,
            loses: None,
            dice: Dice(seed),
            uneven: None,
            t: 0,
            met: 0,
            on_the_way: Vec::new(),
        };
        (1..=guests).for_each(|i| s.joins(program(i)));
        s.meet(|i, _| Some(standing(i)), |_, _, _| {});
        s.begins_the_same();
        s
    }

    /// How long they took to meet is the PC's own doing. From here on it is the same each time: the clock shows a whole number
    /// of [`EVEN_MS`], every engine has a picture then, and the dice go by the time since.
    fn begins_the_same(&mut self) {
        const EVEN_MS: u64 = 10_000;
        self.run(self.t.next_multiple_of(EVEN_MS) - self.t, |i, _| Some(standing(i)), |_, _, _| {});
        self.met = self.t;
        let t = self.t as f64;
        self.engines.iter_mut().for_each(|e| e.next = t);
    }

    /// Another player opens the host's invitation; [`Self::meet`] waits for them.
    fn joins(&mut self, program: Command) {
        let i = self.engines.len();
        let mut e = Engine::start(i, program);
        e.at = SocketAddr::from((Ipv4Addr::new(127, 0, 0, 1 + i as u8), 40_000 + i as u16));
        e.open(self.t, Some(&self.invite));
        self.engines.push(e);
    }

    /// Until each sees all the others: `plays` and `looks` as for [`Self::run`].
    fn meet(
        &mut self,
        mut plays: impl FnMut(usize, u64) -> Option<Me>,
        mut looks: impl FnMut(usize, u64, &Seen),
    ) {
        // (The invitation is worked on for a fifth of a second of the PC's own time.)
        let began = std::time::Instant::now();
        let all = self.engines.len();
        let mut met = vec![0; all];
        while met.iter().any(|m| m + 1 < all) {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "the engines met: {met:?}"
            );
            self.run(200, &mut plays, |i, t, seen| {
                met[i] = seen.peers.len();
                looks(i, t, seen);
            });
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn frames(&mut self, fps: &[f64]) {
        for (e, fps) in self.engines.iter_mut().zip(fps) {
            e.fps = *fps;
        }
    }

    /// Lets `ms` pass: `plays` says what each player does, or that their game stands still (a loading, a hitch);
    /// `looks` is shown what each engine has of the others.
    fn run(
        &mut self,
        ms: u64,
        mut plays: impl FnMut(usize, u64) -> Option<Me>,
        mut looks: impl FnMut(usize, u64, &Seen),
    ) {
        let end = self.t + ms;
        for e in &mut self.engines {
            e.next = e.next.max(self.t as f64);
        }
        loop {
            let next = |i: usize| self.engines[i].next;
            let i = (0..self.engines.len())
                .min_by(|a, b| next(*a).total_cmp(&next(*b)))
                .unwrap();
            let t = next(i) as u64;
            if t >= end {
                break;
            }
            // (No game has all its frames of one length.)
            let part = self.dice.of([1, i as u64, t - self.met.min(t), 0]);
            self.engines[i].next += match self.uneven {
                Some([least, most]) if i == 0 => least + (most - least) * part,
                _ => 1000.0 / self.engines[i].fps * (0.85 + 0.3 * part),
            };
            let mut here: Vec<Came> = Vec::new();
            self.on_the_way.retain_mut(|p| {
                let due = p.1 == i && p.0 <= t;
                if due {
                    here.push((p.0, p.2, std::mem::take(&mut p.3)));
                }
                !due
            });
            here.sort_by_key(|p| p.0);
            let Some(me) = plays(i, t) else {
                self.engines[i].next = (t + 10) as f64;
                let sent = self.engines[i].stands(t, &here);
                self.leave(i, t, sent);
                continue;
            };
            self.t = t;
            let (seen, sent) = self.engines[i].step(t, &here, &me);
            looks(i, t, &seen);
            self.leave(i, t, sent);
        }
        self.t = end;
    }

    /// What engine `i` sent at `t` is on its way, or lost.
    fn leave(&mut self, i: usize, t: u64, sent: Vec<(SocketAddr, Vec<u8>)>) {
        let mut alike: Vec<(usize, usize)> = Vec::new();
        for (dst, bytes) in sent {
            let Some(to) = self.engines.iter().position(|e| e.at == dst) else {
                continue;
            };
            // This very packet: from whom, to whom, when, how long, and which of those that are as long.
            alike.push((to, bytes.len()));
            let which = alike.iter().filter(|a| **a == (to, bytes.len())).count();
            let packet = |of: u64| [of << 16 | (i as u64) << 8 | to as u64, t - self.met.min(t), bytes.len() as u64, which as u64];
            let cut = self.cut.is_some_and(|c| c == i || c == to);
            let lost = self.loses.as_ref().is_some_and(|lost| lost(i, t, bytes.len()));
            if cut || self.dice.of(packet(2)) * 100.0 < self.net.loss_pct as f64 || lost {
                continue;
            }
            let ping_ms = self.net.ping_ms + self.slower[i] + self.slower[to];
            let way = ping_ms as f64 / 2.0 + self.net.jitter_ms as f64 * self.dice.of(packet(3));
            self.on_the_way
                .push((t + way.round() as u64, to, self.engines[i].at, bytes));
        }
    }
}

fn standing(i: usize) -> Me {
    Me {
        pos: lane(i),
        seat: -1,
        weapon: FIST,
        ..Me::default()
    }
}

/// Where each player's way begins: beside the others'.
fn lane(i: usize) -> [f32; 3] {
    [210.0 + 9.0 * i as f32, 300.0, 18.0]
}

// ------------------------------------------------------------------------------------------------ what they do

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// Nothing is measured: what was before is over.
    Rest,
    GetsIn,
    Walk,
    Zigzag,
    StopAndGo,
    Leaps,
    Straight,
    Braking,
    Bends,
    Flight,
    /// The game stands still for a quarter of a second now and then, and so does its player.
    Hitches,
}

const PHASES: [(Phase, u64); 12] = [
    (Phase::Rest, 3_000),
    (Phase::Walk, 5_000),
    (Phase::Zigzag, 6_000),
    (Phase::StopAndGo, 6_000),
    (Phase::Leaps, 5_000),
    (Phase::Rest, 1_000),
    (Phase::GetsIn, 1_500),
    (Phase::Straight, 8_000),
    (Phase::Braking, 6_000),
    (Phase::Bends, 9_000),
    (Phase::Flight, 6_000),
    (Phase::Hitches, 9_000),
];
const MEASURED: [(Phase, &str); 9] = [
    (Phase::Walk, "marche"),
    (Phase::Zigzag, "zigzag"),
    (Phase::StopAndGo, "arrets"),
    (Phase::Leaps, "sauts"),
    (Phase::Straight, "ligne"),
    (Phase::Braking, "freinage"),
    (Phase::Bends, "virages"),
    (Phase::Flight, "bosses"),
    (Phase::Hitches, "a-coups"),
];
const HITCH_EVERY_MS: u64 = 1_500;
const HITCH_MS: u64 = 250;
/// The second player does it all this much after the first, so that they do not move as one.
const AFTER_MS: i64 = 240;

fn toward(v: f32, to: f32, by: f32) -> f32 {
    v + (to - v).clamp(-by, by)
}

/// A player's way: a place a millisecond.
struct Road {
    places: Vec<Me>,
    phases: Vec<Phase>,
    /// Whether the player's game stands still.
    stands: Vec<bool>,
}

impl Road {
    fn new() -> Self {
        const S: f32 = 0.001;
        let mut road = Self {
            places: Vec::new(),
            phases: Vec::new(),
            stands: Vec::new(),
        };
        let (mut x, mut y, mut z, mut vz) = (0.0f64, 0.0f64, 0.0f32, 0.0f32);
        let (mut speed, mut yaw, mut rate, mut car) = (0.0f32, 0.0f32, 0.0f32, false);
        for (phase, ms) in PHASES {
            car |= phase == Phase::GetsIn;
            for i in 0..ms {
                let s = i as f32 * S;
                let even = |every: f32| ((s / every) as u32) % 2 == 0;
                // The speed wanted and how fast it is reached; how fast it turns, and that.
                let (want, pull, turn, twist) = match phase {
                    Phase::Rest | Phase::GetsIn | Phase::Braking => (0.0, 9.0, 0.0, 200.0),
                    Phase::Walk => (1.4, 8.0, 25.0, 200.0),
                    Phase::Zigzag if s % 0.8 >= 0.2 => (4.5, 14.0, 0.0, 9_000.0),
                    Phase::Zigzag => (4.5, 14.0, if even(0.8) { 450.0 } else { -450.0 }, 9_000.0),
                    Phase::StopAndGo => (if even(1.0) { 4.5 } else { 0.0 }, 14.0, 0.0, 200.0),
                    Phase::Leaps => (4.5, 14.0, 0.0, 200.0),
                    Phase::Straight => (38.0, 6.0, 0.0, 200.0),
                    Phase::Bends if speed < 12.0 => (22.0, 7.0, 0.0, 150.0),
                    Phase::Bends => (22.0, 7.0, if even(1.6) { 35.0 } else { -35.0 }, 150.0),
                    Phase::Flight | Phase::Hitches => (22.0, 7.0, 0.0, 150.0),
                };
                if phase == Phase::Hitches && i % HITCH_EVERY_MS >= HITCH_EVERY_MS - HITCH_MS {
                    road.places.extend(road.places.last().cloned());
                    road.phases.push(phase);
                    road.stands.push(true);
                    continue;
                }
                let up = match phase {
                    Phase::Leaps if i % 1_600 == 800 => 4.6,
                    Phase::Flight if i % 2_400 == 800 => 6.0,
                    _ => 0.0,
                };
                vz = if z <= 0.0 { up } else { vz - 9.81 * S };
                z = (z + vz * S).max(0.0);
                speed = toward(speed, want, pull * S);
                rate = toward(rate, turn, twist * S);
                yaw += rate * S;
                let (sin, cos) = yaw.to_radians().sin_cos();
                let vel = [-sin * speed, cos * speed, vz];
                (x, y) = (x + f64::from(vel[0] * S), y + f64::from(vel[1] * S));
                let flags = match speed {
                    _ if car => ACT_IN_VEH,
                    _ if z > 0.0 => ACT_JUMP,
                    v if v > 2.2 => ACT_RUN,
                    v if v > 0.35 => ACT_WALK,
                    _ => 0,
                };
                road.places.push(Me {
                    pos: [x as f32, y as f32, z],
                    vel,
                    yaw: yaw.rem_euclid(360.0),
                    yaw_rate: rate,
                    in_vehicle: car,
                    seat: if car { 0 } else { -1 },
                    weapon: FIST,
                    flags,
                    ..Me::default()
                });
                road.phases.push(phase);
                road.stands.push(false);
            }
        }
        road
    }

    fn at_ms(&self, i: usize, t: i64) -> usize {
        (t - AFTER_MS * i as i64).clamp(0, self.places.len() as i64 - 1) as usize
    }

    /// Player `i`, `t` ms after the start; nothing while their game stands still.
    fn at(&self, i: usize, t: i64) -> Option<Me> {
        let at = self.at_ms(i, t);
        let mut me = self.places[at].clone();
        me.pos = add(me.pos, lane(i));
        (!self.stands[at]).then_some(me)
    }

    fn pos(&self, i: usize, t: i64) -> [f32; 3] {
        add(self.places[self.at_ms(i, t)].pos, lane(i))
    }

    fn phase(&self, i: usize, t: i64) -> Phase {
        self.phases[self.at_ms(i, t)]
    }
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|c| a[c] + b[c])
}

/// How one movement was seen.
#[derive(Clone, Copy, Debug, Default)]
struct Mark {
    /// Metres from where the player was at that moment: in the mean, and at the worst but for one frame in twenty.
    now_m: f32,
    now_95: f32,
    /// How long ago they were where they are drawn, and how far off that way.
    late_ms: f32,
    path_95: f32,
    /// What is seen as a jump: frames whose step is more than 10 cm off the one before, a minute; and how many the player
    /// themselves made (a crash, a bump, a game that stands still).
    jumps: f32,
    own_jumps: f32,
    /// Of [`Mark::jumps`], those the player's own way has nothing of: none as large within [`EARNED_MS`] before.
    made_up: f32,
}

/// Who drives over a bump goes up by 6 m/s from one picture to the next, a step of 20 cm; what is seen of it here comes a
/// little later, spread over a few pictures. With pictures of uneven length one of those steps was 10.2 cm now and then, and
/// that was taken for a fault.
const EARNED_MS: i64 = 300;

fn worst_but(all: &mut [f32], part: f32) -> f32 {
    all.sort_by(f32::total_cmp);
    all[((all.len() - 1) as f32 * part) as usize]
}

/// Of what was drawn at each moment, and where the player was at any.
fn mark(looks: &[(i64, [f32; 3])], truth: impl Fn(i64) -> [f32; 3]) -> Mark {
    let off = |late: i64| -> Vec<f32> {
        looks
            .iter()
            .map(|(t, at)| dist3(*at, truth(t - late)))
            .collect()
    };
    let square = |late: i64| off(late).iter().map(|m| m * m).sum::<f32>();
    let late = (-80..=600)
        .step_by(8)
        .map(|l| (square(l), l))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap()
        .1;
    let mut now = off(0);
    let speeds = |at: &dyn Fn(&(i64, [f32; 3])) -> [f32; 3]| {
        looks
            .windows(2)
            .map(|w| {
                let s = (w[1].0 - w[0].0).max(1) as f32 / 1000.0;
                let (a, b) = (at(&w[0]), at(&w[1]));
                (s, std::array::from_fn(|c| (b[c] - a[c]) / s))
            })
            .collect::<Vec<(f32, [f32; 3])>>()
    };
    let (drawn, own) = (speeds(&|l| l.1), speeds(&|l| truth(l.0)));
    // (Not where the PC of who looks stood still itself.)
    let usual = worst_but(&mut drawn.iter().map(|s| s.0).collect::<Vec<_>>(), 0.5);
    // How far off the step at `i` is from the one before.
    let step = |of: &[(f32, [f32; 3])], i: usize| {
        let even = of[i - 1].0 < 2.5 * usual && of[i].0 < 2.5 * usual;
        if even { dist3(of[i - 1].1, of[i].1) * of[i].0 } else { 0.0 }
    };
    let jumps = |of: &[(f32, [f32; 3])]| (1..of.len()).filter(|i| step(of, *i) > 0.10).collect::<Vec<_>>();
    // The player's own: from one picture to the next, or over two when it falls between them.
    let own_step = |i: usize, s: f32| dist3(own[i].1, own[i - 1].1).max(dist3(own[i].1, own[i.max(2) - 2].1)) * s;
    let earned = |i: &usize| {
        let then = looks[*i + 1].0;
        (1..=*i).rev().take_while(|j| then - looks[*j + 1].0 <= EARNED_MS).any(|j| own_step(j, drawn[*i].0) >= step(&drawn, *i))
    };
    let seen = jumps(&drawn);
    let made_up = seen.iter().filter(|i| !earned(i)).count() as f32;
    let (jumps, own_jumps) = (seen.len() as f32, jumps(&own).len() as f32);
    let minutes = (looks[looks.len() - 1].0 - looks[0].0) as f32 / 60_000.0;
    Mark {
        now_m: now.iter().sum::<f32>() / now.len() as f32,
        now_95: worst_but(&mut now, 0.95),
        late_ms: late as f32,
        path_95: worst_but(&mut off(late), 0.95),
        jumps: jumps / minutes,
        own_jumps: own_jumps / minutes,
        made_up: made_up / minutes,
    }
}

/// Of a car at 20 m/s that goes up a bump after a second: drawn 30 or 40 ms a picture, `off` metres from it.
#[cfg(test)]
fn over_a_bump(off: impl Fn(i64) -> [f32; 3]) -> Mark {
    let truth = |t: i64| {
        let s = (t - 1_000).max(0) as f32 / 1000.0;
        [0.0, t as f32 * 0.02, (6.0 * s - 4.9 * s * s).max(0.0)]
    };
    let times = (0..60).scan(0i64, |t, i| {
        *t += if i % 2 == 0 { 30 } else { 40 };
        Some(*t)
    });
    let looks: Vec<_> = times.map(|t| (t, add(truth(t), off(t)))).collect();
    mark(&looks, truth)
}

#[test]
fn a_bump_the_player_drove_over_is_no_fault_and_a_jump_of_ones_own_is() {
    let right = over_a_bump(|_| [0.0; 3]);
    assert!(right.jumps > 0.0 && right.jumps == right.own_jumps && right.made_up == 0.0, "{right:?}");
    // Put 40 cm aside, at a moment of the straight: there is nothing of the kind in the player's way.
    let aside = over_a_bump(|t| if t < 600 { [0.0; 3] } else { [0.4, 0.0, 0.0] });
    assert!(aside.made_up > 0.0, "{aside:?}");
    // And right after the bump, more than that is of.
    let after = over_a_bump(|t| if t < 1_150 { [0.0; 3] } else { [0.7, 0.0, 0.0] });
    assert!(after.made_up > 0.0, "{after:?}");
}

/// How long an action took to be seen, and what never was.
#[derive(Clone, Debug, Default)]
struct Waits {
    ms: Vec<u64>,
    lost: usize,
    twice: usize,
}

impl Waits {
    fn at(&self, part: f32) -> u64 {
        let mut ms = self.ms.clone();
        ms.sort_unstable();
        ms.get(((ms.len().max(1) - 1) as f32 * part) as usize)
            .copied()
            .unwrap_or(u64::MAX)
    }

    fn text(&self) -> String {
        let lost = if self.lost > 0 {
            format!(" ({} perdus)", self.lost)
        } else {
            String::new()
        };
        let twice = if self.twice > 0 {
            format!(" ({} en double)", self.twice)
        } else {
            String::new()
        };
        format!("{:4} /{:4}{lost}{twice}", self.at(0.5), self.at(0.95))
    }
}

#[derive(Clone, Debug, Default)]
struct Sheet {
    marks: Vec<Mark>,
    gets_in: Waits,
    gets_out: Waits,
    /// In or out again a moment after.
    again: Waits,
    weapon: Waits,
    shots: Waits,
    hits: Waits,
    /// Packets and bytes a second one PC sends, and what its update costs, in the mean and at the worst of a hundred.
    sent: f32,
    bytes: f32,
    cost_us: f32,
    cost_99: f32,
}

/// Both players do all of [`PHASES`] and are seen by each other; then their actions.
fn play(s: &mut Session, road: &Road, net: Net, fps: [f64; 2]) -> Sheet {
    s.net = net;
    s.frames(&fps);
    let ids = [s.engines[0].id, s.engines[1].id];
    let from = s.t as i64;
    let (mut looks, mut costs, mut sent, mut bytes) = (Vec::new(), Vec::new(), 0, 0);
    let long = road.places.len() as u64 + 500;
    let plays = |i: usize, t: u64| road.at(i, t as i64 - from);
    s.run(long, plays, |i, t, seen| {
        costs.push(seen.took_ns);
        (sent, bytes) = (sent + seen.sent, bytes + seen.sent_bytes);
        if let Some(p) = seen.peers.iter().find(|p| p.id == ids[1 - i]) {
            looks.push((
                1 - i,
                t as i64 - from,
                if p.in_vehicle { p.drawn } else { p.shown },
            ));
        }
    });
    let mut marks = Vec::new();
    for (phase, _) in MEASURED {
        let of = [0, 1].map(|who| {
            let is = |l: &&(usize, i64, [f32; 3])| l.0 == who && road.phase(who, l.1) == phase;
            let seen: Vec<_> = looks.iter().filter(is).map(|l| (l.1, l.2)).collect();
            mark(&seen, |t| road.pos(who, t))
        });
        let mean = |f: fn(&Mark) -> f32| (f(&of[0]) + f(&of[1])) / 2.0;
        marks.push(Mark {
            now_m: mean(|m| m.now_m),
            now_95: mean(|m| m.now_95),
            late_ms: mean(|m| m.late_ms),
            path_95: mean(|m| m.path_95),
            jumps: mean(|m| m.jumps),
            own_jumps: mean(|m| m.own_jumps),
            made_up: mean(|m| m.made_up),
        });
    }
    costs.sort_unstable();
    let secs = 2.0 * long as f32 / 1000.0;
    let mut sheet = Sheet {
        marks,
        sent: sent as f32 / secs,
        bytes: bytes as f32 / secs,
        cost_us: costs.iter().sum::<u64>() as f32 / costs.len() as f32 / 1000.0,
        cost_99: costs[costs.len() * 99 / 100] as f32 / 1000.0,
        ..Sheet::default()
    };
    act(s, &mut sheet);
    sheet
}

/// One player's actions, and when each was seen.
#[derive(Default)]
struct Acts {
    shot: u64,
    hit: u64,
    fired: Vec<(u64, Option<u64>)>,
    struck: Vec<(u64, Option<u64>)>,
    was: Option<(bool, bool)>,
}

/// Both players stand and act: in and out of a car, a weapon and back, shots and hits.
fn act(s: &mut Session, sheet: &mut Sheet) {
    const TURN: u64 = 1_500;
    const TURNS: u64 = 30;
    // From then on they are in and out at every turn.
    const HURRY: u64 = 25;
    let ids = [s.engines[0].id, s.engines[1].id];
    let from = s.t + 1_000;
    let turn = |t: u64| t.checked_sub(from).map_or(0, |t| (t / TURN + 1).min(TURNS));
    // (The car stands where the player does.)
    let in_car = |t: u64| {
        if turn(t) < HURRY {
            turn(t) % 6 >= 3
        } else {
            turn(t) % 2 == 1
        }
    };
    let armed = |t: u64| turn(t) % 2 == 1;
    let of = std::cell::RefCell::new([Acts::default(), Acts::default()]);
    let mut waits = [(); 6].map(|()| Waits::default());
    let plays = |i: usize, t: u64| {
        let of = &mut of.borrow_mut()[i];
        let car = in_car(t);
        let mut me = standing(i);
        (me.in_vehicle, me.seat, me.flags) = if car {
            (true, 0, ACT_IN_VEH)
        } else {
            (false, -1, 0)
        };
        me.weapon = if armed(t) { GUN } else { FIST };
        if t >= from && t < from + TURNS * TURN {
            if t >= of.shot {
                of.shot = t + 130;
                let n = of.fired.len() as f32;
                of.fired.push((t, None));
                me.shots
                    .push((me.pos, add(me.pos, [5.0, 20.0 + 3.0 * n, 0.0])));
            }
            if t >= of.hit {
                of.hit = t + 370;
                of.struck.push((t, None));
                me.hits.push((ids[1 - i], of.struck.len() as f32));
            }
        }
        Some(me)
    };
    s.run(1_000 + TURNS * TURN + 1_500, plays, |i, t, seen| {
        let of = &mut of.borrow_mut()[1 - i];
        let Some(p) = seen.peers.iter().find(|p| p.id == ids[1 - i]) else {
            return;
        };
        let is = (p.in_vehicle, p.weapon == GUN);
        if let Some(was) = of.was.filter(|_| t > from) {
            let since = (t - from) % TURN;
            if was.0 != is.0 && is.0 == in_car(t) {
                waits[if turn(t) > HURRY {
                    2
                } else {
                    usize::from(!is.0)
                }]
                .ms
                .push(since);
            }
            if was.1 != is.1 && is.1 == armed(t) {
                waits[3].ms.push(since);
            }
        }
        of.was = Some(is);
        for (who, _, at) in &seen.shots {
            assert_eq!(*who, ids[1 - i]);
            let n = ((at[1] - lane(1 - i)[1] - 20.0) / 3.0).round() as usize;
            match &mut of.fired[n].1 {
                Some(_) => waits[4].twice += 1,
                seen => *seen = Some(t + p.behind_ms.min(250)),
            }
        }
        for (_, _, n) in seen.hits.iter().filter(|h| h.1 == ids[i]) {
            match &mut of.struck[*n as usize - 1].1 {
                Some(_) => waits[5].twice += 1,
                seen => *seen = Some(t),
            }
        }
    });
    for of in &of.into_inner() {
        for (all, w) in [(&of.fired, 4), (&of.struck, 5)] {
            waits[w]
                .ms
                .extend(all.iter().filter_map(|(t, seen)| Some((*seen)? - t)));
            waits[w].lost += all.iter().filter(|s| s.1.is_none()).count();
        }
    }
    [
        sheet.gets_in,
        sheet.gets_out,
        sheet.again,
        sheet.weapon,
        sheet.shots,
        sheet.hits,
    ] = waits;
}

const FRAMES: [[f64; 2]; 7] = [
    [28.0, 28.0],
    [15.0, 28.0],
    [60.0, 28.0],
    [60.0, 60.0],
    [15.0, 15.0],
    [60.0, 15.0],
    [5.0, 28.0],
];

// ------------------------------------------------------------------------------------------------ what is not to come back

/// Friends far apart on an ordinary line: 80 ms there and back, uneven, two packets of a hundred lost.
const FRIENDS: Net = Net {
    ping_ms: 80,
    jitter_ms: 30,
    loss_pct: 2,
};

/// At 28 frames a second, as most play it.
#[test]
fn friends_see_each_other_where_they_are_and_nothing_done_is_missed() {
    let (road, mut s) = (Road::new(), Session::new(1, 3));
    let sheet = play(&mut s, &road, FRIENDS, [28.0, 28.0]);
    // (Metres off at that moment, in the mean and at the worst of twenty; it was 0.17 on foot and 3.2 at 23 m/s.)
    let most = [
        (Phase::Walk, 0.12, 0.25),
        (Phase::Zigzag, 0.2, 0.4),
        (Phase::StopAndGo, 0.2, 0.4),
        (Phase::Leaps, 0.25, 0.5),
        (Phase::Straight, 0.4, 0.8),
        (Phase::Braking, 0.4, 0.8),
        (Phase::Bends, 0.4, 0.8),
        (Phase::Flight, 0.6, 1.4),
    ];
    for (phase, mean, worst) in most {
        let at = MEASURED.iter().position(|m| m.0 == phase).unwrap();
        let mark = &sheet.marks[at];
        assert!(
            mark.now_m < mean && mark.now_95 < worst && mark.made_up < 1.0,
            "{}: {:.2} m off in the mean, {:.2} at the worst of twenty; {:.0} jumps a minute that are not the player's own",
            MEASURED[at].1,
            mark.now_m,
            mark.now_95,
            mark.made_up
        );
    }
    for (what, waits, usual, worst) in [
        ("gets in", &sheet.gets_in, 140, 250),
        ("gets out", &sheet.gets_out, 140, 250),
        ("in and out at once", &sheet.again, 140, 250),
        ("another weapon", &sheet.weapon, 140, 250),
        ("a shot", &sheet.shots, 160, 300),
        ("a hit", &sheet.hits, 140, 250),
    ] {
        assert!(
            waits.at(0.5) < usual && waits.at(0.95) < worst && waits.twice == 0,
            "{what}: {}",
            waits.text()
        );
    }
    assert_eq!((sheet.shots.lost, sheet.hits.lost), (0, 0));
}

/// Two friends who walk side by side at 60 frames a second, near and far apart: how many places a second each gives. As many,
/// however far they are and whatever the line: at 26 ms there and back it was half of what it was at 24, from 200 ms on a third,
/// and 500 m apart eight.
#[test]
fn a_place_is_given_as_often_near_and_far_and_on_any_line() {
    let rate = |ping_ms: u64, away: f32| {
        let mut s = Session::new(1, 61);
        s.net = Net {
            ping_ms,
            ..PERFECT
        };
        s.frames(&[60.0, 60.0]);
        let (from, sent) = (s.t, std::cell::Cell::new(0));
        // (A few of them a second are no places: how they are, what they wear, the time.)
        let over_s = 10;
        s.run(
            3_000 + over_s * 1_000,
            |i, t| {
                let ran = 5.0 * (t - from) as f32 / 1000.0;
                let [x, y, z] = lane(0);
                Some(Me {
                    pos: [x + away * i as f32, y + ran, z],
                    vel: [0.0, 5.0, 0.0],
                    ..standing(i)
                })
            },
            |i, t, seen| {
                if i == 1 && t >= from + 3_000 {
                    sent.set(sent.get() + seen.sent);
                }
            },
        );
        sent.get() as f32 / over_s as f32
    };
    // (At 100 m it was 30, and at 200 m 20.)
    for (away, least, most) in [(20.0, 55.0, 70.0), (100.0, 55.0, 70.0), (200.0, 55.0, 70.0), (500.0, 55.0, 70.0)] {
        for ping_ms in [10, 28, 80, 250] {
            let rate = rate(ping_ms, away);
            println!("{away} m apart, {ping_ms} ms: {rate} packets a second");
            assert!((least..=most).contains(&rate), "{away} m apart, {ping_ms} ms: {rate} a second");
        }
    }
}

/// A friend comes past at 117 m/s from 700 m away, weaving, on an ordinary line. They are made here within 245 m. In their first half second in sight they are where they are, as later on, and
/// go no step that is not theirs.
#[test]
fn a_fast_friend_comes_into_sight_where_they_are() {
    const FAST: f32 = 117.0;
    let mut s = Session::new(1, 63);
    (s.net, s.dice) = (FRIENDS, Dice(63));
    s.frames(&[60.0, 60.0]);
    let from = s.t + 1_000;
    let [x0, y0, z0] = lane(0);
    // (Two and a half metres to each side, at 10 m/s² across.)
    let there = |t: u64| {
        let s = (t as f32 - from as f32) / 1000.0;
        let (sin, cos) = (2.0 * s).sin_cos();
        let pos = [x0 + 700.0 - FAST * s, y0 + 6.0 + 2.5 * sin, z0];
        (pos, [-FAST, 5.0 * cos, 0.0])
    };
    let away = |t: u64| dist3(there(t).0, [x0, y0, z0]);
    let mut seen_at: Vec<(u64, f32, f32, f32)> = Vec::new();
    let (mut far, mut last) = (0u32, None);
    s.run(
        11_000,
        |i, t| {
            let (pos, vel) = there(t);
            Some(if i == 0 {
                standing(0)
            } else {
                Me {
                    pos,
                    vel,
                    yaw: (-vel[0]).atan2(vel[1]).to_degrees(),
                    in_vehicle: true,
                    seat: 0,
                    ..standing(1)
                }
            })
        },
        |i, t, seen| {
            if i == 1 {
                let comes = there(t).0[0] > x0 + 300.0 && away(t) < 600.0;
                far += seen.sent as u32 * u32::from(comes);
                return;
            }
            let Some(p) = seen.peers.first().filter(|p| p.in_vehicle && t > from) else { return };
            // How far off along and across the way, and how much more than their speed they went since the last frame.
            let is = there(t).0;
            let (along, across) = ((p.shown[0] - is[0]).abs(), (p.shown[1] - is[1]).abs());
            let step = last.map_or(0.0, |(at, was): (u64, [f32; 3])| {
                (dist3(p.shown, was) - FAST * (t - at) as f32 / 1000.0).abs()
            });
            last = Some((t, p.shown));
            seen_at.push((t, along, across, step));
        },
    );
    let worst = |near: f32, far: f32| {
        let mine = seen_at.iter().filter(|s| (near..far).contains(&away(s.0)));
        mine.fold([0.0f32; 3], |w, s| [w[0].max(s.1), w[1].max(s.2), w[2].max(s.3)])
    };
    let (out, first, later) = (worst(300.0, 600.0), worst(186.0, 245.0), worst(20.0, 186.0));
    println!("{:.1} packets a second past 260 m", far as f32 / (300.0 / FAST));
    println!("along, across, step: out of sight {out:.2?}, first half second in sight {first:.2?}, later {later:.2?} m");
    assert!(first[0] < 3.0 && first[1] < 0.5 && first[2] < 1.0, "{first:?}");
    assert!(first[1] < later[1] + 0.3 && first[2] < later[2] + 0.5, "{first:?}, later {later:?}");
}

/// Three friends, the second and the third through the first, who hosts, on a line that loses one packet of ten.
#[test]
fn what_one_guest_does_to_another_arrives_once_through_the_host() {
    let mut s = Session::new(2, 5);
    (s.net, s.dice) = (
        Net {
            loss_pct: 10,
            ..FRIENDS
        },
        Dice(5),
    );
    s.frames(&[28.0, 15.0, 60.0]);
    let ids = [s.engines[1].id, s.engines[2].id];
    let (from, mut said) = (s.t + 500, 0u32);
    let last = std::cell::Cell::new(0u32);
    let mut came = std::collections::HashMap::new();
    s.run(
        12_000,
        |i, t| {
            let mut me = standing(i);
            if i == 1 && said < 40 && t >= from + 200 * u64::from(said) {
                said += 1;
                last.set(said);
                me.hits.push((ids[1], said as f32));
            }
            Some(me)
        },
        |i, _, seen| {
            for (who, to, n) in &seen.hits {
                assert_eq!((*who, *to), (ids[0], ids[1]));
                *came.entry((i, *n as u32)).or_insert(0) += 1;
            }
        },
    );
    assert_eq!(last.get(), 40);
    let mut whole: Vec<_> = came.into_iter().collect();
    whole.sort_unstable();
    let once: Vec<_> = (1..=40).map(|n| ((2, n), 1)).collect();
    assert_eq!(whole, once, "each once, and only to the one it was for");
}

/// Three charges set off at once, a grenade of the friend's beside them right after, and another in the same place three
/// seconds later, on a line that loses one packet of ten: every one is there at the other's, once.
#[test]
fn every_explosion_of_a_player_is_there_at_the_others_once() {
    let mut s = Session::new(1, 21);
    (s.net, s.dice) = (
        Net {
            loss_pct: 10,
            ..FRIENDS
        },
        Dice(21),
    );
    s.frames(&[28.0, 60.0]);
    // (A player's explosions count once they have been seen in their place for three seconds.)
    s.run(4_000, |i, _| Some(standing(i)), |_, _, _| {});
    let from = s.t;
    let near = |x: f32| [lane(0)[0] + x, lane(0)[1] + 12.0, 18.0];
    let mut plan = vec![
        (from, 0, near(0.0), 2),
        (from, 0, near(1.0), 2),
        (from, 0, near(2.0), 2),
        (from + 400, 1, near(3.5), 0),
        (from + 3_400, 0, near(0.0), 2),
    ];
    let all = plan.clone();
    let ids = [s.engines[0].id, s.engines[1].id];
    let mut there = Vec::new();
    s.run(
        5_000,
        |i, t| {
            let mut me = standing(i);
            plan.retain(|(at, who, pos, tag)| {
                let now = *who == i && t >= *at;
                if now {
                    me.blasts.push((*pos, *tag));
                }
                !now
            });
            Some(me)
        },
        |i, _, seen| {
            assert!(seen.hits.is_empty(), "nobody is told that they were hit");
            there.extend(seen.blasts.iter().map(|b| (i, *b)));
        },
    );
    for (_, who, pos, tag) in &all {
        let times = there.iter().filter(|(i, b)| *i == 1 - who && b.0 == ids[*who] && dist3(b.1, *pos) < 0.05 && b.2 == *tag);
        let due = all.iter().filter(|a| (a.1, a.2, a.3) == (*who, *pos, *tag)).count();
        assert_eq!(times.count(), due, "{who} at {pos:?}: {there:?}");
    }
    assert_eq!(there.len(), all.len(), "{there:?}");
}

/// A bottle's fires: three, one that spreads, one that goes out, then all of them. The other has them within a fifth of a
/// second on a line that loses one packet of ten, and a third player who comes later hears of those that still burn.
#[test]
fn the_fires_of_a_player_are_known_to_the_others_until_they_go_out() {
    let mut s = Session::new(2, 33);
    (s.net, s.dice) = (
        Net {
            loss_pct: 10,
            ..FRIENDS
        },
        Dice(33),
    );
    s.frames(&[28.0, 28.0, 60.0]);
    let id = s.engines[1].id;
    let at = |i: u16| (i, [lane(1)[0] + 2.0 * f32::from(i), lane(1)[1] + 8.0, 18.0]);
    let plan: [(u64, &[u16]); 4] = [
        (1_000, &[1, 2, 3]),
        (4_000, &[1, 2, 3, 4]),
        (7_000, &[1, 3, 4]),
        (10_000, &[]),
    ];
    let from = s.t;
    let burn = |t: u64| plan.iter().rev().find(|p| t >= from + p.0).map_or(&[][..], |p| p.1);
    // The third one's line is down until the seventh second: they were not there before.
    let mut seen_by: [Vec<(u64, Vec<u16>)>; 3] = Default::default();
    let (mut bytes, mut steps) = (0, 0);
    for (until, cut) in [(6_500, Some(2)), (13_000, None)] {
        s.cut = cut;
        let ms = from + until - s.t;
        s.run(
            ms,
            |i, t| {
                let mut me = standing(i);
                if i == 1 {
                    me.fires = burn(t).iter().map(|n| at(*n)).collect();
                }
                Some(me)
            },
            |i, t, seen| {
                let mut there: Vec<u16> = seen.fires.iter().map(|f| f.1).collect();
                there.sort_unstable();
                for f in &seen.fires {
                    assert_eq!((f.0, f.2), (id, at(f.1).1), "whose and where");
                }
                if seen_by[i].last().is_none_or(|l| l.1 != there) {
                    seen_by[i].push((t - from, there));
                }
                if i == 1 {
                    (bytes, steps) = (bytes + seen.sent_bytes, steps + 1);
                }
            },
        );
    }
    for (when, all) in plan {
        let after = |i: usize| seen_by[i].iter().filter(|s| s.1 == all && s.0 >= when).map(|s| s.0 - when).min();
        // (Said six times in three quarters of a second: one packet of ten is lost, on each of the two ways.)
        assert!(after(0).is_some_and(|ms| ms < 900), "the host at {when}: {:?}", seen_by[0]);
        if when >= 7_000 {
            assert!(after(2).is_some_and(|ms| ms < 900), "who came late at {when}: {:?}", seen_by[2]);
        }
    }
    assert!(steps > 0 && bytes / 13 < 30_000, "{} bytes a second", bytes / 13);
}

/// A player burns for five seconds, on a line that loses one packet of ten: the others know when it begins and when it
/// ends. Then their line goes while they burn: they do until the others have them gone.
#[test]
fn who_burns_is_known_to_the_others_until_they_do_not() {
    let mut s = Session::new(2, 41);
    (s.net, s.dice) = (Net { loss_pct: 10, ..FRIENDS }, Dice(41));
    s.frames(&[28.0, 28.0, 60.0]);
    s.run(1_000, |i, _| Some(standing(i)), |_, _, _| {});
    let (from, id) = (s.t, s.engines[1].id);
    let burns = |ms: u64| (1_000..6_000).contains(&ms) || ms >= 8_000;
    let mut seen_by: [Vec<(u64, bool)>; 3] = Default::default();
    for (until, cut) in [(10_000, None), (32_000, Some(1))] {
        s.cut = cut;
        let ms = from + until - s.t;
        s.run(
            ms,
            |i, t| Some(Me { alight: i == 1 && burns(t - from), ..standing(i) }),
            |i, t, seen| {
                assert!(seen.alight.iter().all(|who| *who == id), "{:?}", seen.alight);
                if seen_by[i].last().map_or(false, |l| l.1) != !seen.alight.is_empty() {
                    seen_by[i].push((t - from, !seen.alight.is_empty()));
                }
            },
        );
    }
    assert!(seen_by[1].is_empty(), "it is their own");
    for i in [0, 2] {
        let all = &seen_by[i];
        assert_eq!(all.iter().map(|s| s.1).collect::<Vec<_>>(), [true, false, true, false], "{all:?}");
        for (when, seen) in [1_000, 6_000, 8_000].into_iter().zip(all) {
            assert!(seen.0 >= when && seen.0 - when < 900, "{when}: {all:?}");
        }
        assert!((29_000..31_500).contains(&all[3].0), "the line went at 10 s: {all:?}");
    }
}

/// Two of the host's passers-by burn for five seconds, and one of them for two more. A guest says the same of others: the
/// streets are the host's to speak of.
#[test]
fn what_burns_in_the_streets_is_known_by_the_hosts_word_alone() {
    let mut s = Session::new(2, 47);
    (s.net, s.dice) = (Net { loss_pct: 10, ..FRIENDS }, Dice(47));
    s.frames(&[28.0, 28.0, 60.0]);
    s.run(1_000, |i, _| Some(standing(i)), |_, _, _| {});
    let from = s.t;
    let burn = |ms: u64| match ms {
        1_000..6_000 => vec![301, 305],
        6_000..8_000 => vec![305],
        _ => Vec::new(),
    };
    let mut seen_by: [Vec<(u64, Vec<u32>)>; 3] = Default::default();
    s.run(
        12_000,
        |i, t| {
            let streets = match i {
                0 => burn(t - from),
                1 => vec![999],
                _ => Vec::new(),
            };
            Some(Me { streets, ..standing(i) })
        },
        |i, t, seen| {
            if seen_by[i].last().map_or(!seen.streets.is_empty(), |l| l.1 != seen.streets) {
                seen_by[i].push((t - from, seen.streets.clone()));
            }
        },
    );
    assert!(seen_by[0].is_empty(), "{:?}", seen_by[0]);
    for all in &seen_by[1..] {
        assert_eq!(all.len(), 3, "{all:?}");
        for ((at, there), when) in all.iter().zip([1_000, 6_000, 8_000]) {
            assert!(*there == burn(when) && (when..when + 900).contains(at), "{when}: {all:?}");
        }
    }
}

/// The host has something burn in its streets for eight seconds, and in the middle of it nothing is heard of that for five:
/// its words of it are lost, its line is down, or its game stands still. The fire is not put out for that at the others',
/// and lit again; it goes out when it does at the host's.
#[test]
fn a_fire_in_the_streets_outlasts_the_hosts_silence() {
    let mut s = Session::new(1, 53);
    s.net = FRIENDS;
    s.frames(&[28.0, 60.0]);
    s.run(1_000, |i, _| Some(standing(i)), |_, _, _| {});
    // (How long the word of one thing that burns is, with the envelope of a session.)
    let word = BurnsPacket { peer_id: 1, at_ms: 0, msg: BurnsMsg::Streets(vec![301]) }.encode().len();
    for silence in ["words", "line", "game"] {
        let from = s.t;
        let silent = move |t: u64| (from + 2_000..from + 7_000).contains(&t);
        let mut seen: Vec<(u64, Vec<u32>)> = Vec::new();
        for (until, now) in [(2_000, false), (7_000, true), (12_000, false)] {
            s.cut = (now && silence == "line").then_some(0);
            s.loses = (silence == "words").then(|| -> Loses {
                Box::new(move |i, t, long| i == 0 && silent(t) && (word..word + 40).contains(&long))
            });
            let ms = from + until - s.t;
            s.run(
                ms,
                |i, t| {
                    let stands = i == 0 && silence == "game" && silent(t);
                    let streets = if i == 0 && t < from + 8_000 { vec![301] } else { Vec::new() };
                    (!stands).then(|| Me { streets, ..standing(i) })
                },
                |i, t, sees| {
                    if i == 1 && seen.last().map_or(!sees.streets.is_empty(), |l| l.1 != sees.streets) {
                        seen.push((t - from, sees.streets.clone()));
                    }
                },
            );
        }
        assert_eq!(seen.iter().map(|s| s.1.len()).collect::<Vec<_>>(), [1, 0], "{silence}: {seen:?}");
        assert!(seen[0].0 < 500 && (8_000..8_500).contains(&seen[1].0), "{silence}: {seen:?}");
    }
}

/// A grenade of gas that rolls for two seconds and smokes for twelve, on a line that loses one packet of ten: the others
/// have it where it is and until it is over, and so has a third player who comes in the middle of it.
#[test]
fn a_cloud_is_known_to_the_others_where_it_is_and_for_as_long() {
    let mut s = Session::new(2, 43);
    (s.net, s.dice) = (Net { loss_pct: 10, ..FRIENDS }, Dice(43));
    s.frames(&[28.0, 28.0, 60.0]);
    s.run(1_000, |i, _| Some(standing(i)), |_, _, _| {});
    let (from, id) = (s.t, s.engines[1].id);
    let truth = |ms: u64| {
        let rolled = 3.0 * ms.saturating_sub(1_000).min(2_000) as f32 / 1000.0;
        let at = [lane(1)[0], lane(1)[1] + 8.0 + rolled, 18.0];
        (1_000..13_000).contains(&ms).then(|| (1, at, (13_000 - ms) as f32 / 1000.0))
    };
    let mut wrong: [Vec<u64>; 3] = Default::default();
    let mut bytes = 0;
    // The third one's line is down until the seventh second.
    for (until, cut) in [(6_500, Some(2)), (15_000, None)] {
        s.cut = cut;
        let ms = from + until - s.t;
        s.run(
            ms,
            |i, t| Some(Me { clouds: truth(t - from).into_iter().filter(|_| i == 1).collect(), ..standing(i) }),
            |i, t, seen| {
                if i == 1 {
                    bytes += seen.sent_bytes;
                    assert!(seen.clouds.is_empty(), "it is their own");
                    return;
                }
                let as_it_is = match (truth(t - from), seen.clouds.first()) {
                    (Some((_, at, left_s)), Some((peer, there, to_go))) => {
                        assert_eq!(*peer, id);
                        dist3(at, *there) < 1.5 && (left_s - to_go).abs() < 0.4
                    }
                    (is, seen) => is.is_none() && seen.is_none(),
                };
                if !as_it_is {
                    wrong[i].push(t - from);
                }
            },
        );
    }
    let host = &wrong[0];
    assert!(host.iter().all(|ms| (1_000..4_000).contains(ms) || (13_000..13_900).contains(ms)), "{host:?}");
    assert!(host.iter().filter(|ms| (1_000..4_000).contains(*ms)).count() < 28, "a second of the three it takes: {host:?}");
    // (It is said once a second: four words lost in a row, at the very worst, once their line is there.)
    let late = &wrong[2];
    assert!(late.iter().all(|ms| (1_000..11_500).contains(ms) || (13_000..13_900).contains(ms)), "{late:?}");
    assert!(bytes / 15 < 30_000, "{} bytes a second", bytes / 15);
}

/// A rocket at 50 m/s and a charge that is laid, on a line that loses one packet of twenty: where each is at that moment by
/// the friend's PC, and gone there soon after it is gone at its player's.
#[test]
fn what_a_player_has_in_the_air_is_where_it_is_at_theirs() {
    let mut s = Session::new(1, 17);
    (s.net, s.dice) = (
        Net {
            loss_pct: 5,
            ..FRIENDS
        },
        Dice(17),
    );
    s.frames(&[28.0, 28.0]);
    s.run(3_000, |i, _| Some(standing(i)), |_, _, _| {});
    let (from, id) = (s.t, s.engines[1].id);
    let start = [lane(1)[0], lane(1)[1] + 2.0, 19.0];
    let truth = |ms: u64| match ms {
        500..2_000 => Some((0, [start[0], start[1] + 0.05 * (ms - 500) as f32, 19.0], [0.0, 50.0, 0.0])),
        3_000..9_000 => Some((menyoo_mp_proto::burns::THROWN_RESTS, start, [0.0; 3])),
        _ => None,
    };
    let (mut worst, mut waits, mut lingers, mut bytes) = (0.0f32, Vec::new(), Vec::new(), 0);
    s.run(
        11_000,
        |i, t| {
            let mut me = standing(i);
            if i == 1 {
                me.thrown = truth(t - from).into_iter().collect();
            }
            Some(me)
        },
        |i, t, seen| {
            if i == 1 {
                bytes += seen.sent_bytes;
                return;
            }
            let (ms, there) = (t - from, seen.thrown.first().copied());
            assert!(seen.thrown.len() < 2);
            match (truth(ms), there) {
                (Some((_, at, _)), Some((peer, shown))) => {
                    assert_eq!(peer, id);
                    worst = worst.max(dist3(at, shown));
                }
                (Some(_), None) => waits.push(ms),
                (None, Some(_)) => lingers.push(ms),
                (None, None) => {}
            }
        },
    );
    // (Half a metre is a hundredth of a second of its way.)
    assert!(worst < 1.0, "{worst} m off");
    let late = |all: &[u64], since: [u64; 2]| all.iter().map(|ms| ms - since.iter().rev().find(|s| ms >= s).unwrap()).max();
    assert!(late(&waits, [500, 3_000]).unwrap_or(0) < 250, "seen late: {waits:?}");
    assert!(late(&lingers, [2_000, 9_000]).unwrap_or(0) < 250, "still there: {lingers:?}");
    assert!(bytes / 11 < 40_000, "{} bytes a second", bytes / 11);
}

/// A loading, the map, another window in front: the game of one of them stands still, and their line does not.
#[test]
fn a_friend_whose_game_stands_still_is_still_there_and_stands() {
    let mut s = Session::new(1, 9);
    s.net = FRIENDS;
    s.frames(&[28.0, 28.0]);
    let from = s.t;
    // Walks north at 4 m/s; stands still from the 3rd second to the 28th.
    let way = |t: u64| 4.0 * (t.min(3_000) + t.max(28_000) - 28_000) as f32 / 1000.0;
    let mut most = 0.0f32;
    s.run(
        32_000,
        |i, t| {
            let t = t - from;
            if i == 1 && (3_000..28_000).contains(&t) {
                return None;
            }
            let mut me = standing(i);
            if i == 1 {
                me.pos[1] += way(t);
                me.vel = [0.0, 4.0, 0.0];
                me.flags = ACT_RUN;
            }
            Some(me)
        },
        |i, t, seen| {
            let t = t - from;
            if i != 0 || t < 1_000 {
                return;
            }
            let [p] = &seen.peers[..] else {
                panic!("nobody is there at {t} ms");
            };
            // (What a halt is takes 77 ms to know at 28 frames a second, and the line its own time. For six tenths of a
            // second more it may be a hitch, and they go on, ever slower.)
            let settles = (3_000..4_200).contains(&t) || (28_000..28_600).contains(&t);
            let off = dist3(p.shown, add(lane(1), [0.0, way(t), 0.0]));
            most = most.max(off);
            // (Their game's word has them where it will put them as it goes on, a tenth of a second further: 0.36 m, that this
            // player does not go. And who stands is held within 8 cm of that: on this side of it before, on the other now.)
            assert!(off < if settles { 1.4 } else { 0.5 }, "{off} m at {t} ms");
        },
    );
    assert!(most > 0.05, "they were looked at");
}

/// What a host has of the lines to its friends, and what comes of it.
#[derive(Debug)]
struct Lines {
    /// How long a word takes to each friend and back, by the host's engine, and what it has for the session.
    pings: Vec<(u32, u32)>,
    all: Option<u64>,
    /// How many of the host's places came a second, at each of the other engines.
    came: Vec<f32>,
}

impl Lines {
    fn to(&self, id: u32) -> u32 {
        self.pings.iter().find(|p| p.0 == id).map_or(0, |p| p.1)
    }
}

/// The host walks for so long. (Who stands says so more seldom.)
fn lines_of_the_host(s: &mut Session, for_ms: u64) -> Lines {
    let (from, host, mut last) = (s.t, s.engines[0].id, (Vec::new(), None));
    let mut came: Vec<Option<(u32, u32)>> = vec![None; s.engines.len()];
    s.run(
        for_ms,
        |i, t| {
            let [x, y, z] = lane(i);
            let (vel, ran) = if i == 0 { ([0.0, 1.5, 0.0], 1.5 * ((t - from) % 8_000) as f32 / 1000.0) } else { ([0.0; 3], 0.0) };
            Some(Me { pos: [x, y + ran, z], vel, ..standing(i) })
        },
        |i, _, seen| {
            if i == 0 {
                last = (seen.lines.iter().map(|l| (l.0, l.1)).collect(), seen.rtt_ms);
            } else if let Some(line) = seen.lines.iter().find(|l| l.0 == host) {
                let so_far = came[i].get_or_insert((line.2, line.2));
                so_far.1 = line.2;
            }
        },
    );
    let came = came[1..].iter().map(|c| c.map_or(0.0, |(first, last)| (last - first) as f32 * 1000.0 / for_ms as f32));
    Lines { pings: last.0, all: last.1, came: came.collect() }
}

/// Two friends who come a minute apart, each over a line of their own: the host knows how long a word takes to each of them,
/// all the time, and not how long it took when the first came. However long that is, each has the host's place sixty times a
/// second.
#[test]
fn the_host_knows_how_far_each_friend_is_and_follows() {
    let mut s = Session::new(1, 71);
    s.net = Net { ping_ms: 20, jitter_ms: 6, loss_pct: 1 };
    s.slower[1] = 40;
    s.frames(&[60.0; 3]);
    let first = s.engines[1].id;
    let near_to = |is: u32, ms: u32| (ms..=ms + 45).contains(&is);
    let is_often = |l: &Lines| l.came.iter().all(|a_second| *a_second > 52.0);
    let l = lines_of_the_host(&mut s, 60_000);
    assert!(near_to(l.to(first), 60) && near_to(l.all.unwrap() as u32, 60) && is_often(&l), "one: {l:?}");
    s.slower[2] = 100;
    s.joins(this_program());
    s.engines[2].fps = 60.0;
    s.meet(|i, _| Some(standing(i)), |_, _, _| {});
    let second = s.engines[2].id;
    let l = lines_of_the_host(&mut s, 8_000);
    assert!(near_to(l.to(first), 60) && near_to(l.to(second), 120) && is_often(&l), "both: {l:?}");
    assert!(near_to(l.all.unwrap() as u32, 120), "the farther one: {l:?}");
    // The first one's line gets slow, and the other's fast.
    (s.slower[1], s.slower[2]) = (230, 10);
    let l = lines_of_the_host(&mut s, 6_000);
    assert!(near_to(l.to(first), 250) && near_to(l.to(second), 30) && is_often(&l), "it follows: {l:?}");
    assert!(near_to(l.all.unwrap() as u32, 250), "{l:?}");
    // One who does not answer: nobody knows, and the other is told as often.
    s.cut = Some(2);
    let l = lines_of_the_host(&mut s, 9_000);
    assert!(l.to(second) == 0 && near_to(l.all.unwrap() as u32, 250) && l.came[0] > 52.0, "{l:?}");
}

/// The first friend leaves, and another comes a minute later: how far they are is not taken from when the first came, and they
/// have the host's place as often as the first had.
#[test]
fn who_comes_after_another_left_is_no_ten_seconds_away() {
    let mut s = Session::new(1, 73);
    s.net = Net { ping_ms: 40, jitter_ms: 6, loss_pct: 0 };
    s.frames(&[60.0; 3]);
    let before = lines_of_the_host(&mut s, 10_000);
    assert!(before.came[0] > 52.0, "{before:?}");
    s.cut = Some(1);
    let gone = lines_of_the_host(&mut s, 60_000);
    assert_eq!((&gone.pings, gone.all), (&Vec::new(), None), "they are gone");
    // (The first engine is there still, and heard by nobody.)
    s.joins(this_program());
    s.engines[2].fps = 60.0;
    let began = std::time::Instant::now();
    let mut there = false;
    while !there {
        assert!(began.elapsed() < Duration::from_secs(60), "they met");
        s.run(200, |i, _| Some(standing(i)), |i, _, seen| there |= i == 0 && !seen.peers.is_empty());
        std::thread::sleep(Duration::from_millis(10));
    }
    let l = lines_of_the_host(&mut s, 10_000);
    assert!((40..=85).contains(&l.all.unwrap()) && l.pings.len() == 1 && l.came[1] > 52.0, "{l:?}");
    // And the first is back, over a slower line than before: they are as far as they are now.
    let first = s.engines[1].id;
    (s.cut, s.slower[1]) = (None, 90);
    s.meet(|i, _| Some(standing(i)), |_, _, _| {});
    let l = lines_of_the_host(&mut s, 6_000);
    assert!((130..=175).contains(&l.to(first)) && l.pings.len() == 2 && l.came.iter().all(|a_second| *a_second > 52.0), "{l:?}");
}

/// Six who play together: each of the five guests has the host's place at each of its pictures. With five others it was
/// twenty-five a second.
#[test]
fn five_friends_have_the_hosts_place_as_often_as_one() {
    let mut s = Session::new(5, 79);
    s.net = Net { ping_ms: 60, jitter_ms: 6, loss_pct: 0 };
    s.frames(&[60.0; 6]);
    let l = lines_of_the_host(&mut s, 5_000);
    assert!(l.came.len() == 5 && l.came.iter().all(|a_second| *a_second > 52.0) && l.pings.len() == 5, "{l:?}");
}

/// The guests of a direct session hear each other through its host, whose game loads for a quarter of a minute.
#[test]
fn the_guests_go_on_while_the_hosts_game_stands_still() {
    let mut s = Session::new(2, 13);
    s.net = FRIENDS;
    s.frames(&[28.0, 28.0, 28.0]);
    let from = s.t;
    let ids: Vec<_> = s.engines.iter().map(|e| e.id).collect();
    let pos = |i: usize, t: u64| add(lane(i), [0.0, 4.0 * (t - from) as f32 / 1000.0, 0.0]);
    let mut struck = 0;
    let said = std::cell::Cell::new(false);
    s.run(
        30_000,
        |i, t| {
            if i == 0 && (3_000..28_000).contains(&(t - from)) {
                return None;
            }
            let mut me = standing(i);
            if i > 0 {
                (me.pos, me.vel, me.flags) = (pos(i, t), [0.0, 4.0, 0.0], ACT_RUN);
            }
            if i == 1 && t > from + 15_000 && !said.replace(true) {
                me.hits.push((ids[2], 7.0));
            }
            Some(me)
        },
        |i, t, seen| {
            struck += seen.hits.iter().filter(|h| h.1 == ids[i]).count();
            if t < from + 1_500 {
                return;
            }
            for (other, id) in ids.iter().enumerate().filter(|(other, _)| *other != i) {
                let p = seen.peers.iter().find(|p| p.id == *id);
                let p =
                    p.unwrap_or_else(|| panic!("{other} is gone from {i}'s at {} ms", t - from));
                let right = if other == 0 { lane(0) } else { pos(other, t) };
                // (The host has them where they were for the time of the way, as its game goes on.)
                let most = if i == 0 && t < from + 28_600 {
                    100.0
                } else {
                    // (Over two lines, 170 ms and more: they are shown late by what is above the longest carried on.)
                    0.75
                };
                let off = dist3(p.shown, right);
                assert!(off < most, "{i} has {other} {off} m off at {} ms", t - from);
            }
        },
    );
    assert_eq!(struck, 1, "and what one does to the other comes");
}

/// A slow PC among three, and one that is cut off for a while: the two others see each other as if they were alone.
#[test]
fn neither_a_slow_friend_nor_one_who_is_cut_off_is_felt_by_the_others() {
    let mut s = Session::new(2, 11);
    s.net = FRIENDS;
    s.frames(&[28.0, 28.0, 5.0]);
    let from = s.t;
    let ids: Vec<_> = s.engines.iter().map(|e| e.id).collect();
    let drives = |i: usize, t: u64| {
        let mut me = standing(i);
        me.vel = [0.0, 20.0, 0.0];
        me.pos[1] += 20.0 * (t - from) as f32 / 1000.0;
        (me.in_vehicle, me.seat, me.flags) = (true, 0, ACT_IN_VEH);
        Some(me)
    };
    let mut third_back = false;
    for (cut, ms) in [(None, 5_000), (Some(2), 8_000), (None, 6_000)] {
        s.cut = cut;
        let began = s.t;
        s.run(ms, drives, |i, t, seen| {
            if i == 2 || t < from + 1_500 {
                return;
            }
            let of = |id: u32| seen.peers.iter().find(|p| p.id == id);
            let p = of(ids[1 - i]).expect("the other of the two");
            let off = dist3(
                p.shown,
                add(lane(1 - i), [0.0, 20.0 * (t - from) as f32 / 1000.0, 0.0]),
            );
            assert!(off < 1.0, "{off} m at {} ms", t - from);
            if cut.is_none() && began > from && t > began + 4_000 {
                let p = of(ids[2]).expect("who was cut off is back");
                let off = dist3(
                    p.shown,
                    add(lane(2), [0.0, 20.0 * (t - from) as f32 / 1000.0, 0.0]),
                );
                assert!(off < 8.0, "{off} m");
                third_back = true;
            }
        });
    }
    assert!(third_back);
}

/// Three cars of the host's streets, 60 m from the players: one goes around at 12 m/s, one straight on at 18, one from
/// light to light.
fn street_car(id: u32, ms: u64) -> Car {
    let s = ms as f32 / 1000.0;
    let (x, y) = (lane(0)[0] + 60.0, lane(0)[1]);
    match id {
        1 => {
            let (sin, cos) = (s * 12.0 / 25.0).sin_cos();
            let vel = [-12.0 * sin, 12.0 * cos, 0.0];
            (
                1,
                [x + 25.0 * cos, y + 25.0 * sin, 18.0],
                vel,
                heading_of(vel),
            )
        }
        2 => {
            // There and back again, 8 s each way: only the ways are looked at.
            let on = (s % 8.0) * 18.0 - 72.0;
            (2, [x + 30.0, y + on, 18.0], [0.0, 18.0, 0.0], 0.0)
        }
        _ => {
            // 3 s to 12 m/s, 2 s at it, 2 s to a stop, 2 s at the light.
            let t = s % 9.0;
            let (at, v) = if t < 3.0 {
                (2.0 * t * t, 4.0 * t)
            } else if t < 5.0 {
                (18.0 + 12.0 * (t - 3.0), 12.0)
            } else if t < 7.0 {
                let b = t - 5.0;
                (42.0 + 12.0 * b - 3.0 * b * b, 12.0 - 6.0 * b)
            } else {
                (54.0, 0.0)
            };
            (3, [x - 20.0, y - 40.0 + at, 18.0], [0.0, v, 0.0], 0.0)
        }
    }
}

/// The heading of who goes along `way`, 0 north and to the left.
fn heading_of(way: [f32; 3]) -> f32 {
    (-way[0]).atan2(way[1]).to_degrees().rem_euclid(360.0)
}

/// How far `is` is from the way of something that was at `way` of each moment: from where it was up to a quarter of a second
/// before `t`, for the host's things are shown a little late (`leonida_path.rs`).
fn off_its_way(is: [f32; 3], t: u64, way: impl Fn(u64) -> [f32; 3]) -> f32 {
    (0..=125).map(|n| dist3(is, way(t.saturating_sub(2 * n)))).fold(f32::MAX, f32::min)
}

/// Metres a guest has the host's cars off the way the host has them go, in the mean and at the worst of twenty: now, and as
/// they were drawn before.
fn streets_off(net: Net, fps: f64) -> [[f32; 2]; 2] {
    let mut s = Session::new(1, 21);
    (s.net, s.dice) = (net, Dice(21));
    s.frames(&[fps, fps]);
    let from = s.t;
    let mut off = [Vec::new(), Vec::new()];
    s.run(
        27_000,
        |i, t| {
            let mut me = standing(i);
            if i == 0 {
                me.cars = (1..=3).map(|id| street_car(id, t - from)).collect();
            }
            Some(me)
        },
        |i, t, seen| {
            let t = t - from;
            // (Not while the second car is taken back to where it began.)
            if i == 0 || t < 2_000 || t % 8_000 < 1_200 || t % 8_000 > 7_500 {
                return;
            }
            assert_eq!(seen.cars.len(), 3, "at {t} ms");
            for (id, is, was) in &seen.cars {
                let right = |t| street_car(*id, t).1;
                off[0].push(off_its_way(*is, t, right));
                off[1].push(off_its_way(*was, t, right));
            }
        },
    );
    off.map(|mut all| {
        all.sort_by(f32::total_cmp);
        [
            all.iter().sum::<f32>() / all.len() as f32,
            all[all.len() * 95 / 100],
        ]
    })
}

#[test]
fn the_hosts_cars_are_where_the_host_has_them() {
    let [is, was] = streets_off(FRIENDS, 28.0);
    assert!(is[0] < 0.2 && is[1] < 0.6, "{is:?} m, and {was:?} m before");
}

#[test]
#[ignore = "prints the table of the host's streets"]
fn duo_the_streets() {
    println!(
        "voitures de l'hote chez l'invite, metres d'ecart (moyenne / pire de 20) : maintenant, et avant"
    );
    for ping_ms in [20, 80, 200] {
        for (jitter_ms, loss_pct) in [(0, 0), (30, 2), (60, 10)] {
            let net = Net {
                ping_ms,
                jitter_ms,
                loss_pct,
            };
            let [is, was] = streets_off(net, 28.0);
            println!(
                "ping {ping_ms:3} gigue {jitter_ms:2} perte {loss_pct:2} % : {:.2} / {:.2}   avant {:.2} / {:.2}",
                is[0], is[1], was[0], was[1]
            );
        }
    }
}

/// The table, on several pairs of engines at once.
#[test]
#[ignore = "a minute or two: the table of what each sees of the other"]
fn duo_the_table() {
    let full = std::env::var_os("MANDY_DUO_ALL").is_some();
    let mut all = Vec::new();
    for fps in FRAMES {
        for ping_ms in [20, 80, 200] {
            for jitter_ms in [0, 30, 60] {
                for loss_pct in [0, 2, 10] {
                    if full || fps == FRAMES[0] || (jitter_ms == 30 && loss_pct == 2) {
                        all.push((
                            Net {
                                ping_ms,
                                jitter_ms,
                                loss_pct,
                            },
                            fps,
                        ));
                    }
                }
            }
        }
    }
    let left = Mutex::new(all.into_iter().enumerate().rev().collect::<Vec<_>>());
    let done = Mutex::new(Vec::new());
    std::thread::scope(|on| {
        for _ in 0..4 {
            on.spawn(|| {
                let road = Road::new();
                let mut s = Session::new(1, 7);
                loop {
                    let Some((n, (net, fps))) = left.lock().unwrap().pop() else {
                        break;
                    };
                    s.dice = Dice(1_000 + n as u64);
                    let sheet = play(&mut s, &road, net, fps);
                    done.lock().unwrap().push((n, net, fps, sheet));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|d| d.0);
    let of = |net: &Net, fps: &[f64; 2]| {
        format!(
            "{:4} {:3} {:3}% {:3}-{:2}",
            net.ping_ms, net.jitter_ms, net.loss_pct, fps[0], fps[1]
        )
    };
    println!(
        "metres d'ecart a l'instant (moyenne / pire de 20), retard en ms, sauts de plus de 10 cm par minute (dont faits par le joueur)"
    );
    print!("ping gigue perte images");
    MEASURED.iter().for_each(|m| print!(" | {:^25}", m.1));
    println!();
    for (_, net, fps, sheet) in &done {
        print!("{:23}", of(net, fps));
        for m in &sheet.marks {
            print!(
                " | {:5.2}/{:5.2} {:4.0} {:3.0}({:3.0})",
                m.now_m, m.now_95, m.late_ms, m.jumps, m.own_jumps
            );
        }
        println!();
    }
    println!("\nactions vues apres, en ms (la moitie / 19 sur 20)");
    println!(
        "ping gigue perte images | monte | descend | aussitot | arme | tir | coup | paquets/s | ko/s | cout en us (moyen / 99 %)"
    );
    for (_, net, fps, s) in &done {
        println!(
            "{:23} | {} | {} | {} | {} | {} | {} | {:.0} | {:.1} | {:.0} / {:.0}",
            of(net, fps),
            s.gets_in.text(),
            s.gets_out.text(),
            s.again.text(),
            s.weapon.text(),
            s.shots.text(),
            s.hits.text(),
            s.sent,
            s.bytes / 1000.0,
            s.cost_us,
            s.cost_99
        );
    }
}

/// What the guest sees of a host whose game has fewer pictures a second, and says its place at each: is it as well foreseen?
#[test]
#[ignore = "a measure"]
fn duo_by_the_hosts_pictures() {
    let road = Road::new();
    println!("metres d'ecart a l'instant (moyenne / pire de 20), sauts par minute, vus chez l'invite");
    for net in [Net { ping_ms: 30, jitter_ms: 6, loss_pct: 0 }, FRIENDS] {
        for host in [60.0, 30.0, 20.0, 15.0] {
            let mut s = Session::new(1, 7);
            let sheet = play(&mut s, &road, net, [host, 60.0]);
            print!("ping {:3} perte {} %, hote a {host:2} images", net.ping_ms, net.loss_pct);
            for (m, (_, name)) in sheet.marks.iter().zip(MEASURED) {
                print!(" | {name} {:.2}/{:.2} {:.0}", m.now_m, m.now_95, m.jumps);
            }
            println!();
        }
    }
}

/// One pair on one network, half a second a line: for looking into what the table says.
#[test]
#[ignore = "prints one run"]
fn duo_a_look() {
    let of = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let net = Net {
        ping_ms: of("PING", 20),
        jitter_ms: of("GIGUE", 0),
        loss_pct: of("PERTE", 0),
    };
    let fps = [of("IMAGES", 28) as f64; 2];
    let (road, mut s) = (Road::new(), Session::new(1, 7));
    (s.net, s.dice) = (net, Dice(1));
    s.frames(&fps);
    let (ids, from) = ([s.engines[0].id, s.engines[1].id], s.t as i64);
    let (mut sent, mut frames, mut off, mut next) = (0, 0, Vec::new(), 0);
    s.run(road.places.len() as u64, |i, t| road.at(i, t as i64 - from), |i, t, seen| {
        if i == 1 {
            return;
        }
        let t = t as i64 - from;
        (sent, frames) = (sent + seen.sent, frames + 1);
        let Some(p) = seen.peers.iter().find(|p| p.id == ids[1]) else { return };
        off.push((dist3(p.shown, road.pos(1, t)), dist3(p.drawn, road.pos(1, t))));
        if t >= next {
            next = t + 500;
            let mean = |f: fn(&(f32, f32)) -> f32| off.iter().map(f).sum::<f32>() / off.len() as f32;
            let speed = dist3(road.places[road.at_ms(1, t)].vel, [0.0; 3]);
            println!(
                "{t:6} {:?} {speed:4.1} m/s: {frames} images, {sent} paquets, voulu a {:.2} m, dessine a {:.2} m ({:.0} ms), dit en retard de {} ms, ping {:?}",
                road.phase(1, t), mean(|o| o.0), mean(|o| o.1), mean(|o| o.1) / speed.max(0.1) * 1000.0, p.behind_ms, seen.rtt_ms
            );
            (sent, frames) = (0, 0);
            off.clear();
        }
    });
}

/// Three lives as one number of a message between the test and an engine, and back; the largest there is for none.
fn one_of_three(of: [u8; 3]) -> u64 {
    of.iter().fold(0, |n, b| n << 8 | u64::from(*b))
}

fn three_lives(n: u64) -> Option<Lives> {
    (n != u64::MAX).then(|| Lives::of([(n >> 16) as u8, (n >> 8) as u8, n as u8]))
}

/// A line that loses four packets of ten: what changed is known to all within a third of a second all the same. And however
/// much changes, nobody is sent so much that a place of a player's would be lost for it.
#[test]
fn what_changed_is_known_soon_on_a_bad_line() {
    let mut s = Session::new(2, 11);
    s.net = Net { ping_ms: 80, jitter_ms: 30, loss_pct: 40 };
    let counts = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::<(usize, u64), u32>::new()));
    let sent = std::rc::Rc::clone(&counts);
    s.loses = Some(Box::new(move |i, t, _| {
        *sent.borrow_mut().entry((i, t / 1_000)).or_default() += 1;
        false
    }));
    let (from, id) = (s.t, s.engines[1].id);
    const EVERY_MS: u64 = 700;
    let has = |t: u64| Some(Lives::of([200 - (t / EVERY_MS) as u8, 200, 200]));
    let (mut late, mut looked) = (0, 0);
    s.run(
        30_000,
        |i, t| Some(Me { lives: has(t - from).filter(|_| i == 1), ..standing(i) }),
        |i, t, seen| {
            let Some(p) = seen.peers.iter().find(|p| p.id == id).filter(|_| i != 1) else { return };
            let t = t - from;
            if t % EVERY_MS >= 350 {
                looked += 1;
                late += u32::from(p.lives != has(t));
            }
        },
    );
    let counts = counts.borrow();
    let most = (0..3).map(|i| counts.iter().filter(|one| one.0.0 == i).map(|one| *one.1).max().unwrap_or(0));
    println!("sent in a second at the most, to all: {:?}; {late} of {looked} late", most.collect::<Vec<_>>());
    assert!(looked > 1_000 && late == 0, "{late} of {looked}");
}

/// A guest's car wears out and is mended: the host and the other guest know, on a line that loses one packet of ten.
#[test]
fn how_worn_a_players_car_is_is_known_to_all() {
    let mut s = Session::new(2, 5);
    s.net = Net { ping_ms: 80, jitter_ms: 30, loss_pct: 10 };
    let (from, id) = (s.t, s.engines[1].id);
    let worn = |t: u64| Lives { engine: 200 - (t.min(4_000) / 40) as u8, tank: 200, body: menyoo_mp_proto::lives::NOT_KNOWN };
    let has = |t: u64| match t {
        0..1_000 => None,
        1_000..7_000 => Some(worn(t - 1_000)),
        _ => Some(Lives::of([200; 3])),
    };
    let (mut late, mut looked) = (0, 0);
    s.run(
        10_000,
        |i, t| Some(Me { lives: has(t - from).filter(|_| i == 1), ..standing(i) }),
        |i, t, seen| {
            let Some(p) = seen.peers.iter().find(|p| p.id == id).filter(|_| i != 1) else { return };
            let t = t - from;
            if t < 1_000 {
                assert_eq!(p.lives, None, "nothing was said");
            }
            // As it was a third of a second ago, or since: one in ten is lost, and said again when it changes, or later.
            if t > 2_000 {
                looked += 1;
                let is = |ago: u64| p.lives == has(t - ago);
                late += u32::from(!(0..=450).any(is));
            }
            if t > 9_800 {
                assert_eq!(p.lives, Some(Lives::of([200; 3])), "mended, for player {i}");
            }
        },
    );
    assert!(looked > 500 && late * 20 < looked, "{late} of {looked} looks were later than that");
}

// ------------------------------------------------------------------------------------------------ one car, three games

/// How many vehicles stand for a player's car in the game that saw `seen`: those in it, and what it was told of as one of
/// the host's streets.
fn stands_for_it(seen: &Seen) -> u64 {
    seen.game.map_or(0, |g| g[0]) + seen.cars.iter().filter(|c| c.0 == LISTED_OWN).count() as u64
}

/// Runs three players with their cars for `ms`: never is there a second one in any game, nor does the host's streets tell
/// of one. `plays` as for [`Session::run`]; `at` are moments (ms) by which each of the three is to have exactly one.
fn one_car_for_all(seed: u64, ms: u64, plays: impl Fn(usize, u64) -> Me, at: &[u64]) {
    let mut s = Session::new(2, seed);
    (s.net, s.dice) = (FRIENDS, Dice(seed));
    s.frames(&[28.0, 28.0, 28.0]);
    let from = s.t;
    let mut have: Vec<[Option<u64>; 3]> = vec![[None; 3]; at.len()];
    let mut traffic = [false; 3];
    s.run(
        ms,
        |i, t| {
            let t = t - from;
            let mut me = plays(i, t);
            me.game = PLAYS | if i == 0 && t > 4_000 { BUSY } else { 0 } | if i == 1 && t < 3_000 { BRINGS } else { 0 };
            Some(me)
        },
        |i, t, seen| {
            let (t, n) = (t - from, stands_for_it(seen));
            assert!(n <= 1, "player {i} has {n} of the one car at {t} ms");
            if i == 0 {
                assert_eq!(seen.game.map(|g| g[1]), Some(0), "the host's streets told of a player's car at {t} ms");
            }
            traffic[i] |= seen.cars.iter().any(|c| c.0 == TRAFFIC);
            for (moment, have) in at.iter().zip(&mut have) {
                if t <= *moment {
                    have[i] = Some(n);
                }
            }
        },
    );
    assert!(traffic[1] && traffic[2], "the host's streets were told: {traffic:?}");
    for (moment, have) in at.iter().zip(&have) {
        assert_eq!(*have, [Some(1); 3], "by {moment} ms");
    }
}

/// A player at the wheel at `pos`.
fn driving(i: usize, pos: [f32; 3]) -> Me {
    Me { pos, in_vehicle: true, seat: 0, flags: ACT_IN_VEH, ..standing(i) }
}

/// A friend parks beside the host, goes 1.7 km on foot and comes back; the host tells of its streets all along, now and
/// then while another thread has the session.
#[test]
fn a_friends_parked_car_is_one_car_in_all_three_games() {
    let car = lane(1);
    let plays = |i: usize, t: u64| {
        if i != 1 {
            return standing(i);
        }
        if !(3_000..23_500).contains(&t) {
            return driving(i, car);
        }
        // Out beside it, then away and back at 200 m/s.
        let (gone, vel) = match t {
            ..5_000 => (2.0, 0.0),
            5_000..13_500 => (((t - 5_000) as f32 * 0.2).clamp(2.0, 1_700.0), 200.0),
            13_500..15_000 => (1_700.0, 0.0),
            _ => ((1_700.0 - (t - 15_000) as f32 * 0.2).max(2.0), -200.0),
        };
        Me { pos: add(car, [gone, 0.0, 0.0]), vel: [vel, 0.0, 0.0], ..standing(i) }
    };
    one_car_for_all(61, 26_500, plays, &[2_900, 4_900, 14_900, 26_400]);
}

/// A friend parks and stands aside, and the other friend gets in.
#[test]
fn a_car_one_friend_left_and_the_other_took_is_one_car_in_all_three_games() {
    let car = lane(1);
    let plays = |i: usize, t: u64| match i {
        1 if t < 3_000 => driving(i, car),
        1 => Me { pos: add(car, [3.0, 0.0, 0.0]), ..standing(i) },
        2 if t >= 5_000 => driving(i, car),
        _ => standing(i),
    };
    one_car_for_all(67, 10_000, plays, &[2_900, 4_900, 9_900]);
}
