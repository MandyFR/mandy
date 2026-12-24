// What the host's vehicles look like (`leonida-mp`'s `cars.rs`): the engine's side of it, included into `coop.rs`. Written
// for Leonida.
//
// A guest asks for those of the vehicles it hears of ([`say_asks`]), and again for what was lost on the way; the host answers,
// and tells it from then on when one looks otherwise. One that never asks is of an older game, and is told none.
//
// And each player says what the vehicle they are in looks like ([`say_own_look`]): a few times when it changes, and now and
// then for who comes later.

use menyoo_mp_proto::cars::{ASKS_MOST, AsksPacket, CarsPacket, PLAYERS_OWN};

pub(crate) use menyoo_mp_proto::cars::{LookOf, CarLook};

/// So often a guest asks at the most, and says that it takes looks at all.
const LOOKS_ASKED_EVERY_MS: u64 = 60;
const LOOKS_ASKED_ANYWAY_MS: u64 = 4_000;
/// A guest that has not said so for this long is one whose game does not.
/// (Longer than a player is silent before they are taken for gone: what they were told is forgotten with it.)
const LOOKS_TAKEN_FOR_MS: u64 = 25_000;
/// A player's own vehicle: said again this soon after a change, three times in all, and then this often.
const OWN_LOOK_SOON_MS: u64 = 150;
const OWN_LOOK_EVERY_MS: u64 = 4_000;
const OWN_LOOK_CHANGE_SAID: u8 = 3;
/// More vehicles than any host has: nothing more is kept.
const LOOKS_KEPT: usize = 1_000;

struct CarLooks {
    /// For a guest: what was heard, by the host's numbers; what is to be asked for, and when it was last.
    heard: std::collections::BTreeMap<u32, Arc<CarLook>>,
    any_ms: u64,
    to_ask: Vec<LookOf>,
    asked_ms: u64,
    /// For a host: which guests take looks, when they said so last, and what they asked for since it was looked at.
    takes: Vec<(u32, u64, Vec<LookOf>)>,
    /// The vehicle this player is in, how often it is still to be said soon, and when it was last; and the other players'.
    own: Option<CarLook>,
    again: u8,
    said_ms: u64,
    theirs: Vec<(u32, Arc<CarLook>)>,
}

static CAR_LOOKS: Mutex<CarLooks> = Mutex::new(CarLooks {
    heard: std::collections::BTreeMap::new(),
    any_ms: 0,
    to_ask: Vec::new(),
    asked_ms: 0,
    takes: Vec::new(),
    own: None,
    again: 0,
    said_ms: 0,
    theirs: Vec::new(),
});

fn car_looks() -> std::sync::MutexGuard<'static, CarLooks> {
    CAR_LOOKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_COLOURS=0`: what the host's vehicles look like is neither told by this host nor asked for by this guest:
/// each game has them in colours of its own, as before.
pub(crate) fn leonida_looks_are_told() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_COLOURS")
}

/// What the host's vehicle `net_id` looks like, if it was said.
pub(crate) fn leonida_look_of_car(net_id: u32) -> Option<Arc<CarLook>> {
    car_looks().heard.get(&net_id).cloned()
}

/// Whether this host says what its vehicles look like: one that never did sends none, and nothing waits for them.
pub(crate) fn leonida_host_tells_looks() -> bool {
    let all = car_looks();
    all.any_ms != 0 && leonida_looks_are_told() && leonida_far_is_on()
}

/// What of the host's this guest has no word on, the nearest first.
pub(crate) fn leonida_ask_looks(all: impl Iterator<Item = LookOf>) {
    let to_ask = &mut car_looks().to_ask;
    let mut there: std::collections::BTreeSet<LookOf> = to_ask.iter().copied().collect();
    for one in all {
        if to_ask.len() < LOOKS_KEPT && there.insert(one) {
            to_ask.push(one);
        }
    }
}

/// The guests whose games take looks, and what each asked for since the last time.
pub(crate) fn leonida_who_takes_looks() -> Vec<(u32, Vec<LookOf>)> {
    let now_ms = coop_now_ms();
    let mut all = car_looks();
    all.takes.retain(|t| now_ms.saturating_sub(t.1) < LOOKS_TAKEN_FOR_MS);
    all.takes.iter_mut().map(|t| (t.0, std::mem::take(&mut t.2))).collect()
}

/// Tells guest `to`. How many bytes that was; `None`: the session is held by another thread, and nothing was said.
pub(crate) fn leonida_tell_looks(to: u32, cars: &[CarLook]) -> Option<usize> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    if !rt.peers.iter().any(|p| p.peer_id == to) {
        return Some(0);
    }
    let packets: Vec<Vec<u8>> = CarsPacket::of(rt.local_peer_id, cars).iter().map(CarsPacket::encode).collect();
    for packet in &packets {
        send_raw_to_peer_locked(&rt, to, None, packet);
    }
    Some(packets.iter().map(Vec::len).sum())
}

/// As a guest whose host sends it a list of its own: asks for what is missing, and says now and then that it takes looks.
fn say_asks(rt: &CoopRuntime, now_ms: u64) {
    let host = last_named().as_ref().filter(|l| now_ms.saturating_sub(l.at_ms) < NAMED_FOR_MS).map(|l| l.host);
    let told = leonida_looks_are_told() || leonida_clothes_are_told();
    let Some(host) = host.filter(|_| rt.door.is_some() && rt.mode == COOP_MODE_CLIENT && told) else { return };
    let mut all = car_looks();
    let every_ms = if all.to_ask.is_empty() { LOOKS_ASKED_ANYWAY_MS } else { LOOKS_ASKED_EVERY_MS };
    if all.asked_ms != 0 && now_ms.saturating_sub(all.asked_ms) < every_ms {
        return;
    }
    all.asked_ms = now_ms.max(1);
    let some = all.to_ask.len().min(ASKS_MOST);
    let some: Vec<LookOf> = all.to_ask.drain(..some).collect();
    drop(all);
    let packet = AsksPacket { peer_id: rt.local_peer_id, all: some }.encode();
    send_raw_to_peer_locked(rt, host, None, &packet);
}

fn hear_asks(rt: &CoopRuntime, heard: AsksPacket, now_ms: u64) {
    let told = leonida_looks_are_told() || leonida_clothes_are_told();
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) || !told {
        return;
    }
    let mut all = car_looks();
    match all.takes.iter_mut().find(|t| t.0 == heard.peer_id) {
        Some(guest) => {
            guest.1 = now_ms;
            let room = LOOKS_KEPT.saturating_sub(guest.2.len());
            guest.2.extend(heard.all.into_iter().take(room));
        }
        None => all.takes.push((heard.peer_id, now_ms, heard.all)),
    }
}

/// What the vehicle this player is in looks like; its number is of no use to anybody.
pub(crate) fn leonida_say_own_look(look: Option<CarLook>) {
    let look = look.map(|look| CarLook { net_id: PLAYERS_OWN, ..look });
    let mut all = car_looks();
    // (Dirt comes little by little: it goes with the next word.)
    let bare = |look: &Option<CarLook>| look.clone().map(|look| CarLook { dirt: None, ..look });
    if look.is_some() && bare(&look) != bare(&all.own) {
        all.again = OWN_LOOK_CHANGE_SAID;
    }
    all.own = look;
}

/// What the vehicle player `peer_id` is in looks like, by their own word.
pub(crate) fn leonida_look_of_theirs(peer_id: u32) -> Option<Arc<CarLook>> {
    car_looks().theirs.iter().find(|t| t.0 == peer_id).map(|t| Arc::clone(&t.1))
}

fn say_own_look(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() || !leonida_looks_are_told() {
        return;
    }
    let mut all = car_looks();
    all.theirs.retain(|t| rt.peers.iter().any(|p| p.peer_id == t.0));
    let every_ms = if all.again > 0 { OWN_LOOK_SOON_MS } else { OWN_LOOK_EVERY_MS };
    let Some(own) = all.own.clone().filter(|_| now_ms.saturating_sub(all.said_ms) >= every_ms) else { return };
    (all.again, all.said_ms) = (all.again.saturating_sub(1), now_ms);
    drop(all);
    for packet in CarsPacket::of(rt.local_peer_id, &[own]) {
        send_raw_to_all_locked(rt, &packet.encode());
    }
}

/// A player's own vehicle; a direct host tells the others.
fn hear_own_look(rt: &CoopRuntime, heard: &CarsPacket, passes_on: bool) {
    let from = heard.host_peer_id;
    if rt.peers.iter().all(|p| p.peer_id != from) || !leonida_looks_are_told() {
        return;
    }
    if passes_on {
        for other in rt.peers.iter().filter(|o| o.peer_id != from) {
            send_udp_locked(rt, &heard.encode(), other.addr);
        }
    }
    let mut all = car_looks();
    all.theirs.retain(|t| t.0 != from);
    all.theirs.extend(heard.cars.first().map(|car| (from, Arc::new(car.clone()))));
}

fn hear_cars(rt: &CoopRuntime, heard: CarsPacket, passes_on: bool, now_ms: u64) {
    if heard.cars.iter().any(|car| car.net_id == PLAYERS_OWN) {
        // (It goes alone.)
        if heard.cars.len() == 1 {
            hear_own_look(rt, &heard, passes_on);
        }
        return;
    }
    let told = leonida_looks_are_told() && leonida_far_is_on();
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !told {
        return;
    }
    let mut all = car_looks();
    all.any_ms = now_ms.max(1);
    for car in heard.cars {
        if all.heard.len() < LOOKS_KEPT || all.heard.contains_key(&car.net_id) {
            all.heard.insert(car.net_id, Arc::new(car));
        }
    }
}

/// With each list of the host's: of vehicles that are on it no more nothing is kept, and nobody is asked for who is not.
fn keep_looks_of(vehicles: &[u32], people: &[u32]) {
    let there: std::collections::BTreeSet<u32> = vehicles.iter().copied().collect();
    let on_foot: std::collections::BTreeSet<u32> = people.iter().copied().collect();
    let mut all = car_looks();
    all.heard.retain(|id, _| there.contains(id));
    all.to_ask.retain(|one| there.contains(&one.net_id) || one.seat.is_none() && on_foot.contains(&one.net_id));
}

/// The session is over.
fn forget_car_looks() {
    let mut all = car_looks();
    all.heard.clear();
    all.to_ask.clear();
    all.takes.clear();
    all.theirs.clear();
    (all.any_ms, all.asked_ms, all.own, all.again, all.said_ms) = (0, 0, None, 0, 0);
}

/// For the tests of what a guest does with it, and of what a host is asked.
#[cfg(test)]
pub(crate) fn leonida_look_for_tests(car: CarLook) {
    let mut all = car_looks();
    all.any_ms = coop_now_ms().max(1);
    all.heard.insert(car.net_id, Arc::new(car));
}

#[cfg(test)]
pub(crate) fn leonida_their_look_for_tests(peer_id: u32, car: CarLook) {
    let mut all = car_looks();
    all.theirs.retain(|t| t.0 != peer_id);
    all.theirs.push((peer_id, Arc::new(car)));
}

#[cfg(test)]
pub(crate) fn leonida_asked_for_tests() -> Vec<LookOf> {
    car_looks().to_ask.clone()
}

#[cfg(test)]
pub(crate) fn leonida_forget_looks_for_tests() {
    forget_car_looks();
    forget_clothes();
}
