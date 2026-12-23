// Blows and who goes down (`leonida-mp`'s `blows.rs`): the engine's side of it, included into `coop.rs`. Written for Leonida.

use menyoo_mp_proto::blows::{BLOWS_MOST, BlowsPacket, DOWNS_MOST};
pub(crate) use menyoo_mp_proto::blows::{Blow, Down, Who};

/// A blow, and what a guest did to somebody, is said so often, this far apart: one that is lost is made good by the next, and
/// the last comes before the blow is over.
const SAID_TIMES: u8 = 3;
const SAID_APART_MS: u64 = 45;
/// That this player tells them at all is said this often: seldom, for it is one packet more for a friend across the map.
const TELLS_EVERY_MS: u64 = 10_000;
const TELLS_FOR_MS: u64 = 25_000;
const KEPT_MOST: usize = 64;

#[derive(Default)]
struct Blows {
    seq: u16,
    /// This player's, or as a host its people's: with how often each is still to be said, and when it was last.
    blows: Vec<(Blow, u8, u64)>,
    /// What a guest did, the same way; and what became of a host's people, which is said once here and again by who tells it.
    downs: Vec<(Down, u8, u64)>,
    said_ms: u64,
    /// Who tells theirs, and when they did last.
    tell: Vec<(u32, u64)>,
    /// The numbers of the last blows of each that were heard.
    had: Vec<(u32, u16)>,
    heard: Vec<Blow>,
    heard_downs: Vec<(u32, Down)>,
}

static BLOWS: Mutex<Option<Blows>> = Mutex::new(None);

fn with_blows<R>(f: impl FnOnce(&mut Blows) -> R) -> R {
    f(BLOWS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// `LEONIDA_ONLINE_BLOWS=0`: neither told nor heard, as before.
pub(crate) fn leonida_blows_are_shown() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_BLOWS")
}

/// `who` makes this move against `whom`. (Player 0: this one.)
pub(crate) fn leonida_tell_blow(who: Who, whom: Option<Who>, blow: u32) {
    with_blows(|all| {
        all.seq = all.seq.wrapping_add(1);
        let one = Blow { seq: all.seq, who, whom, blow };
        if all.blows.len() < KEPT_MOST {
            all.blows.push((one, SAID_TIMES, 0));
        }
    });
}

/// Somebody of the streets went down, or is up again: `times` over.
pub(crate) fn leonida_tell_down(down: Down, times: u8) {
    with_blows(|all| {
        all.downs.retain(|d| d.0.net_id != down.net_id);
        if all.downs.len() < KEPT_MOST {
            all.downs.push((down, times, 0));
        }
    });
}

/// What this player did to one of the host's.
pub(crate) fn leonida_tell_deed(down: Down) {
    leonida_tell_down(down, SAID_TIMES);
}

/// The blows and the others' word on who went down, that came since the last time.
pub(crate) fn leonida_take_blows() -> (Vec<Blow>, Vec<(u32, Down)>) {
    with_blows(|all| (std::mem::take(&mut all.heard), std::mem::take(&mut all.heard_downs)))
}

/// Whether that player's game tells their blows one by one.
pub(crate) fn leonida_tells_blows(peer_id: u32) -> bool {
    let now_ms = coop_now_ms();
    with_blows(|all| all.tell.iter().any(|t| t.0 == peer_id && now_ms.saturating_sub(t.1) < TELLS_FOR_MS))
}

/// The session is over.
fn forget_blows() {
    *BLOWS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Says what is due. In a session with a door only: an older engine has no use for the packet.
fn say_blows(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() || !leonida_blows_are_shown() {
        return;
    }
    let me = rt.local_peer_id;
    let packet = with_blows(|all| {
        let due = |left: u8, last: u64| left > 0 && now_ms.saturating_sub(last) >= SAID_APART_MS;
        let mut packet = BlowsPacket { peer_id: me, ..BlowsPacket::default() };
        for (one, left, last) in &mut all.blows {
            if due(*left, *last) && packet.blows.len() < BLOWS_MOST {
                (*left, *last) = (*left - 1, now_ms);
                let mine = |who: Who| if who == Who::Player(0) { Who::Player(me) } else { who };
                packet.blows.push(Blow { who: mine(one.who), whom: one.whom.map(mine), ..*one });
            }
        }
        for (one, left, last) in &mut all.downs {
            if due(*left, *last) && packet.downs.len() < DOWNS_MOST {
                (*left, *last) = (*left - 1, now_ms);
                packet.downs.push(*one);
            }
        }
        all.blows.retain(|b| b.1 > 0);
        all.downs.retain(|d| d.1 > 0);
        let something = !packet.blows.is_empty() || !packet.downs.is_empty();
        let says = something || now_ms.saturating_sub(all.said_ms) >= TELLS_EVERY_MS;
        says.then(|| {
            all.said_ms = now_ms;
            packet
        })
    });
    if let Some(packet) = packet {
        send_raw_to_all_locked(rt, &packet.encode());
    }
}

/// A player said them; a direct host tells the others, but for what a guest did to its people: that is for the host alone,
/// who tells what became of them.
fn hear_blows(rt: &CoopRuntime, heard: BlowsPacket, passes_on: bool, now_ms: u64) {
    if rt.peers.iter().all(|p| p.peer_id != heard.peer_id) || !leonida_blows_are_shown() {
        return;
    }
    if passes_on {
        let others = BlowsPacket { downs: Vec::new(), ..heard.clone() }.encode();
        for other in rt.peers.iter().filter(|o| o.peer_id != heard.peer_id) {
            send_udp_locked(rt, &others, other.addr);
        }
    }
    let from = heard.peer_id;
    let theirs_to_tell = rt.mode == COOP_MODE_CLIENT && speaks_for_host(rt, from);
    let host = is_world_sync_authority();
    with_blows(|all| {
        all.tell.retain(|t| t.0 != from && now_ms.saturating_sub(t.1) < TELLS_FOR_MS);
        all.tell.push((from, now_ms));
        for one in heard.blows {
            // (Their own, and the host's those of its people.)
            let may = one.who == Who::Player(from) || theirs_to_tell && matches!(one.who, Who::Street(_));
            if !may || all.had.contains(&(from, one.seq)) || all.heard.len() >= KEPT_MOST {
                continue;
            }
            if all.had.len() >= KEPT_MOST {
                all.had.remove(0);
            }
            all.had.push((from, one.seq));
            let me = |who: Who| if who == Who::Player(rt.local_peer_id) { Who::Player(0) } else { who };
            all.heard.push(Blow { whom: one.whom.map(me), ..one });
        }
        if host || theirs_to_tell {
            let room = KEPT_MOST.saturating_sub(all.heard_downs.len());
            all.heard_downs.extend(heard.downs.into_iter().take(room).map(|d| (from, d)));
        }
    });
}

/// What there is to say, for the tests of what the title is made to do.
#[cfg(test)]
pub(crate) fn leonida_told_blows() -> (Vec<Blow>, Vec<Down>) {
    with_blows(|all| {
        let (blows, downs) = (std::mem::take(&mut all.blows), std::mem::take(&mut all.downs));
        (blows.into_iter().map(|b| b.0).collect(), downs.into_iter().map(|d| d.0).collect())
    })
}
