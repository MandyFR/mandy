// Blows and who goes down (`leonida-mp`'s `blows.rs`): the engine's side of it, included into `coop.rs`. Written for Leonida.

use menyoo_mp_proto::blows::{BLOWS_MOST, BlowsPacket, DOWNS_MOST};
pub(crate) use menyoo_mp_proto::blows::{Blow, Down, Who};

/// That this player tells them at all is said this often: seldom, for it is one packet more for a friend across the map.
const TELLS_EVERY_MS: u64 = 10_000;
const TELLS_FOR_MS: u64 = 25_000;
const KEPT_MOST: usize = 64;

/// One of these, for how long it is said, and when it was ([`Said`]). A blow, and what a guest did to somebody, is said with
/// each update for half a second and no longer: a blow that comes later than that is over.
struct Saying<T> {
    what: T,
    for_ms: u64,
    when: Said,
}

impl<T: Copy> Saying<T> {
    fn new(what: T, for_ms: u64) -> Self {
        Self { what, for_ms, when: Said::NEVER }
    }

    /// Of `all`, those that are to be said now, `most` at the most: who was not said yet first, and who waits longest. What is
    /// over is taken off.
    fn due(all: &mut Vec<Self>, most: usize, now_ms: u64, room: &Room) -> Vec<T> {
        all.sort_by_key(|one| one.when.said_ms);
        let mut due = Vec::new();
        for one in all.iter_mut() {
            if due.len() < most && one.when.is_due(one.when == Said::NEVER, u64::MAX, now_ms, room) {
                due.push(one.what);
            }
        }
        all.retain(|one| !one.when.is_older_than(one.for_ms, now_ms));
        due
    }
}

#[derive(Default)]
struct Blows {
    seq: u16,
    /// This player's, or as a host its people's.
    blows: Vec<Saying<Blow>>,
    /// What a guest did, and what became of a host's people.
    downs: Vec<Saying<Down>>,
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
            all.blows.push(Saying::new(one, SAID_WITH_EACH_MS));
        }
    });
}

/// Somebody of the streets went down, or is up again: said for so long.
pub(crate) fn leonida_tell_down(down: Down, for_ms: u64) {
    with_blows(|all| {
        all.downs.retain(|d| d.what.net_id != down.net_id);
        if all.downs.len() < KEPT_MOST {
            all.downs.push(Saying::new(down, for_ms));
        }
    });
}

/// What this player did to one of the host's.
pub(crate) fn leonida_tell_deed(down: Down) {
    leonida_tell_down(down, SAID_WITH_EACH_MS);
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
        let mut room = room_to_say_again(now_ms);
        let mine = |who: Who| if who == Who::Player(0) { Who::Player(me) } else { who };
        let blows = Saying::due(&mut all.blows, BLOWS_MOST, now_ms, &room);
        let blows = blows.into_iter().map(|one| Blow { who: mine(one.who), whom: one.whom.map(mine), ..one }).collect();
        let packet = BlowsPacket { peer_id: me, blows, downs: Saying::due(&mut all.downs, DOWNS_MOST, now_ms, &room) };
        let something = !packet.blows.is_empty() || !packet.downs.is_empty();
        room.takes(usize::from(something));
        drop(room);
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
            // (So many of each player's: nobody has another's forgotten, and done again, by saying many.)
            if all.had.iter().filter(|had| had.0 == from).count() >= KEPT_MOST
                && let Some(oldest) = all.had.iter().position(|had| had.0 == from)
            {
                all.had.remove(oldest);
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
        (blows.into_iter().map(|b| b.what).collect(), downs.into_iter().map(|d| d.what).collect())
    })
}
