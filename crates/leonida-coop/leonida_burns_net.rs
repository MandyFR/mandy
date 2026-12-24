// What a player blows up and sets on fire, between the engines: included into `coop.rs`. Written for Leonida.

/// Two explosions of one kind this near each other, a moment apart, are one that is told twice.
const SAME_BLAST_M: f32 = 0.5;
/// How many explosions of this player's are told in a second: as many as the others take of one player, each said twice.
const BLASTS_A_SECOND: usize = RxClass::Blast.per_second() as usize / 2;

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

/// Whether player `id` is the one whose streets these are.
pub fn leonida_is_the_host(id: u32) -> bool {
    COOP_RUNTIME.try_lock().is_ok_and(|rt| speaks_for_host(&rt, id))
}

/// Whether `veh`, a vehicle of this game, is one the others have as well: in the streets a host shares, or one that a player
/// of the session drove. (Not known at this moment: it is.)
pub fn leonida_is_shared_vehicle(veh: u64) -> bool {
    is_world_sync_authority() && proximity_traffic_sync_enabled()
        || COOP_RUNTIME.try_lock().map_or(true, |rt| rt.veh_ownership.iter().any(|r| r.local_veh_ptr == veh))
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

use menyoo_mp_proto::burns::{
    BurnsMsg, BurnsPacket, Cloud, Fire, MAX_CLOUDS, MAX_FIRES, MAX_STREETS, MAX_THROWN, Thrown,
};

/// Fires are said when one begins or ends, this long after the last word at the soonest, a few times more, this far apart, in
/// case that is lost, and again now and then.
const FIRES_SOONEST_MS: u64 = 50;
const FIRES_REPEATED_MS: u64 = 150;
const FIRES_AGAIN_MS: u64 = 1_000;
/// For this long after a change it is said again as often as may be.
const CHANGED_MS: u64 = 750;
/// What flies is said this often, and what rests or that there is nothing, this often.
const FLIES_EVERY_MS: u64 = 33;
const NOTHING_EVERY_MS: u64 = 2_000;
/// Who burned, and what burned in the streets, is said to be out for so long: what was heard last stands until another word
/// comes or the player is gone, and one who hears nothing for [`PEER_SILENCE_TIMEOUT`] has them gone.
///
/// It stood for three and a half seconds. A host whose game stood still for three (a loading, a hitch on top of a lost
/// packet) had all that burned in its streets go out in the others' games and be lit again; so had one of whom three words
/// in a row were lost.
const OUT_SAID_FOR_MS: u64 = PEER_SILENCE_TIMEOUT.as_millis() as u64 + 10_000;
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
    /// Whether they burn themselves.
    alight: bool,
    alight_stamp: Option<u32>,
    clouds: Vec<Cloud>,
    clouds_stamp: Option<u32>,
    clouds_ms: u64,
    /// What burns in the streets, if they are the host.
    streets: Vec<u32>,
    streets_stamp: Option<u32>,
}

impl TheirBurns {
    const fn none(peer_id: u32) -> Self {
        Self {
            peer_id,
            fires: Vec::new(),
            fires_stamp: None,
            thrown: Vec::new(),
            thrown_stamp: None,
            thrown_ms: 0,
            alight: false,
            alight_stamp: None,
            clouds: Vec::new(),
            clouds_stamp: None,
            clouds_ms: 0,
            streets: Vec::new(),
            streets_stamp: None,
        }
    }
}

/// When a kind of word was said last, and when it last changed.
#[derive(Clone, Copy)]
struct Word {
    said_ms: u64,
    changed_ms: u64,
}

impl Word {
    const NONE: Self = Self { said_ms: 0, changed_ms: 0 };

    /// Whether it is to be said now: soon after a change and a few times more, and every `unchanged_ms` after that.
    fn is_due(&mut self, changed: bool, unchanged_ms: u64, now_ms: u64) -> bool {
        let fresh = changed || self.changed_ms != 0 && now_ms.saturating_sub(self.changed_ms) < CHANGED_MS;
        let soonest_ms = match (changed, fresh) {
            (true, _) => FIRES_SOONEST_MS,
            (false, true) => FIRES_REPEATED_MS,
            (false, false) => unchanged_ms,
        };
        if now_ms.saturating_sub(self.said_ms) < soonest_ms {
            return false;
        }
        if changed {
            self.changed_ms = now_ms;
        }
        self.said_ms = now_ms;
        true
    }

    /// How often what is said does so while nothing changes: that it burns, or that it does no more. Who never burned says
    /// nothing.
    fn again_ms(&self, burns: bool, now_ms: u64) -> u64 {
        let burned = self.changed_ms != 0 && now_ms.saturating_sub(self.changed_ms) < OUT_SAID_FOR_MS;
        match (burns, burned) {
            (true, _) => FIRES_AGAIN_MS,
            (false, true) => NOTHING_EVERY_MS,
            (false, false) => u64::MAX,
        }
    }
}

struct Burns {
    fires: Vec<Fire>,
    fires_said: Vec<u16>,
    fires_word: Word,
    thrown: Vec<Thrown>,
    thrown_said: Vec<(u16, u8)>,
    thrown_said_ms: u64,
    thrown_changed_ms: u64,
    alight: bool,
    alight_said: bool,
    alight_word: Word,
    clouds: Vec<Cloud>,
    /// Which were said, and where: to half a metre.
    clouds_said: Vec<(u16, [i32; 3])>,
    clouds_word: Word,
    streets: Vec<u32>,
    streets_said: Vec<u32>,
    streets_word: Word,
    others: Vec<TheirBurns>,
}

static BURNS: Mutex<Burns> = Mutex::new(Burns {
    fires: Vec::new(),
    fires_said: Vec::new(),
    fires_word: Word::NONE,
    thrown: Vec::new(),
    thrown_said: Vec::new(),
    thrown_said_ms: 0,
    thrown_changed_ms: 0,
    alight: false,
    alight_said: false,
    alight_word: Word::NONE,
    clouds: Vec::new(),
    clouds_said: Vec::new(),
    clouds_word: Word::NONE,
    streets: Vec::new(),
    streets_said: Vec::new(),
    streets_word: Word::NONE,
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

/// Whether this player's character burns.
pub fn leonida_say_alight(burns: bool) {
    self::burns().alight = burns;
}

/// The others who burn.
pub fn leonida_others_alight() -> Vec<u32> {
    burns().others.iter().filter(|o| o.alight).map(|o| o.peer_id).collect()
}

/// What burns in this game's streets, which are the others' too: by the numbers they know them by.
pub fn leonida_say_who_burns_there(all: Vec<u32>) {
    burns().streets = all;
}

/// What burns in the host's streets.
pub fn leonida_streets_alight() -> Vec<u32> {
    burns().others.iter().flat_map(|o| o.streets.iter().copied()).collect()
}

/// The smoke and the gas of this player's that hang in this game.
pub fn leonida_say_clouds(all: Vec<Cloud>) {
    burns().clouds = all;
}

/// Those of the others: whose, how old the word of it is in ms, and the cloud.
pub fn leonida_clouds_of_the_others() -> Vec<(u32, u32, Cloud)> {
    let now_ms = coop_now_ms();
    let of = |o: &TheirBurns| {
        let (peer, age) = (o.peer_id, now_ms.saturating_sub(o.clouds_ms) as u32);
        o.clouds.iter().map(move |c| (peer, age, *c)).collect::<Vec<_>>()
    };
    burns().others.iter().flat_map(of).collect()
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
    burns.others.push(TheirBurns { fires, fires_stamp: Some(1), ..TheirBurns::none(peer_id) });
}

/// The same of whether they burn; and what is said of this player.
#[cfg(test)]
pub(crate) fn leonida_heard_alight(peer_id: u32, alight: bool) {
    let mut burns = burns();
    burns.others.retain(|o| o.peer_id != peer_id);
    burns.others.push(TheirBurns { alight, ..TheirBurns::none(peer_id) });
}

#[cfg(test)]
pub(crate) fn leonida_own_alight() -> bool {
    burns().alight
}

/// The same of their smoke and gas, and this player's.
#[cfg(test)]
pub(crate) fn leonida_heard_clouds(peer_id: u32, clouds: Vec<Cloud>) {
    let mut burns = burns();
    burns.others.retain(|o| o.peer_id != peer_id);
    burns.others.push(TheirBurns { clouds, clouds_ms: coop_now_ms(), ..TheirBurns::none(peer_id) });
}

/// The same of what burns in the streets.
#[cfg(test)]
pub(crate) fn leonida_heard_streets(peer_id: u32, streets: Vec<u32>) {
    let mut burns = burns();
    burns.others.retain(|o| o.peer_id != peer_id);
    burns.others.push(TheirBurns { streets, ..TheirBurns::none(peer_id) });
}

#[cfg(test)]
pub(crate) fn leonida_own_streets() -> Vec<u32> {
    burns().streets.clone()
}

#[cfg(test)]
pub(crate) fn leonida_own_clouds() -> Vec<Cloud> {
    burns().clouds.clone()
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
    burns.alight = false;
    burns.clouds.clear();
    burns.streets.clear();
    burns.others.clear();
}

/// Says both, when it is time. In a session with a door only: an older engine has no use for the packet.
fn say_burns(rt: &CoopRuntime, now_ms: u64) {
    let mut burns = burns();
    let burns = &mut *burns;
    // (The last one's with them, too.)
    burns.others.retain(|o| rt.peers.iter().any(|p| p.peer_id == o.peer_id));
    if rt.door.is_none() || rt.peers.is_empty() {
        return;
    }
    // (Of who was the host and is it no more.)
    burns.others.iter_mut().filter(|o| !speaks_for_host(rt, o.peer_id)).for_each(|o| o.streets.clear());
    let packet = |msg| BurnsPacket { peer_id: rt.local_peer_id, at_ms: now_ms as u32, msg };
    let fires: Vec<u16> = burns.fires.iter().map(|f| f.id).collect();
    let again = if fires.is_empty() { NOTHING_EVERY_MS } else { FIRES_AGAIN_MS };
    if burns.fires_word.is_due(fires != burns.fires_said, again, now_ms) {
        burns.fires.truncate(MAX_FIRES);
        send_raw_to_all_locked(rt, &packet(BurnsMsg::Fires(burns.fires.clone())).encode());
        burns.fires_said = fires;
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
    let again = burns.alight_word.again_ms(burns.alight, now_ms);
    if burns.alight_word.is_due(burns.alight != burns.alight_said, again, now_ms) {
        send_raw_to_all_locked(rt, &packet(BurnsMsg::Alight(burns.alight)).encode());
        burns.alight_said = burns.alight;
    }
    burns.clouds.truncate(MAX_CLOUDS);
    let clouds: Vec<_> = burns.clouds.iter().map(|c| (c.id, c.pos.map(|v| (v * 2.0) as i32))).collect();
    let again = if clouds.is_empty() { u64::MAX } else { FIRES_AGAIN_MS };
    if burns.clouds_word.is_due(clouds != burns.clouds_said, again, now_ms) {
        send_raw_to_all_locked(rt, &packet(BurnsMsg::Clouds(burns.clouds.clone())).encode());
        burns.clouds_said = clouds;
    }
    burns.streets.truncate(MAX_STREETS);
    let again = burns.streets_word.again_ms(!burns.streets.is_empty(), now_ms);
    if burns.streets_word.is_due(burns.streets != burns.streets_said, again, now_ms) {
        send_raw_to_all_locked(rt, &packet(BurnsMsg::Streets(burns.streets.clone())).encode());
        burns.streets_said = burns.streets.clone();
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
        burns.others.push(TheirBurns::none(heard.peer_id));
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
        // (The streets are the host's to speak of.)
        BurnsMsg::Streets(all) if newer(theirs.streets_stamp) && speaks_for_host(rt, heard.peer_id) => {
            (theirs.streets, theirs.streets_stamp) = (all, Some(heard.at_ms));
        }
        BurnsMsg::Clouds(all) if newer(theirs.clouds_stamp) => {
            theirs.clouds = all.into_iter().filter(|c| near(c.pos)).collect();
            (theirs.clouds_stamp, theirs.clouds_ms) = (Some(heard.at_ms), coop_now_ms());
        }
        BurnsMsg::Alight(alight) if newer(theirs.alight_stamp) => {
            (theirs.alight, theirs.alight_stamp) = (alight, Some(heard.at_ms));
        }
        _ => {}
    }
}

#[cfg(test)]
mod leonida_burns_net_tests {
    use super::*;

    /// Who burned says that they do no more for longer than anybody who does not hear it has them there; who never did says
    /// nothing.
    #[test]
    fn that_it_is_out_is_said_for_as_long_as_it_may_not_have_been_heard() {
        let mut word = Word::NONE;
        let mut said = |from: u64, to: u64, burns: bool| -> Vec<u64> {
            let due = |ms: &u64| {
                let again = word.again_ms(burns, *ms);
                word.is_due(*ms == from && from > 1, again, *ms)
            };
            (from..to).filter(due).collect()
        };
        assert_eq!(said(1, 5_000, false), []);
        assert_eq!(said(5_000, 8_000, true), [5_000, 5_150, 5_300, 5_450, 5_600, 6_600, 7_600]);
        let out = said(8_000, 100_000, false);
        assert_eq!(out[..6], [8_000, 8_150, 8_300, 8_450, 8_600, 10_600]);
        assert!(out.windows(2).all(|w| w[1] - w[0] <= NOTHING_EVERY_MS));
        let last = out[out.len() - 1] - 8_000;
        assert!(last > PEER_SILENCE_TIMEOUT.as_millis() as u64 && last < OUT_SAID_FOR_MS, "{last}");
    }

    /// Who never burned, and never threw anything that smokes, says nothing of it: from the first moment on.
    #[test]
    fn what_never_was_is_not_said() {
        let mut word = Word::NONE;
        assert!((1..5_000).all(|ms| !word.is_due(false, u64::MAX, ms)));
        // It begins, and is over: said at once, a few times more, and no longer.
        let said: Vec<u64> = (5_000..9_000).filter(|ms| word.is_due(*ms == 5_000, u64::MAX, *ms)).collect();
        assert_eq!(said, [5_000, 5_150, 5_300, 5_450, 5_600]);
    }
}
