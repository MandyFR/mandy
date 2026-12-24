// Which guests have a street of their own beside the host's: the session's side of `leonida_edge.rs`, included into
// `coop.rs`. Written for Leonida.

use menyoo_mp_proto::able::{AblePacket, KEEPS_ITS_OWN};

/// What each other player's game says it can do; and when this one said so of itself, and how often it is to do so soon.
struct Able {
    others: Vec<(u32, u32)>,
    said_ms: u64,
    soon: u8,
    /// To whom it was said.
    to: Vec<u32>,
}

static ABLE: Mutex<Able> = Mutex::new(Able { others: Vec::new(), said_ms: 0, soon: 0, to: Vec::new() });
/// Three times when somebody comes, and then so often in case all three were lost.
const ABLE_SOON_MS: u64 = 700;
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
    if there.iter().any(|id| !able.to.contains(id)) {
        (able.soon, able.said_ms) = (3, 0);
    }
    able.to = there;
    let every_ms = if able.soon > 0 { ABLE_SOON_MS } else { ABLE_EVERY_MS };
    if able.said_ms != 0 && now_ms.saturating_sub(able.said_ms) < every_ms {
        return;
    }
    (able.soon, able.said_ms) = (able.soon.saturating_sub(1), now_ms.max(1));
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
    *able() = Able { others: Vec::new(), said_ms: 0, soon: 0, to: Vec::new() };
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
