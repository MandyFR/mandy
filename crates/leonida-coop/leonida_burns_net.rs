// What a player blows up and sets on fire, between the engines: included into `coop.rs`. Written for Leonida.

/// Two explosions of one kind this near each other, a moment apart, are one that is told twice.
const SAME_BLAST_M: f32 = 0.5;
/// How many explosions of this player's are told in a second: as many as the others take of one player.
const BLASTS_A_SECOND: usize = RxClass::Blast.per_second() as usize;

/// Where this player's own were that are about to be told.
static MADE_BY_ME: Mutex<Vec<[f32; 3]>> = Mutex::new(Vec::new());

/// The explosion at `at`, seen just now, is this player's: they threw it, fired it or set it off.
pub fn leonida_blast_is_mine(at: [f32; 3]) {
    let mut all = MADE_BY_ME.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() >= 16 {
        all.remove(0);
    }
    all.push(at);
}

/// Whether an explosion of this game's is to be told to the others.
///
/// A friend's is made here too and is not told back. It was known by its place alone, five metres around for a second
/// and a half: this player's grenade beside a friend's was told to nobody. Nor was one within an eighth of a second of
/// the one before, or within three metres of it: of three charges set off at once the others saw one.
fn is_worth_telling(rt: &mut CoopRuntime, pos: [f32; 3], tag: i32, now_ms: u64) -> bool {
    let mine = {
        let mut all = MADE_BY_ME.lock().unwrap_or_else(|e| e.into_inner());
        let i = all.iter().position(|at| dist3(*at, pos) < 0.01);
        i.map(|i| all.swap_remove(i)).is_some()
    };
    // Where a friend's was, what it set off (a tank) blows up in their game as well; but not a vehicle of this one: what
    // stands for it there is kept from harm.
    let theirs = |e: &([f32; 3], i32, u64)| dist3(e.0, pos) <= 5.0;
    let of_a_vehicle = tag & crate::hook::OF_A_VEHICLE != 0;
    if !mine && !of_a_vehicle && rt.recent_remote_explosions.iter().any(theirs) {
        return false;
    }
    rt.recent_local_explosions.retain(|e| now_ms.saturating_sub(e.2) < 1_000);
    let twice = |e: &([f32; 3], i32, u64)| {
        !mine && e.1 == tag && dist3(e.0, pos) <= 1.0 && now_ms.saturating_sub(e.2) < 100
    };
    rt.recent_local_explosions.len() < BLASTS_A_SECOND && !rt.recent_local_explosions.iter().any(twice)
}

// ---- What burns and what flies ----

use menyoo_mp_proto::burns::{BurnsMsg, BurnsPacket, Fire, MAX_FIRES, MAX_THROWN, Thrown};

/// Fires are said when one begins or ends, this long after the last word at the soonest, a few times more in case that is
/// lost, and again now and then.
const FIRES_SOONEST_MS: u64 = 150;
const FIRES_AGAIN_MS: u64 = 1_000;
/// For this long after a change it is said again as often as may be.
const CHANGED_MS: u64 = 750;
/// What flies is said this often, and what rests or that there is nothing, this often.
const FLIES_EVERY_MS: u64 = 66;
const NOTHING_EVERY_MS: u64 = 2_000;
/// How far from a player's character their fires and what they threw are believed.
const BURNS_REACH_M: f32 = 300.0;

/// What a player has of both, and when it was heard: (the moment it was so, by this PC's clock).
struct TheirBurns {
    peer_id: u32,
    fires: Vec<Fire>,
    fires_stamp: Option<u32>,
    thrown: Vec<Thrown>,
    thrown_stamp: Option<u32>,
    thrown_ms: u32,
}

struct Burns {
    fires: Vec<Fire>,
    fires_said: Vec<u16>,
    fires_said_ms: u64,
    fires_changed_ms: u64,
    thrown: Vec<Thrown>,
    thrown_said: Vec<(u16, u8)>,
    thrown_said_ms: u64,
    thrown_changed_ms: u64,
    others: Vec<TheirBurns>,
}

static BURNS: Mutex<Burns> = Mutex::new(Burns {
    fires: Vec::new(),
    fires_said: Vec::new(),
    fires_said_ms: 0,
    fires_changed_ms: 0,
    thrown: Vec::new(),
    thrown_said: Vec::new(),
    thrown_said_ms: 0,
    thrown_changed_ms: 0,
    others: Vec::new(),
});

fn burns() -> std::sync::MutexGuard<'static, Burns> {
    BURNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The fires that burn in this game and are this player's; what they threw that flies or lies there.
pub fn leonida_say_fires(all: Vec<Fire>) {
    burns().fires = all;
}

pub fn leonida_say_thrown(all: Vec<Thrown>) {
    burns().thrown = all;
}

/// The fires of the others: whose, and all of theirs. A player who never spoke of any is not there.
pub fn leonida_fires_of_the_others() -> Vec<(u32, Vec<Fire>)> {
    burns().others.iter().filter(|o| o.fires_stamp.is_some()).map(|o| (o.peer_id, o.fires.clone())).collect()
}

/// What the others threw: whose, how old the word of it is in ms, and the thing.
pub fn leonida_thrown_of_the_others() -> Vec<(u32, u32, Thrown)> {
    let now = coop_now_ms() as u32;
    let burns = burns();
    let of = |o: &TheirBurns| {
        let (peer, age) = (o.peer_id, (now.wrapping_sub(o.thrown_ms) as i32).clamp(0, 2_000) as u32);
        o.thrown.iter().map(move |t| (peer, age, *t)).collect::<Vec<_>>()
    };
    burns.others.iter().flat_map(of).collect()
}

/// For the tests of what the title is made to do with them: what `peer_id` said, and what is said of this player's.
#[cfg(test)]
pub(crate) fn leonida_heard_fires(peer_id: u32, fires: Vec<Fire>) {
    let mut burns = burns();
    burns.others.retain(|o| o.peer_id != peer_id);
    let (thrown, fires_stamp) = (Vec::new(), Some(1));
    burns.others.push(TheirBurns { peer_id, fires, fires_stamp, thrown, thrown_stamp: None, thrown_ms: 0 });
}

/// How many explosions of this game's were told lately.
#[cfg(test)]
pub(crate) fn leonida_blasts_told() -> usize {
    COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).recent_local_explosions.len()
}

#[cfg(test)]
pub(crate) fn leonida_own_fires() -> Vec<Fire> {
    burns().fires.clone()
}

/// The session is over.
pub fn leonida_forget_burns() {
    let mut burns = burns();
    burns.fires.clear();
    burns.thrown.clear();
    burns.others.clear();
}

/// Says both, when it is time. In a session with a door only: an older engine has no use for the packet.
fn say_burns(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() {
        return;
    }
    let mut burns = burns();
    let burns = &mut *burns;
    burns.others.retain(|o| rt.peers.iter().any(|p| p.peer_id == o.peer_id));
    let packet = |msg| BurnsPacket { peer_id: rt.local_peer_id, at_ms: now_ms as u32, msg };
    let fires: Vec<u16> = burns.fires.iter().map(|f| f.id).collect();
    let since = now_ms.saturating_sub(burns.fires_said_ms);
    let changed = fires != burns.fires_said;
    let every = match () {
        () if changed || now_ms.saturating_sub(burns.fires_changed_ms) < CHANGED_MS => FIRES_SOONEST_MS,
        () if fires.is_empty() => NOTHING_EVERY_MS,
        () => FIRES_AGAIN_MS,
    };
    if since >= every {
        if changed {
            burns.fires_changed_ms = now_ms;
        }
        burns.fires.truncate(MAX_FIRES);
        send_raw_to_all_locked(rt, &packet(BurnsMsg::Fires(burns.fires.clone())).encode());
        (burns.fires_said, burns.fires_said_ms) = (fires, now_ms);
    }
    let thrown: Vec<(u16, u8)> = burns.thrown.iter().map(|t| (t.id, t.flags)).collect();
    let since = now_ms.saturating_sub(burns.thrown_said_ms);
    let flies = burns.thrown.iter().any(|t| t.flags & menyoo_mp_proto::burns::THROWN_RESTS == 0);
    let changed = thrown != burns.thrown_said;
    let fresh = flies || now_ms.saturating_sub(burns.thrown_changed_ms) < CHANGED_MS;
    let every = if fresh { FLIES_EVERY_MS } else { NOTHING_EVERY_MS };
    // (What is new or over is said at once.)
    if since >= every || changed {
        if changed {
            burns.thrown_changed_ms = now_ms;
        }
        burns.thrown.truncate(MAX_THROWN);
        send_raw_to_all_locked(rt, &packet(BurnsMsg::Thrown(burns.thrown.clone())).encode());
        (burns.thrown_said, burns.thrown_said_ms) = (thrown, now_ms);
    }
}

/// A player said it; a direct host tells the others.
fn hear_burns(rt: &CoopRuntime, heard: BurnsPacket, passes_on: bool) {
    let Some(peer) = rt.peers.iter().find(|p| p.peer_id == heard.peer_id) else { return };
    if passes_on {
        for other in rt.peers.iter().filter(|o| o.peer_id != heard.peer_id) {
            send_udp_locked(rt, &heard.encode(), other.addr);
        }
    }
    let near = |at: [f32; 3]| peer.has_valid_pose && dist3(at, peer.last_pos) <= BURNS_REACH_M;
    let mut burns = burns();
    let i = burns.others.iter().position(|o| o.peer_id == heard.peer_id).unwrap_or_else(|| {
        let peer_id = heard.peer_id;
        let none = TheirBurns {
            peer_id,
            fires: Vec::new(),
            fires_stamp: None,
            thrown: Vec::new(),
            thrown_stamp: None,
            thrown_ms: 0,
        };
        burns.others.push(none);
        burns.others.len() - 1
    });
    let theirs = &mut burns.others[i];
    let newer = |last: Option<u32>| last.is_none_or(|last| heard.at_ms.wrapping_sub(last) as i32 >= 0);
    match heard.msg {
        BurnsMsg::Fires(all) if newer(theirs.fires_stamp) => {
            theirs.fires = all.into_iter().filter(|f| near(f.pos)).collect();
            theirs.fires_stamp = Some(heard.at_ms);
        }
        BurnsMsg::Thrown(all) if newer(theirs.thrown_stamp) => {
            theirs.thrown = all.into_iter().filter(|t| near(t.pos)).collect();
            theirs.thrown_stamp = Some(heard.at_ms);
            let half = peer.ways.clock.rtt_ms().or(rt.last_rtt_ms).unwrap_or(0).min(GUESSED_RTT_MS) / 2;
            theirs.thrown_ms =
                peer.ways.clock.ours(heard.at_ms).unwrap_or_else(|| (coop_now_ms() as u32).wrapping_sub(half));
        }
        _ => {}
    }
}
