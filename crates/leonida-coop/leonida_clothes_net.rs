// What the host's people wear (`leonida-mp`'s `clothes.rs`): the engine's side of it, included into `coop.rs`. Written for
// Leonida.
//
// A guest asks for it with the vehicles' looks (`leonida_cars_net.rs`) and keeps what it hears for as long as the host names
// them; the game's side of both is `leonida_clothes.rs`.

use menyoo_mp_proto::clothes::ClothesPacket;

pub(crate) use menyoo_mp_proto::clothes::{Clothes, List as ClothesList};

/// More people than any host has: nothing more is kept.
const CLOTHES_KEPT: usize = 1_200;

struct ClothesHeard {
    all: std::collections::BTreeMap<LookOf, Arc<Clothes>>,
    any: bool,
}

static CLOTHES: Mutex<ClothesHeard> = Mutex::new(ClothesHeard { all: std::collections::BTreeMap::new(), any: false });

fn clothes() -> std::sync::MutexGuard<'static, ClothesHeard> {
    CLOTHES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Off until it was seen in the game: with `LEONIDA_ONLINE_CLOTHES=1` this host tells what its people wear that has no key, and
/// this guest asks for it. Without, on either side, they stand there in an outfit by chance, as before.
pub(crate) fn leonida_clothes_are_told() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_is_asked_for(&ON, "LEONIDA_ONLINE_CLOTHES")
}

/// The tests of it have it on.
#[cfg(test)]
pub(crate) fn leonida_clothes_on_for_tests() {
    crate::hook::SAY_YES.with_borrow_mut(|all| all.push("LEONIDA_ONLINE_CLOTHES"));
}

/// What one of the host's people wears, if it was said.
pub(crate) fn leonida_clothes_of(who: LookOf) -> Option<Arc<Clothes>> {
    clothes().all.get(&who).cloned()
}

/// Whether this host says what its people wear: with one that never did nobody is waited for.
pub(crate) fn leonida_host_tells_clothes() -> bool {
    clothes().any && leonida_clothes_are_told() && leonida_far_is_on()
}

/// Tells guest `to`. How many bytes that was; `None`: the session is held by another thread, and nothing was said.
pub(crate) fn leonida_tell_clothes(to: u32, people: &[Clothes]) -> Option<usize> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    if !rt.peers.iter().any(|p| p.peer_id == to) {
        return Some(0);
    }
    let packets: Vec<Vec<u8>> = ClothesPacket::of(rt.local_peer_id, people).iter().map(ClothesPacket::encode).collect();
    for packet in &packets {
        send_raw_to_peer_locked(&rt, to, None, packet);
    }
    Some(packets.iter().map(Vec::len).sum())
}

fn hear_clothes(rt: &CoopRuntime, heard: ClothesPacket) {
    let told = leonida_clothes_are_told() && leonida_far_is_on();
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !told {
        return;
    }
    let mut clothes = clothes();
    clothes.any = true;
    for one in heard.people {
        let who = LookOf { net_id: one.net_id, seat: one.seat };
        if clothes.all.len() < CLOTHES_KEPT || clothes.all.contains_key(&who) {
            clothes.all.insert(who, Arc::new(one));
        }
    }
}

/// With each list of the host's: of whoever is not on it any more, nor their vehicle, nothing is kept.
fn keep_clothes_of(vehicles: &[u32], people: &[u32]) {
    let [vehicles, people] = [vehicles, people].map(|all| all.iter().copied().collect::<std::collections::BTreeSet<u32>>());
    clothes().all.retain(|who, _| if who.seat.is_some() { vehicles.contains(&who.net_id) } else { people.contains(&who.net_id) });
}

/// Of the seats of a vehicle nothing is kept that was said of who does not sit there any more: the next one in it wears
/// something else. (One who takes the seat of another of the same model between two of the host's looks is not told from
/// them.)
fn keep_clothes_in(car: &Riders) {
    let mut clothes = clothes();
    let seats = LookOf { net_id: car.net_id, seat: Some(0) }..=LookOf { net_id: car.net_id, seat: Some(u8::MAX) };
    let sits = |seat: u8, model: u64| car.all.iter().any(|r| (r.seat, r.model, r.outfit) == (seat, model, 0));
    let gone = clothes.all.range(seats).filter(|(who, is)| !who.seat.is_some_and(|seat| sits(seat, is.model)));
    let gone: Vec<LookOf> = gone.map(|(who, _)| *who).collect();
    gone.iter().for_each(|who| drop(clothes.all.remove(who)));
}

/// The session is over.
fn forget_clothes() {
    let mut clothes = clothes();
    clothes.all.clear();
    clothes.any = false;
}

/// For the tests of what a guest does with it.
#[cfg(test)]
pub(crate) fn leonida_clothes_for_tests(one: Clothes) {
    let mut clothes = clothes();
    clothes.any = true;
    clothes.all.insert(LookOf { net_id: one.net_id, seat: one.seat }, Arc::new(one));
}
