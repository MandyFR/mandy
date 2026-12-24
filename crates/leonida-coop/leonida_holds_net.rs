// Who carries whom (`leonida-mp`'s `holds.rs`): the engine's side of it, included into `coop.rs`. Written for Leonida.

pub(crate) use menyoo_mp_proto::holds::Held;
use menyoo_mp_proto::holds::HoldsPacket;

/// Said this often while somebody is held; and a change three times, that soon one after the other.
const HOLDS_EVERY_MS: u64 = 500;
const HOLDS_SOON_MS: u64 = 80;
const HOLDS_CHANGE_SAID: u8 = 3;
/// Without a word for this long a player holds nobody any more.
const HOLDS_FOR_MS: u64 = 3_000;

struct Holds {
    own: Option<Held>,
    said: Option<Held>,
    again: u8,
    seq: u16,
    said_ms: u64,
    /// The last word of each other player, and when it came.
    others: Vec<(HoldsPacket, u64)>,
}

static HOLDS: Mutex<Holds> = Mutex::new(Holds { own: None, said: None, again: 0, seq: 0, said_ms: 0, others: Vec::new() });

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
    (all.own, all.said, all.again) = (None, None, 0);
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
    let every_ms = match (changed || all.again > 0, all.own) {
        (true, _) => HOLDS_SOON_MS,
        (false, Some(_)) => HOLDS_EVERY_MS,
        (false, None) => return,
    };
    // (A change at once, whenever the last word was.)
    if !changed && now_ms.saturating_sub(all.said_ms) < every_ms {
        return;
    }
    all.again = if changed { HOLDS_CHANGE_SAID - 1 } else { all.again.saturating_sub(1) };
    (all.seq, all.said, all.said_ms) = (all.seq.wrapping_add(1), all.own, now_ms);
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
