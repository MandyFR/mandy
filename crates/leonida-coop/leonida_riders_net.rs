// Who sits in the host's cars (`leonida-mp`'s `riders.rs`): the engine's side of it, included into `coop.rs`. Written for
// Leonida.
//
// The host looks at its cars now and then (`leonida_drivers.rs`) and gives the whole list here; what is new or other on it is
// said three times over, a tenth of a second apart, and everything again every three seconds, to all guests alike.

pub(crate) use menyoo_mp_proto::riders::{Rider, Riders};
use menyoo_mp_proto::riders::RidersPacket;

const RIDERS_SOONEST_MS: u64 = 100;
const RIDERS_AGAIN_MS: u64 = 3_000;
const RIDERS_SAID: u8 = 3;
/// A word of the host's holds for this long: it comes again five times within it.
const RIDERS_HOLD_MS: u64 = 15_000;
const RIDERS_KEPT: usize = 1_000;

/// One of this host's cars: who sits in it, how often that was said, and when last.
struct SaidRiders {
    all: Vec<Rider>,
    times: u8,
    said_ms: u64,
}

/// One of the host's, for a guest: the host's time of the word, when it was heard, and who sits in it.
struct HeardRiders {
    at_ms: u32,
    heard_ms: u64,
    all: Vec<Rider>,
}

struct AllRiders {
    own: std::collections::BTreeMap<u32, SaidRiders>,
    hosts: std::collections::BTreeMap<u32, HeardRiders>,
}

static ALL_RIDERS: Mutex<AllRiders> =
    Mutex::new(AllRiders { own: std::collections::BTreeMap::new(), hosts: std::collections::BTreeMap::new() });

fn all_riders() -> std::sync::MutexGuard<'static, AllRiders> {
    ALL_RIDERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Every car of this host's that somebody sits in.
pub(crate) fn leonida_say_riders(now: Vec<Riders>) {
    let own = &mut all_riders().own;
    own.iter_mut().filter(|(id, was)| !was.all.is_empty() && now.iter().all(|car| car.net_id != **id)).for_each(|(_, was)| {
        (was.all, was.times) = (Vec::new(), 0);
    });
    for car in now {
        let was = own.entry(car.net_id).or_insert_with(|| SaidRiders { all: Vec::new(), times: 0, said_ms: 0 });
        if was.all != car.all {
            (was.all, was.times) = (car.all, 0);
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

/// The session is over.
fn forget_riders() {
    let mut all = all_riders();
    all.own.clear();
    all.hosts.clear();
}

/// Says it, when it is time, to the guests that have a list of their own: an older engine has no use for the packet.
fn say_riders(rt: &CoopRuntime, now_ms: u64) {
    let guests: Vec<u32> = rt.peers.iter().map(|p| p.peer_id).filter(|id| has_own_list(rt, *id)).collect();
    if rt.mode != COOP_MODE_HOST || guests.is_empty() {
        return;
    }
    let mut all = all_riders();
    let mut due = Vec::new();
    all.own.retain(|net_id, car| {
        let every_ms = if car.times < RIDERS_SAID { RIDERS_SOONEST_MS } else { RIDERS_AGAIN_MS };
        if car.said_ms == 0 || now_ms.saturating_sub(car.said_ms) >= every_ms {
            (car.times, car.said_ms) = (car.times.saturating_add(1), now_ms.max(1));
            due.push(Riders { net_id: *net_id, all: car.all.clone() });
        }
        !car.all.is_empty() || car.times < RIDERS_SAID
    });
    drop(all);
    for packet in RidersPacket::of(rt.local_peer_id, now_ms as u32, due) {
        let packet = packet.encode();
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
            hosts.insert(car.net_id, HeardRiders { at_ms: heard.at_ms, heard_ms: now_ms, all: car.all });
        }
    }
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
