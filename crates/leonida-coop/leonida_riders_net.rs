// Who sits in the host's cars (`leonida-mp`'s `riders.rs`): the engine's side of it, included into `coop.rs`. Written for
// Leonida.
//
// The host looks at its cars now and then (`leonida_drivers.rs`) and gives the whole list here; what is new or other on it is
// said as often as anything that changed ([`Said`]), all of it in one packet, and everything again every three seconds, to all
// guests alike. Who is dead in them is looked at oftener and said the same way, and with nobody dead that is said every three
// seconds as well: a guest that hears nothing of it has an older host.

pub(crate) use menyoo_mp_proto::riders::{Rider, Riders, number_of};
use menyoo_mp_proto::riders::{DeadRidersPacket, RidersPacket};

const RIDERS_AGAIN_MS: u64 = 3_000;
/// That nobody is in a car any more is said for as long as a guest may be cut off, 24 s, and once more.
const NOBODY_SAID_FOR_MS: u64 = 27_000;
/// A word of the host's holds for this long: it comes again five times within it.
const RIDERS_HOLD_MS: u64 = 15_000;
const RIDERS_KEPT: usize = 1_000;

/// One of this host's cars: who sits in it, whether that is another than was said, and when that was.
struct SaidRiders {
    all: Vec<Rider>,
    changed: bool,
    when: Said,
}

/// One of the host's, for a guest: the host's time of the word, when it was heard, and who sits in it.
struct HeardRiders {
    at_ms: u32,
    heard_ms: u64,
    all: Vec<Rider>,
}

/// The same of who is dead in one: which seats, a bit each.
struct SaidDead {
    seats: u16,
    changed: bool,
    when: Said,
}

/// Somebody who is hurt in one: how much is left of them, how often that was said, and when first and last. Each goes in a
/// packet of their own.
struct SaidHurt {
    left: u16,
    times: u8,
    since_ms: u64,
    said_ms: u64,
}

impl SaidHurt {
    fn is_due(&mut self, now_ms: u64, room: &Room) -> bool {
        if self.times == 0 {
            self.since_ms = now_ms;
        }
        let since_ms = now_ms.saturating_sub(self.said_ms);
        let again = || match SAID_AGAIN_AFTER_MS.get(usize::from(self.times) - 1) {
            Some(after_ms) => now_ms >= self.since_ms + after_ms,
            None => since_ms >= RIDERS_AGAIN_MS,
        };
        let due = self.times == 0 || again() && room.is_for(since_ms);
        if due {
            (self.times, self.said_ms) = (self.times.saturating_add(1), now_ms);
        }
        due
    }
}

struct AllRiders {
    own: std::collections::BTreeMap<u32, SaidRiders>,
    hosts: std::collections::BTreeMap<u32, HeardRiders>,
    own_dead: std::collections::BTreeMap<u32, SaidDead>,
    /// Who is hurt in one, by the number of each ([`number_of`]): the hundredths of their health that are left.
    own_hurt: std::collections::BTreeMap<u32, SaidHurt>,
    /// When anything of the dead was said last; 0: never.
    dead_said_ms: u64,
    /// By car: the host's time of the word, when it was heard, and the seats.
    hosts_dead: std::collections::BTreeMap<u32, (u32, u64, u16)>,
    /// When the host said anything of them last.
    dead_heard_ms: Option<u64>,
}

static ALL_RIDERS: Mutex<AllRiders> = Mutex::new(AllRiders {
    own: std::collections::BTreeMap::new(),
    hosts: std::collections::BTreeMap::new(),
    own_dead: std::collections::BTreeMap::new(),
    own_hurt: std::collections::BTreeMap::new(),
    dead_said_ms: 0,
    hosts_dead: std::collections::BTreeMap::new(),
    dead_heard_ms: None,
});

fn all_riders() -> std::sync::MutexGuard<'static, AllRiders> {
    ALL_RIDERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Every car of this host's that somebody sits in.
pub(crate) fn leonida_say_riders(now: Vec<Riders>) {
    let own = &mut all_riders().own;
    own.iter_mut().filter(|(id, was)| !was.all.is_empty() && now.iter().all(|car| car.net_id != **id)).for_each(|(_, was)| {
        (was.all, was.changed) = (Vec::new(), true);
    });
    for car in now {
        let was = own.entry(car.net_id).or_insert_with(|| SaidRiders { all: Vec::new(), changed: true, when: Said::NEVER });
        if was.all != car.all {
            (was.all, was.changed) = (car.all, true);
        }
    }
}

/// Who sits in the host's car `net_id`, by its last word. `None`: it says nothing of it.
pub(crate) fn leonida_riders_of(net_id: u32) -> Option<Vec<Rider>> {
    let now_ms = coop_now_ms();
    all_riders().hosts.get(&net_id).filter(|car| now_ms.saturating_sub(car.heard_ms) < RIDERS_HOLD_MS).map(|car| car.all.clone())
}

/// Whether this host says who sits in its cars.
pub(crate) fn leonida_host_tells_riders() -> bool {
    let now_ms = coop_now_ms();
    all_riders().hosts.values().any(|car| now_ms.saturating_sub(car.heard_ms) < RIDERS_HOLD_MS)
}

/// Every car of this host's in which somebody is dead, and in which seats.
pub(crate) fn leonida_say_dead_riders(now: &[(u32, u16)]) {
    let own = &mut all_riders().own_dead;
    own.iter_mut().filter(|(id, was)| was.seats != 0 && now.iter().all(|car| car.0 != **id)).for_each(|(_, was)| {
        (was.seats, was.changed) = (0, true);
    });
    for (net_id, seats) in now {
        let was = own.entry(*net_id).or_insert(SaidDead { seats: 0, changed: true, when: Said::NEVER });
        if was.seats != *seats {
            (was.seats, was.changed) = (*seats, true);
        }
    }
}

/// Who is hurt in this host's cars, by the number of each, and how many hundredths of their health are left. It goes the way
/// that of somebody on foot does: an older guest knows nobody of that number.
pub(crate) fn leonida_say_hurt_riders(now: &[(u32, u8)]) {
    let own = &mut all_riders().own_hurt;
    own.iter_mut().filter(|(id, was)| was.left != 100 && now.iter().all(|one| one.0 != **id)).for_each(|(_, was)| {
        (was.left, was.times) = (100, 0);
    });
    for (number, left) in now {
        let was = own.entry(*number).or_insert(SaidHurt { left: 100, times: 0, since_ms: 0, said_ms: 0 });
        if was.left != u16::from(*left) {
            (was.left, was.times) = (u16::from(*left), 0);
        }
    }
}

/// Who is dead in the host's cars, by its last words: which seats of which. `None`: it does not say.
pub(crate) fn leonida_dead_riders() -> Option<std::collections::BTreeMap<u32, u16>> {
    let now_ms = coop_now_ms();
    let lately = |ms: u64| now_ms.saturating_sub(ms) < RIDERS_HOLD_MS;
    let all = all_riders();
    all.dead_heard_ms.filter(|ms| lately(*ms))?;
    Some(all.hosts_dead.iter().filter(|(_, d)| d.2 != 0 && lately(d.1)).map(|(id, d)| (*id, d.2)).collect())
}

/// Nothing is heard of the host: its words of them are no older for that (`leonida_cut.rs`).
fn hold_the_riders(by_ms: u64) {
    let mut all = all_riders();
    all.hosts.values_mut().for_each(|car| car.heard_ms += by_ms);
    all.hosts_dead.values_mut().for_each(|car| car.1 += by_ms);
    if let Some(ms) = &mut all.dead_heard_ms {
        *ms += by_ms;
    }
}

/// The session is over.
fn forget_riders() {
    let mut all = all_riders();
    all.own.clear();
    all.hosts.clear();
    all.own_dead.clear();
    all.own_hurt.clear();
    all.hosts_dead.clear();
    (all.dead_said_ms, all.dead_heard_ms) = (0, None);
}

/// Says it, when it is time, to the guests that have a list of their own: an older engine has no use for the packet.
fn say_riders(rt: &CoopRuntime, now_ms: u64) {
    let guests: Vec<u32> = rt.peers.iter().map(|p| p.peer_id).filter(|id| has_own_list(rt, *id)).collect();
    if rt.mode != COOP_MODE_HOST || guests.is_empty() {
        return;
    }
    let mut all = all_riders();
    let mut room = room_to_say_again(now_ms);
    let (mut due, mut dead) = (Vec::new(), Vec::new());
    all.own.retain(|net_id, car| {
        if car.when.is_due(car.changed, RIDERS_AGAIN_MS, now_ms, &room) {
            car.changed = false;
            due.push(Riders { net_id: *net_id, all: car.all.clone() });
        }
        car.changed || !car.all.is_empty() || !car.when.is_older_than(NOBODY_SAID_FOR_MS, now_ms)
    });
    room.takes(usize::from(!due.is_empty()));
    all.own_dead.retain(|net_id, car| {
        if car.when.is_due(car.changed, RIDERS_AGAIN_MS, now_ms, &room) {
            car.changed = false;
            dead.push((*net_id, car.seats));
        }
        car.changed || car.seats != 0 || !car.when.is_older_than(NOBODY_SAID_FOR_MS, now_ms)
    });
    room.takes(usize::from(!dead.is_empty()));
    let mut hurt = Vec::new();
    all.own_hurt.retain(|number, one| {
        if one.left != 100 && one.is_due(now_ms, &room) {
            room.takes(1);
            hurt.push((*number, one.left as u8));
        }
        one.left != 100
    });
    drop(room);
    let says_dead = !dead.is_empty() || all.dead_said_ms == 0 || now_ms.saturating_sub(all.dead_said_ms) >= RIDERS_AGAIN_MS;
    if says_dead {
        all.dead_said_ms = now_ms.max(1);
    }
    drop(all);
    let (me, at_ms) = (rt.local_peer_id, now_ms as u32);
    let mut packets: Vec<Vec<u8>> = RidersPacket::of(me, at_ms, due).iter().map(RidersPacket::encode).collect();
    if says_dead {
        packets.extend(DeadRidersPacket::of(me, at_ms, &dead).iter().map(DeadRidersPacket::encode));
    }
    packets.extend(hurt.into_iter().map(|(net_ent_id, health_pct)| {
        let kind = CoopEventKind::WorldNpcCombatState { net_ent_id, weapon_hash: 0, health_pct, flags: 0, outfit_hash: 0 };
        CoopEvent { peer_id: me, kind }.encode()
    }));
    for packet in packets {
        for id in &guests {
            send_raw_to_peer_locked(rt, *id, None, &packet);
        }
    }
}

fn hear_riders(rt: &CoopRuntime, heard: RidersPacket, now_ms: u64) {
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !leonida_far_is_on() {
        return;
    }
    let hosts = &mut all_riders().hosts;
    if hosts.len() >= RIDERS_KEPT {
        hosts.retain(|_, car| now_ms.saturating_sub(car.heard_ms) < RIDERS_HOLD_MS);
    }
    for car in heard.cars {
        let old = hosts.get(&car.net_id).is_some_and(|was| (heard.at_ms.wrapping_sub(was.at_ms) as i32) < 0);
        if !old && (hosts.len() < RIDERS_KEPT || hosts.contains_key(&car.net_id)) {
            keep_clothes_in(&car);
            hosts.insert(car.net_id, HeardRiders { at_ms: heard.at_ms, heard_ms: now_ms, all: car.all });
        }
    }
}

fn hear_dead_riders(rt: &CoopRuntime, heard: DeadRidersPacket, now_ms: u64) {
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !leonida_far_is_on() {
        return;
    }
    let mut all = all_riders();
    all.dead_heard_ms = Some(now_ms);
    let hosts = &mut all.hosts_dead;
    if hosts.len() >= RIDERS_KEPT {
        hosts.retain(|_, car| now_ms.saturating_sub(car.1) < RIDERS_HOLD_MS);
    }
    for (net_id, seats) in heard.cars {
        let old = hosts.get(&net_id).is_some_and(|was| (heard.at_ms.wrapping_sub(was.0) as i32) < 0);
        if !old && (hosts.len() < RIDERS_KEPT || hosts.contains_key(&net_id)) {
            hosts.insert(net_id, (heard.at_ms, now_ms, seats));
        }
    }
}

/// For the tests of what a guest does with it: the host says it, and of car `net_id` that.
#[cfg(test)]
pub(crate) fn leonida_dead_riders_for_tests(net_id: u32, seats: u16) {
    let (mut all, now_ms) = (all_riders(), coop_now_ms());
    all.dead_heard_ms = Some(now_ms);
    all.hosts_dead.insert(net_id, (1, now_ms, seats));
}

/// For the tests of what a guest does with it: the host's word on car `net_id`.
#[cfg(test)]
pub(crate) fn leonida_riders_for_tests(net_id: u32, all: Vec<Rider>) {
    all_riders().hosts.insert(net_id, HeardRiders { at_ms: 1, heard_ms: coop_now_ms(), all });
}

#[cfg(test)]
pub(crate) fn leonida_forget_riders_for_tests() {
    forget_riders();
}

/// What this host says of its cars.
#[cfg(test)]
pub(crate) fn leonida_own_riders() -> Vec<Riders> {
    all_riders().own.iter().map(|(net_id, car)| Riders { net_id: *net_id, all: car.all.clone() }).collect()
}
