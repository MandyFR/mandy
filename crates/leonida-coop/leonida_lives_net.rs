// How whole the players' vehicles are (`leonida-mp`'s `lives.rs`): the engine's side of it, included into `coop.rs`.
// Written for Leonida.

use menyoo_mp_proto::lives::{Lives, LivesPacket};

/// Said again after this, changed or not; and no more often than that.
const LIVES_EVERY_MS: u64 = 2_000;
const LIVES_SOONEST_MS: u64 = 100;
/// The last change is said so often in all, that soon one after the other: lost, it was known two seconds later only.
const LIVES_CHANGE_SAID: u8 = 3;

/// What this PC's player's vehicle has, what was said of it, and what the others said last.
struct AllLives {
    own: Option<Lives>,
    said: Option<Lives>,
    /// How often that is to be said again soon.
    again: u8,
    seq: u16,
    said_ms: u64,
    others: Vec<LivesPacket>,
}

static ALL_LIVES: Mutex<AllLives> = Mutex::new(AllLives { own: None, said: None, again: 0, seq: 0, said_ms: 0, others: Vec::new() });

fn all_lives() -> std::sync::MutexGuard<'static, AllLives> {
    ALL_LIVES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Of the vehicle this PC tells the harm of; `None` when there is none.
pub fn leonida_say_lives(own: Option<Lives>) {
    all_lives().own = own;
}

/// Of the vehicle player `peer_id` drives, or left last, by their last word.
pub fn leonida_lives_of(peer_id: u32) -> Option<Lives> {
    all_lives().others.iter().find(|l| l.peer_id == peer_id).map(|l| l.lives)
}

/// The session is over.
pub fn leonida_forget_lives() {
    let mut all = all_lives();
    (all.own, all.said) = (None, None);
    all.others.clear();
}

/// Says it, when it is time. In a session with a door only: an older engine has no use for the packet.
fn say_lives(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() {
        return;
    }
    let mut all = all_lives();
    all.others.retain(|l| rt.peers.iter().any(|p| p.peer_id == l.peer_id));
    let Some(lives) = all.own else {
        all.said = None;
        return;
    };
    let changed = all.said != Some(lives);
    let every_ms = if changed || all.again > 0 { LIVES_SOONEST_MS } else { LIVES_EVERY_MS };
    if now_ms.saturating_sub(all.said_ms) < every_ms {
        return;
    }
    all.again = if changed { LIVES_CHANGE_SAID - 1 } else { all.again.saturating_sub(1) };
    (all.seq, all.said, all.said_ms) = (all.seq.wrapping_add(1), Some(lives), now_ms);
    let packet = LivesPacket { peer_id: rt.local_peer_id, seq: all.seq, lives };
    drop(all);
    send_raw_to_all_locked(rt, &packet.encode());
}

/// A player said it; a direct host tells the others.
fn hear_lives(rt: &CoopRuntime, heard: LivesPacket, passes_on: bool) {
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) {
        return;
    }
    if passes_on {
        for other in rt.peers.iter().filter(|o| o.peer_id != heard.peer_id) {
            send_udp_locked(rt, &heard.encode(), other.addr);
        }
    }
    let mut all = all_lives();
    match all.others.iter_mut().find(|l| l.peer_id == heard.peer_id) {
        Some(last) if heard.seq.wrapping_sub(last.seq) >= 0x8000 => {}
        Some(last) => *last = heard,
        None => all.others.push(heard),
    }
}

/// For the tests of what the title is made to do with it: what `peer_id` said, and what is said of this player's.
#[cfg(test)]
pub(crate) fn leonida_heard_lives(peer_id: u32, lives: Lives) {
    let mut all = all_lives();
    all.others.retain(|l| l.peer_id != peer_id);
    all.others.push(LivesPacket { peer_id, seq: 1, lives });
}

#[cfg(test)]
pub(crate) fn leonida_own_lives() -> Option<Lives> {
    all_lives().own
}
