// Who and what a player has to do with (`leonida-mp`'s `pins.rs`): the engine's side of it, included into `coop.rs`.
// Written for Leonida.

pub(crate) use menyoo_mp_proto::pins::PINS_MOST;
use menyoo_mp_proto::pins::PinsPacket;

/// Said this often while there is anybody; and a change three times, that soon one after the other.
const PINS_EVERY_MS: u64 = 400;
const PINS_SOON_MS: u64 = 70;
const PINS_CHANGE_SAID: u8 = 3;
/// Without a word for this long a player has to do with nobody any more.
const PINS_FOR_MS: u64 = 2_500;

struct Pins {
    own: Vec<u32>,
    said: Vec<u32>,
    again: u8,
    seq: u16,
    said_ms: u64,
    /// The last word of each other player, and when it came.
    others: Vec<(PinsPacket, u64)>,
}

static PINS: Mutex<Pins> =
    Mutex::new(Pins { own: Vec::new(), said: Vec::new(), again: 0, seq: 0, said_ms: 0, others: Vec::new() });

fn pins() -> std::sync::MutexGuard<'static, Pins> {
    PINS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_PINS=0`: nobody comes before anybody else, as before.
pub(crate) fn leonida_pins_are_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_PINS")
}

/// Whom and what this player has to do with, by the host's numbers.
pub(crate) fn leonida_say_pins(own: Vec<u32>) {
    pins().own = own;
}

/// The same of all the other players, by their last word: one of each player's after the other, so that whoever has room for
/// some of them alone has some of everybody's.
pub(crate) fn leonida_pins_of_the_others() -> Vec<u32> {
    let now_ms = coop_now_ms();
    let all = pins();
    let of = || all.others.iter().filter(|o| now_ms.saturating_sub(o.1) < PINS_FOR_MS).map(|o| &o.0.net_ids);
    (0..PINS_MOST).flat_map(|i| of().filter_map(move |ids| ids.get(i).copied())).collect()
}

/// The session is over.
fn forget_pins() {
    let mut all = pins();
    all.own.clear();
    all.said.clear();
    all.others.clear();
    all.again = 0;
    drop(all);
    crate::hook::leonida_forget_pinned();
}

/// Says it, when it is time; nothing as long as there was nobody. In a session with a door only: an older engine has no use
/// for the packet.
fn say_pins(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() || !leonida_pins_are_on() {
        return;
    }
    let mut all = pins();
    all.others.retain(|o| rt.peers.iter().any(|p| p.peer_id == o.0.peer_id));
    // (Who is new is told at once, however soon after the last word; that somebody is done with can wait.)
    let new = all.own.iter().any(|id| !all.said.contains(id));
    let changed = all.own != all.said;
    if !changed && all.again == 0 && all.own.is_empty() {
        return;
    }
    let every_ms = if changed || all.again > 0 { PINS_SOON_MS } else { PINS_EVERY_MS };
    if !new && now_ms.saturating_sub(all.said_ms) < every_ms {
        return;
    }
    all.again = if changed { PINS_CHANGE_SAID - 1 } else { all.again.saturating_sub(1) };
    (all.seq, all.said, all.said_ms) = (all.seq.wrapping_add(1), all.own.clone(), now_ms);
    let packet = PinsPacket { peer_id: rt.local_peer_id, seq: all.seq, net_ids: all.own.clone() };
    drop(all);
    send_raw_to_all_locked(rt, &packet.encode());
}

/// A player said it; a direct host tells the others.
fn hear_pins(rt: &CoopRuntime, heard: PinsPacket, passes_on: bool, now_ms: u64) {
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) || !leonida_pins_are_on() {
        return;
    }
    if passes_on {
        for other in rt.peers.iter().filter(|o| o.peer_id != heard.peer_id) {
            send_udp_locked(rt, &heard.encode(), other.addr);
        }
    }
    let mut all = pins();
    match all.others.iter_mut().find(|o| o.0.peer_id == heard.peer_id) {
        Some((last, _)) if heard.seq.wrapping_sub(last.seq) >= 0x8000 => {}
        Some(last) => *last = (heard, now_ms),
        None => all.others.push((heard, now_ms)),
    }
}

/// For the tests of what is done with it: what `peer_id` said, and what is said of this player.
#[cfg(test)]
pub(crate) fn leonida_heard_pins(peer_id: u32, net_ids: &[u32]) {
    let mut all = pins();
    all.others.retain(|o| o.0.peer_id != peer_id);
    all.others.push((PinsPacket { peer_id, seq: 1, net_ids: net_ids.to_vec() }, coop_now_ms()));
}

#[cfg(test)]
pub(crate) fn leonida_own_pins() -> Vec<u32> {
    pins().own.clone()
}

#[cfg(test)]
pub(crate) fn leonida_forget_pins_for_tests() {
    forget_pins();
}
