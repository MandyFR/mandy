// Which guests have a street of their own beside the host's: the session's side of `leonida_edge.rs`, included into
// `coop.rs`. Written for Leonida.

use menyoo_mp_proto::able::{AblePacket, KEEPS_ITS_OWN};

/// What each other player's game says it can do; and when this one said so of itself.
struct Able {
    others: Vec<(u32, u32)>,
    when: Said,
    /// To whom it was said.
    to: Vec<u32>,
}

static ABLE: Mutex<Able> = Mutex::new(Able { others: Vec::new(), when: Said::NEVER, to: Vec::new() });
/// So often, and oftener when somebody comes ([`Said`]).
const ABLE_EVERY_MS: u64 = 10_000;

fn able() -> std::sync::MutexGuard<'static, Able> {
    ABLE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A guest says it, when it is time. (That a host goes by it the guest knows by the host's list: `leonida_all.rs`.)
fn say_able(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.mode != COOP_MODE_CLIENT || rt.peers.is_empty() || !crate::hook::leonida_two_streets() {
        return;
    }
    let mut able = able();
    let there: Vec<u32> = rt.peers.iter().map(|p| p.peer_id).collect();
    let new = there.iter().any(|id| !able.to.contains(id));
    let mut room = room_to_say_again(now_ms);
    if !able.when.is_due(new, ABLE_EVERY_MS, now_ms, &room) {
        return;
    }
    room.takes(1);
    drop(room);
    able.to = there;
    drop(able);
    send_raw_to_all_locked(rt, &AblePacket { peer_id: rt.local_peer_id, marks: KEEPS_ITS_OWN }.encode());
}

fn hear_able(rt: &CoopRuntime, heard: AblePacket) {
    if rt.peers.iter().any(|p| p.peer_id == heard.peer_id) {
        let mut able = able();
        able.others.retain(|o| o.0 != heard.peer_id && rt.peers.iter().any(|p| p.peer_id == o.0));
        able.others.push((heard.peer_id, heard.marks));
    }
}

fn forget_able() {
    *able() = Able { others: Vec::new(), when: Said::NEVER, to: Vec::new() };
}

/// Whether the game of guest `id` goes on making its own street where this host's has none.
pub(crate) fn leonida_keeps_its_own(id: u32) -> bool {
    crate::hook::leonida_two_streets() && able().others.iter().any(|o| o.0 == id && o.1 & KEEPS_ITS_OWN != 0)
}

#[cfg(test)]
pub(crate) fn leonida_keeps_its_own_for_tests(ids: &[u32]) {
    forget_able();
    able().others.extend(ids.iter().map(|id| (*id, KEEPS_ITS_OWN)));
}
