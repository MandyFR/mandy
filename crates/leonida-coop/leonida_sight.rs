// The host's streets for each guest on their own: the session's side of `leonida_far.rs`, included into `coop.rs`. Written
// for Leonida.
//
// The engine sends one list to whoever is within 140 m of the host, of what is within 100 m of the middle between the two.
// A guest whose game says so has their own instead: what they can see from where they stand,
// each thing as often as it matters to them, and once a second all of it by number (`named.rs`). An older game goes on
// getting what it got, packet for packet.

use menyoo_mp_proto::turned::{TURNED_MOST, Turned, TurnedPacket};
use menyoo_mp_proto::named::{COLOURS_MOST, ColoursPacket, Long, NamedPacket, RoomPacket, WHOLE};

pub(crate) use menyoo_mp_proto::named::CarColours;

/// The streets around a guest are the host's while they are this near each other, and until they are that far, in metres
/// on the map: how high the one flies over the other does not count, up to [`SHARED_HEIGHT_M`].
const SHARED_WITHIN_M: f32 = 200.0;
const SHARED_UNTIL_M: f32 = 235.0;
const SHARED_HEIGHT_M: f32 = 400.0;

/// `LEONIDA_ONLINE_FAR=0`: a guest gets the host's cars and people as from an older engine, and a host sends them so.
pub(crate) fn leonida_far_is_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let off = std::env::var("LEONIDA_ONLINE_FAR").is_ok_and(|v| v.trim() == "0");
        if off {
            tracing::info!("online: the host's streets go as from an older engine (LEONIDA_ONLINE_FAR=0)");
        }
        !off
    })
}

/// How many of a host's things each player's game has room for, this PC's own among them, and when that was said last.
struct Rooms {
    own: u16,
    said: u16,
    said_ms: u64,
    others: Vec<(u32, u16)>,
}

static ROOMS: Mutex<Rooms> = Mutex::new(Rooms { own: 0, said: 0, said_ms: 0, others: Vec::new() });
const ROOM_EVERY_MS: u64 = 2_000;

fn rooms() -> std::sync::MutexGuard<'static, Rooms> {
    ROOMS.lock().unwrap_or_else(|e| e.into_inner())
}

/// How many of a host's cars and people this game has room for; 0: it takes them as older engines send them.
pub(crate) fn leonida_say_streets(things: u16) {
    rooms().own = things;
}

/// The same for a game that takes all its host has (`leonida_all.rs`): how many vehicles and how many people.
pub(crate) fn leonida_say_room_for_all(vehicles: usize, people: usize) {
    rooms().own = RoomPacket::all(0, vehicles, people).things;
}

/// The same that player `peer_id` said, 0 while they have not.
fn streets_of(peer_id: u32) -> u16 {
    rooms().others.iter().find(|r| r.0 == peer_id).map_or(0, |r| r.1)
}

/// Says it, when it is time. In a session with a door only: an older engine has no use for the packet.
fn say_room(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() {
        return;
    }
    let mut rooms = rooms();
    rooms.others.retain(|r| rt.peers.iter().any(|p| p.peer_id == r.0));
    let due = now_ms.saturating_sub(rooms.said_ms) >= ROOM_EVERY_MS;
    if !due || rooms.own == 0 && rooms.said == 0 {
        return;
    }
    (rooms.said, rooms.said_ms) = (rooms.own, now_ms);
    let packet = RoomPacket { peer_id: rt.local_peer_id, things: rooms.own };
    drop(rooms);
    send_raw_to_all_locked(rt, &packet.encode());
}

fn hear_room(rt: &CoopRuntime, heard: RoomPacket) {
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) {
        return;
    }
    let mut rooms = rooms();
    rooms.others.retain(|r| r.0 != heard.peer_id);
    rooms.others.push((heard.peer_id, heard.things));
}

/// Whether player `id` has a list of their own. In a mission of the host's everybody gets the engine's, with its cast.
fn has_own_list(rt: &CoopRuntime, id: u32) -> bool {
    leonida_far_is_on()
        && rt.door.is_some()
        && !(story_sync_enabled() && rt.story.active)
        && proximity_traffic_sync_enabled()
        && streets_of(id) != 0
}

/// A guest who has a list of their own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FarGuest {
    pub(crate) id: u32,
    pub(crate) at: [f32; 3],
    /// How many things their game has room for.
    pub(crate) room: usize,
    /// How many vehicles and people, of one that takes all.
    pub(crate) all: Option<(usize, usize)>,
}

/// Those of this session, for its host. `None`: the session is held by another thread.
pub(crate) fn leonida_far_guests() -> Option<Vec<FarGuest>> {
    if !is_world_sync_authority() || COOP_PEER_COUNT.load(Ordering::Relaxed) == 0 {
        return Some(Vec::new());
    }
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let there = |p: &&RemotePeer| p.has_valid_pose && has_own_list(&rt, p.peer_id);
    let guest = |p: &RemotePeer| FarGuest {
        id: p.peer_id,
        at: if p.in_vehicle { p.interp_veh_pos } else { p.interp_pos },
        room: usize::from(streets_of(p.peer_id)),
        all: RoomPacket { peer_id: p.peer_id, things: streets_of(p.peer_id) }.of_all().filter(|_| crate::hook::leonida_all_is_told()),
    };
    Some(rt.peers.iter().filter(there).map(guest).collect())
}

/// How the line is, for a host. `None`: the session is held by another thread.
pub(crate) fn leonida_line() -> Option<crate::hook::LineNow> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let of = |n: fn(&RemotePeer) -> u32| rt.peers.iter().map(|p| u64::from(n(p))).sum();
    Some(crate::hook::LineNow { rtt_ms: rt.last_rtt_ms, came: of(|p| p.rx_expected), lost: of(|p| p.rx_lost), guests_say: guests_say_it_is_full(&rt, coop_now_ms()) })
}

/// Who is reached through the relay alone, for a host.
pub(crate) fn leonida_by_relay() -> Vec<u32> {
    let Ok(rt) = COOP_RUNTIME.try_lock() else { return Vec::new() };
    if rt.relay_addr.is_none() || rt.room_code.is_zero() {
        return Vec::new();
    }
    rt.peers.iter().filter(|p| !p.direct_verified).map(|p| p.peer_id).collect()
}

/// Where the other players are.
pub(crate) fn leonida_players_places() -> Vec<[f32; 3]> {
    let Ok(rt) = COOP_RUNTIME.try_lock() else { return Vec::new() };
    let at = |p: &RemotePeer| if p.in_vehicle { p.interp_veh_pos } else { p.interp_pos };
    rt.peers.iter().filter(|p| p.has_valid_pose).map(at).collect()
}

/// Whether the streets around a guest at `at` are those of the host at `host`, as they were before.
pub(crate) fn streets_are_shared(host: [f32; 3], at: [f32; 3], were: bool) -> bool {
    let apart = (host[0] - at[0]).hypot(host[1] - at[1]);
    let (near_m, high_m) = if were { (SHARED_UNTIL_M, SHARED_HEIGHT_M + 50.0) } else { (SHARED_WITHIN_M, SHARED_HEIGHT_M) };
    apart <= near_m && (host[2] - at[2]).abs() <= high_m
}

/// What one guest is told at one moment.
#[derive(Clone, Debug, Default)]
pub(crate) struct StreetNews {
    /// The time the places in it are of, on the session's clock; that of this update, if it is not said.
    pub(crate) read_ms: Option<u32>,
    pub(crate) cars: Vec<WorldSyncEntity>,
    pub(crate) people: Vec<WorldSyncEntity>,
    /// Said until it came: how a car was harmed. And once: how somebody is, which is said again anyway.
    pub(crate) harm: Vec<(u32, VehDamageSnapshot)>,
    pub(crate) states: Vec<WorldNpcCombatStateCmd>,
    /// How some of their vehicles are turned, that are not flat or were not (`leonida_leans.rs`).
    pub(crate) turned: Vec<(u32, [f32; 2])>,
    /// Those of `cars` whose speed was worked out from their way: they say nothing of the time their places are of.
    pub(crate) by_their_way: Vec<u32>,
    /// The colours of cars they get for the first time, a few times over.
    pub(crate) colours: Vec<CarColours>,
    /// Everything they are to have, when it is time to say it: the cars, the people, and whether the streets are shared.
    pub(crate) named: Option<(Vec<u32>, Vec<u32>, bool)>,
    /// With that: how far around them nothing of each sort was left out, in metres (`leonida_far.rs`).
    pub(crate) reach: [f32; 4],
    /// For a guest that takes all: around which point, and how far, what stands is the host's.
    pub(crate) stands: Option<([i32; 2], u16)>,
}

/// The session's clock, as a packet has it.
pub(crate) fn leonida_now_ms() -> u32 {
    coop_now_ms() as u32
}

/// Tells guest `to`. How many bytes that was; `None`: the session is held by another thread, and nothing was said.
pub(crate) fn leonida_tell_streets(to: u32, news: &StreetNews) -> Option<usize> {
    static SEQ: AtomicU16 = AtomicU16::new(0);
    let mut rt = COOP_RUNTIME.try_lock().ok()?;
    let (me, now_ms) = (rt.local_peer_id, news.read_ms.unwrap_or_else(leonida_now_ms));
    if !rt.peers.iter().any(|p| p.peer_id == to) {
        return Some(0);
    }
    let says = !news.cars.is_empty() || !news.people.is_empty();
    let at_ms = if says && news.read_ms.is_none() {
        let own_speed = |c: &&WorldSyncEntity| !news.by_their_way.contains(&c.net_id);
        let tell: Vec<WorldSyncEntity> = news.cars.iter().filter(own_speed).copied().collect();
        moment_of_the_streets(&mut rt, now_ms, &tell)
    } else {
        now_ms
    };
    drop(rt);
    let at_ms = after_the_last(to, at_ms);
    let mut packets = if says { menyoo_mp_proto::streets::encode(me, &news.cars, &news.people, at_ms) } else { Vec::new() };
    let with_places = packets.len();
    if let Some((vehicles, people, shares)) = news.named.clone() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let reach = news.reach.map(|m| if m < f32::from(WHOLE) { m as u16 } else { WHOLE });
        let list = NamedPacket { host_peer_id: me, seq, shares, reach, vehicles, people, long: None };
        match news.stands {
            Some((centre, stands_m)) => packets.extend(list.in_parts(centre, stands_m).iter().map(NamedPacket::encode)),
            None => packets.push(list.encode()),
        }
    }
    // (With each list, be there none: the guest knows by it that this host says how they are turned.)
    if leans_are_told() && (!news.turned.is_empty() || news.named.is_some()) {
        let things: Vec<Turned> = news.turned.iter().map(|&(net_id, lean)| Turned { net_id, lean }).collect();
        let of = |things: &[Turned]| TurnedPacket { host_peer_id: me, at_ms: now_ms, things: things.to_vec() }.encode();
        if things.is_empty() { packets.push(of(&[])) } else { packets.extend(things.chunks(TURNED_MOST).map(of)) }
    }
    packets.extend(news.colours.chunks(COLOURS_MOST).map(|cars| ColoursPacket { host_peer_id: me, cars: cars.to_vec() }.encode()));
    packets.extend(news.states.iter().map(|s| {
        let kind = CoopEventKind::WorldNpcCombatState {
            net_ent_id: s.net_ent_id,
            weapon_hash: s.weapon_hash,
            health_pct: s.health_pct,
            flags: s.flags,
            outfit_hash: s.outfit_hash,
        };
        CoopEvent { peer_id: me, kind }.encode()
    }));
    // (The packing took the longest: the title's thread, which wants the session at every picture, has it meanwhile.)
    let (mut bytes, mut sent) = (0, 0);
    for packet in &packets {
        let Ok(rt) = COOP_RUNTIME.try_lock() else { break };
        bytes += packet.len();
        sent += 1;
        send_raw_to_peer_locked(&rt, to, None, packet);
    }
    // (Those that went count, though the rest is said again.)
    if with_places != 0 {
        note_sent(to, at_ms, with_places.min(sent));
    }
    if sent < packets.len() {
        return None;
    }
    if news.harm.is_empty() && bytes == 0 {
        return Some(0);
    }
    let mut rt = COOP_RUNTIME.try_lock().ok()?;
    for (net_ent_id, snap) in &news.harm {
        let kind = CoopEventKind::VehDamage {
            net_ent_id: *net_ent_id,
            doors_broken_mask: snap.doors_broken_mask,
            doors_open_mask: snap.doors_open_mask,
            windows_broken_mask: snap.windows_broken_mask,
            lights_state_mask: snap.lights_state_mask,
            tire_burst_mask: snap.tire_burst_mask,
            damage_flags: snap.damage_flags,
        };
        let packet = CoopEvent { peer_id: me, kind }.encode();
        let said = rt.peers.iter().find(|p| p.peer_id == to).and_then(|p| {
            let mut sure = p.sure.borrow_mut();
            if let Some(new) = MycpPacket::decode(&packet) {
                sure.forget(|old| replaces(&new, old));
            }
            sure.say((me, to), &packet, now_ms, HIT_LIVES_MS)
        });
        let packet = said.unwrap_or(packet);
        bytes += packet.len();
        send_raw_to_peer_locked(&rt, to, None, &packet);
    }
    if bytes > 0 {
        rt.world_sync_active = true;
        COOP_WORLD_SYNC_ACTIVE.store(true, Ordering::Release);
    }
    Some(bytes)
}

/// The last list of the host's, for a guest: its number, when it came, and what is on it.
struct LastNamed {
    host: u32,
    seq: u16,
    at_ms: u64,
    news: bool,
    vehicles: Vec<u32>,
    people: Vec<u32>,
    reach: [u16; 4],
    long: Option<Long>,
}

/// The parts that came of a long list, until all did.
static PARTS: Mutex<Vec<NamedPacket>> = Mutex::new(Vec::new());

/// The whole list, once `heard` was the last part of it that was missing. A newer one begins anew.
fn whole_list(heard: NamedPacket) -> Option<NamedPacket> {
    let Some(long) = heard.long else { return Some(heard) };
    let mut parts = PARTS.lock().unwrap_or_else(|e| e.into_inner());
    let of = |p: &NamedPacket| (p.host_peer_id, p.seq, p.long.map_or(0, |l| l.parts));
    parts.retain(|p| of(p) == of(&heard) && p.long.is_some_and(|l| l.part != long.part));
    parts.push(heard);
    if parts.len() < usize::from(long.parts) {
        return None;
    }
    let mut all = parts.pop()?;
    for part in parts.drain(..) {
        all.vehicles.extend(part.vehicles);
        all.people.extend(part.people);
    }
    Some(all)
}

static LAST_NAMED: Mutex<Option<LastNamed>> = Mutex::new(None);
/// So long after the last list the host is taken for one who sends none: before the streets are the guest's own again, for a
/// host that begins a mission sends the engine's from then on.
const NAMED_FOR_MS: u64 = HOST_TRAFFIC_FOR_MS - 1_000;

fn last_named() -> std::sync::MutexGuard<'static, Option<LastNamed>> {
    LAST_NAMED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The host said what this guest is to have, and whose the streets around them are.
fn hear_named(rt: &CoopRuntime, heard: NamedPacket, now_ms: u64) {
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !leonida_far_is_on() {
        return;
    }
    let mut last = last_named();
    let old = last.as_ref().is_some_and(|l| l.host == heard.host_peer_id && heard.seq.wrapping_sub(l.seq) >= 0x8000);
    if old {
        return;
    }
    let Some(heard) = whole_list(heard) else { return };
    let NamedPacket { host_peer_id: host, seq, shares, reach, vehicles, people, long } = heard;
    *last = Some(LastNamed { host, seq, at_ms: now_ms, news: true, vehicles, people, reach, long });
    drop(last);
    let shares = shares && proximity_traffic_sync_enabled();
    LEONIDA_HOST_TRAFFIC_MS.store(if shares { now_ms.max(1) } else { 0 }, Ordering::Relaxed);
    LEONIDA_HOST_SAYS_NOBODY.store(false, Ordering::Relaxed);
}

/// The colours the host said of the cars on its list, by number.
static CAR_COLOURS: Mutex<std::collections::BTreeMap<u32, [Option<[u8; 3]>; 2]>> = Mutex::new(std::collections::BTreeMap::new());

fn car_colours() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<u32, [Option<[u8; 3]>; 2]>> {
    CAR_COLOURS.lock().unwrap_or_else(|e| e.into_inner())
}

fn hear_colours(rt: &CoopRuntime, heard: ColoursPacket) {
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !leonida_far_is_on() {
        return;
    }
    let mut all = car_colours();
    // (Those of cars that are on no list any more go with the next one.)
    if all.len() < 1_000 {
        all.extend(heard.cars.into_iter().map(|c| (c.net_id, c.colours)));
    }
}

/// `LEONIDA_ONLINE_LEANS=0`: how the host's vehicles are turned is not told by this host, nor heard by this guest.
fn leans_are_told() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_LEANS")
}

/// How the host's vehicles are turned: when the host said anything of it last, and by number its time of it and the two
/// angles.
struct Leans {
    heard_ms: u64,
    all: std::collections::BTreeMap<u32, (u32, [f32; 2])>,
}

static LEANS: Mutex<Leans> = Mutex::new(Leans { heard_ms: 0, all: std::collections::BTreeMap::new() });

fn leans() -> std::sync::MutexGuard<'static, Leans> {
    LEANS.lock().unwrap_or_else(|e| e.into_inner())
}

fn hear_turned(rt: &CoopRuntime, heard: TurnedPacket, now_ms: u64) {
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !leonida_far_is_on() || !leans_are_told() {
        return;
    }
    let mut leans = leans();
    leans.heard_ms = now_ms.max(1);
    for one in heard.things {
        let old = leans.all.get(&one.net_id).is_some_and(|was| (heard.at_ms.wrapping_sub(was.0) as i32) < 0);
        if !old && (leans.all.len() < 1_000 || leans.all.contains_key(&one.net_id)) {
            leans.all.insert(one.net_id, (heard.at_ms, one.lean));
        }
    }
}

/// How the host's vehicle `net_id` is turned, its nose up and its roll in degrees: flat, if nothing else was said. `None`:
/// this host does not say it.
pub(crate) fn leonida_lean_of(net_id: u32) -> Option<[f32; 2]> {
    let leans = leans();
    let said = leans.heard_ms != 0 && coop_now_ms().saturating_sub(leans.heard_ms) < NAMED_FOR_MS;
    said.then(|| leans.all.get(&net_id).map_or([0.0; 2], |one| one.1))
}

/// The colours the host's car `net_id` has, if they were said.
pub(crate) fn leonida_colours_of(net_id: u32) -> Option<[Option<[u8; 3]>; 2]> {
    car_colours().get(&net_id).copied()
}

/// For a guest: where the host is.
pub(crate) fn leonida_hosts_place() -> Option<[f32; 3]> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let host = rt.peers.iter().find(|p| p.peer_id == rt.host_peer_id && p.has_valid_pose)?;
    Some(if host.in_vehicle { host.interp_veh_pos } else { host.interp_pos })
}

/// For a guest: whether the host sends them a list of their own.
pub(crate) fn leonida_named_by_the_host() -> bool {
    current_mode() == COOP_MODE_CLIENT
        && last_named().as_ref().is_some_and(|l| coop_now_ms().saturating_sub(l.at_ms) < NAMED_FOR_MS)
}

/// How far around this guest nothing of the host's was left out of the last list, in metres, by sort.
pub(crate) fn leonida_told_until() -> Option<[f32; 4]> {
    last_named().as_ref().map(|l| l.reach.map(|m| if m == WHOLE { f32::INFINITY } else { f32::from(m) }))
}

/// Of a host that tells all: around which point of the map, and how far, what stands is the host's.
pub(crate) fn leonida_told_all() -> Option<([f32; 2], f32)> {
    let long = last_named().as_ref()?.long?;
    Some((long.centre.map(|m| m as f32), f32::from(long.stands_m)))
}

/// What of the host's streets is kept of all that comes between two updates of this game, at the most: as much as a host
/// tells one guest in all. Two of its words at once to a game that was slow were more than the engine's 128 already, and what
/// was left out, a parked car, was said again seconds later.
const STREETS_AT_ONCE: usize = 1_024;

fn streets_at_once() -> usize {
    let all = leonida_far_is_on() && crate::hook::leonida_all_is_told();
    if all { STREETS_AT_ONCE } else { WORLD_SYNC_MAX_TOTAL }
}

/// Puts what `came` to what is `there` already, the newest word of each. How many there was no room for.
fn merge_streets(there: &mut Vec<WorldSyncEntity>, came: Vec<WorldSyncEntity>, most: usize) -> usize {
    let mut lost = 0;
    for one in came {
        if let Some(is) = there.iter_mut().find(|x| (x.is_veh, x.net_id) == (one.is_veh, one.net_id)) {
            *is = one;
        } else if there.len() < most {
            there.push(one);
        } else {
            lost += 1;
        }
    }
    lost
}

/// Says that some were left out, every ten seconds at the most, all since the last time together.
fn say_lost_streets(lost: usize, now_ms: u64) {
    static LOST: AtomicU64 = AtomicU64::new(0);
    static SAID_MS: AtomicU64 = AtomicU64::new(0);
    if lost == 0 {
        return;
    }
    let all = LOST.fetch_add(lost as u64, Ordering::Relaxed) + lost as u64;
    if now_ms.saturating_sub(SAID_MS.load(Ordering::Relaxed)) >= 10_000 {
        SAID_MS.store(now_ms, Ordering::Relaxed);
        LOST.store(0, Ordering::Relaxed);
        let most = streets_at_once();
        tracing::warn!("online: {all} of the host's cars and people were left out: more than {most} came between two updates");
    }
}

/// The cars and people on the last list, once.
pub(crate) fn leonida_take_named() -> Option<(Vec<u32>, Vec<u32>)> {
    let mut last = last_named();
    let last = last.as_mut()?;
    if !std::mem::take(&mut last.news) {
        return None;
    }
    car_colours().retain(|id, _| last.vehicles.contains(id));
    leans().all.retain(|id, _| last.vehicles.contains(id));
    Some((last.vehicles.clone(), last.people.clone()))
}

fn forget_named() {
    car_colours().clear();
    forget_street_paths();
    *leans() = Leans { heard_ms: 0, all: std::collections::BTreeMap::new() };
    *last_named() = None;
    PARTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// A list the host sent, for the tests of what a guest does with it.
#[cfg(test)]
pub(crate) fn leonida_named_for_tests(vehicles: &[u32], people: &[u32]) {
    let (at_ms, vehicles, people) = (coop_now_ms(), vehicles.to_vec(), people.to_vec());
    *last_named() = Some(LastNamed { host: 1, seq: 1, at_ms, news: true, vehicles, people, reach: [WHOLE; 4], long: None });
}

/// That list was one of all there is.
#[cfg(test)]
pub(crate) fn leonida_told_all_for_tests(centre: [i32; 2], stands_m: u16) {
    last_named().as_mut().unwrap().long = Some(Long { part: 0, parts: 1, centre, stands_m });
}

#[cfg(test)]
pub(crate) fn leonida_colours_for_tests(net_id: u32, colours: [Option<[u8; 3]>; 2]) {
    car_colours().insert(net_id, colours);
}

#[cfg(test)]
pub(crate) fn leonida_lean_for_tests(net_id: u32, lean: [f32; 2]) {
    let mut leans = leans();
    leans.heard_ms = coop_now_ms().max(1);
    leans.all.insert(net_id, (1, lean));
}

#[cfg(test)]
pub(crate) fn leonida_forget_named_for_tests() {
    forget_named();
}

#[cfg(test)]
mod leonida_sight_tests {
    use super::*;

    #[test]
    fn the_streets_are_shared_by_the_map_and_do_not_come_and_go_at_the_edge() {
        let host = [1_000.0, 500.0, 20.0];
        let at = |x: f32, z: f32| [1_000.0 + x, 500.0, 20.0 + z];
        assert!(streets_are_shared(host, at(190.0, 0.0), false) && !streets_are_shared(host, at(210.0, 0.0), false));
        assert!(streets_are_shared(host, at(230.0, 0.0), true) && !streets_are_shared(host, at(240.0, 0.0), true));
        // Over the same street in two aircraft, or one in the air and one on the ground.
        assert!(streets_are_shared(host, at(50.0, 300.0), false));
        assert!(!streets_are_shared(host, at(50.0, 900.0), true));
    }
}
