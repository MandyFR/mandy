// Who carries whom (`leonida-mp`'s `holds.rs`): the engine's side of it, included into `coop.rs`. Written for Leonida.

pub(crate) use menyoo_mp_proto::holds::Held;
use menyoo_mp_proto::holds::HoldsPacket;

/// Said this often while somebody is held; and oftener when that changed ([`Said`]).
const HOLDS_EVERY_MS: u64 = 500;
/// Without a word for this long a player holds nobody any more.
const HOLDS_FOR_MS: u64 = 3_000;

struct Holds {
    own: Option<Held>,
    said: Option<Held>,
    when: Said,
    seq: u16,
    /// The last word of each other player, and when it came.
    others: Vec<(HoldsPacket, u64)>,
}

static HOLDS: Mutex<Holds> = Mutex::new(Holds { own: None, said: None, when: Said::NEVER, seq: 0, others: Vec::new() });

fn holds() -> std::sync::MutexGuard<'static, Holds> {
    HOLDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_CARRY=0`: neither told nor shown, as before.
pub(crate) fn leonida_carrying_is_shown() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_CARRY")
}

/// Whom this player holds.
pub(crate) fn leonida_say_holds(own: Option<Held>) {
    holds().own = own;
}

/// Whom each other player holds, by their last word.
pub(crate) fn leonida_who_holds() -> Vec<(u32, Held)> {
    let now_ms = coop_now_ms();
    let all = holds();
    let fresh = all.others.iter().filter(|o| now_ms.saturating_sub(o.1) < HOLDS_FOR_MS);
    fresh.filter_map(|(o, _)| Some((o.peer_id, o.held?))).collect()
}

/// The session is over.
fn forget_holds() {
    let mut all = holds();
    (all.own, all.said, all.when) = (None, None, Said::NEVER);
    all.others.clear();
}

/// Says it, when it is time; nothing as long as nobody was held.
fn say_holds(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() || !leonida_carrying_is_shown() {
        return;
    }
    let mut all = holds();
    all.others.retain(|o| rt.peers.iter().any(|p| p.peer_id == o.0.peer_id));
    let changed = all.own != all.said;
    let later_ms = if all.own.is_some() { HOLDS_EVERY_MS } else { u64::MAX };
    let mut room = room_to_say_again(now_ms);
    if !all.when.is_due(changed, later_ms, now_ms, &room) {
        return;
    }
    room.takes(1);
    drop(room);
    (all.seq, all.said) = (all.seq.wrapping_add(1), all.own);
    let packet = HoldsPacket { peer_id: rt.local_peer_id, seq: all.seq, held: all.own };
    drop(all);
    send_raw_to_all_locked(rt, &packet.encode());
}

/// A player said it; a direct host tells the others.
fn hear_holds(rt: &CoopRuntime, heard: HoldsPacket, passes_on: bool, now_ms: u64) {
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) || !leonida_carrying_is_shown() {
        return;
    }
    if passes_on {
        for other in rt.peers.iter().filter(|o| o.peer_id != heard.peer_id) {
            send_udp_locked(rt, &heard.encode(), other.addr);
        }
    }
    let mut all = holds();
    match all.others.iter_mut().find(|o| o.0.peer_id == heard.peer_id) {
        Some((last, _)) if heard.seq.wrapping_sub(last.seq) >= 0x8000 => {}
        Some(last) => *last = (heard, now_ms),
        None => all.others.push((heard, now_ms)),
    }
}

/// For the tests of what the title is made to do with it.
#[cfg(test)]
pub(crate) fn leonida_heard_holds(peer_id: u32, held: Option<Held>) {
    let mut all = holds();
    all.others.retain(|o| o.0.peer_id != peer_id);
    all.others.push((HoldsPacket { peer_id, seq: 1, held }, coop_now_ms()));
}

/// This player's number, in the tests.
#[cfg(test)]
pub(crate) fn leonida_test_number(is: u32) {
    COOP_LOCAL_PEER_ID.store(is, Ordering::Release);
}

#[cfg(test)]
pub(crate) fn leonida_own_hold() -> Option<Held> {
    holds().own
}

#[cfg(test)]
pub(crate) fn leonida_forget_holds_for_tests() {
    forget_holds();
}
