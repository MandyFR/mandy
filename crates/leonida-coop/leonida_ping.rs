// How long a word takes to each friend and back, all the time: included into `coop.rs`, after `leonida_course.rs`. Written for
// Leonida.
//
// The host of a direct session had one measure, of when the first friend came: how long after its own last question the first
// packet was there. When all had left and another came that question was minutes old, and the host had them ten seconds away for
// the rest of the session. That was shown; and it was sent by. A place is no slower to send for the way being long, but the
// engine sent the player's own at a third of the pace from 200 ms on. One guest of two saw the host twenty times a second.
//
// Each player's clock is asked for once a second (`ask_the_time`), and the answers say how far each is, at the host's as at a
// guest's. That is theirs, and gone with them. Who does not answer, for their game is too old, is not known: "?", and told as
// often as anybody. Nothing is sent less often for the way being long, only for packets that are lost (`leonida_heard_net.rs`),
// and forty times a second through a relay, which takes no more than so many.

/// At each update, before anything goes by it.
fn note_there_and_back(rt: &mut CoopRuntime, now_ms: u64) {
    let mut farthest: Option<(u32, u32)> = None;
    for p in &mut rt.peers {
        let lately = p.ways.clock.lately(now_ms as u32);
        p.rtt_ms = lately.map_or(0, |(ms, _)| ms.clamp(1, 9_999) as u16);
        farthest = farthest.max(lately);
    }
    // (Behind a relay, and at a guest's of a direct session, the engine has a measure of the session's own.)
    if is_direct_host(rt) {
        rt.last_rtt_ms = farthest.map(|f| f.0);
        rt.last_jitter_ms = farthest.map(|f| f.1);
        COOP_RTT_MS.store(rt.last_rtt_ms.unwrap_or(u32::MAX), Ordering::Relaxed);
        COOP_JITTER_MS.store(rt.last_jitter_ms.unwrap_or(u32::MAX), Ordering::Relaxed);
    }
}

/// Who is behind a relay has this player's place so often, wherever they are. A relay passes on 1,200 packets a second of each
/// player and drops the rest of that second, whatever they are, and what goes to seven friends is seven packets. With a street
/// as full as it gets, 700 of them, and sixty places a second that would be 1,120; in a game of 80 pictures, 1,260.
const BY_RELAY_EVERY_MS: u64 = 25;

fn is_by_relay(rt: &CoopRuntime, peer: &RemotePeer) -> bool {
    rt.relay_addr.is_some() && !rt.room_code.is_zero() && !peer.direct_verified
}

/// Whether they are to have it now. One packet is for all of them, so they have one time.
fn relay_is_due(rt: &CoopRuntime, now_ms: u64, frame_s: f32) -> bool {
    let told = rt.peers.iter().filter(|p| is_by_relay(rt, p)).map(|p| p.last_tx_to_peer_ms).max();
    told.is_some_and(|told| is_due(now_ms.saturating_sub(told), BY_RELAY_EVERY_MS, frame_s))
}

/// This player's place goes to all behind the relay, or to none of them, and to who is at these addresses.
fn note_told(rt: &mut CoopRuntime, by_relay: bool, straight: &[SocketAddr], now_ms: u64) {
    let relayed: Vec<bool> = rt.peers.iter().map(|p| is_by_relay(rt, p)).collect();
    let told = rt.peers.iter().zip(&relayed).filter(|(_, is)| **is).map(|(p, _)| p.last_tx_to_peer_ms).max().unwrap_or(0);
    // (From when it was due, not from when there was a picture: forty a second and no thirty in a game of sixty pictures.)
    let due = told + BY_RELAY_EVERY_MS;
    let next = if now_ms.abs_diff(due) <= BY_RELAY_EVERY_MS { due } else { now_ms };
    for (p, relayed) in rt.peers.iter_mut().zip(relayed) {
        if relayed && by_relay {
            p.last_tx_to_peer_ms = next;
        } else if !relayed && straight.contains(&p.addr) {
            p.last_tx_to_peer_ms = now_ms;
        } else {
            continue;
        }
        p.ways.told += 1;
    }
}

/// Each friend's name and how far they are, for a host; nobody at a guest's, who has the host alone to know of.
fn pings_of(rt: &CoopRuntime) -> Vec<(String, Option<u32>)> {
    if rt.mode != COOP_MODE_HOST {
        return Vec::new();
    }
    rt.peers.iter().map(|p| (p.name.clone(), ping_of(p))).collect()
}

fn ping_of(peer: &RemotePeer) -> Option<u32> {
    (peer.rtt_ms != 0).then_some(u32::from(peer.rtt_ms))
}

/// What the session is said to be away: at a host's the farthest friend of those that are known, before the way to the relay.
fn ping_shown(rt: &CoopRuntime) -> Option<u32> {
    let farthest = || rt.peers.iter().filter_map(ping_of).max();
    if rt.mode == COOP_MODE_HOST { farthest().or(rt.last_rtt_ms) } else { rt.last_rtt_ms }
}

/// When the log had it last.
static PINGS_SAID_MS: AtomicU64 = AtomicU64::new(0);

/// Every ten seconds, for the log: how far each player is, and how often this one's place went to them.
fn say_there_and_back(rt: &mut CoopRuntime, now_ms: u64) {
    const EVERY_MS: u64 = 10_000;
    let passed = now_ms.saturating_sub(PINGS_SAID_MS.load(Ordering::Relaxed));
    if passed < EVERY_MS {
        return;
    }
    let is_first = PINGS_SAID_MS.swap(now_ms.max(1), Ordering::Relaxed) == 0 || passed > 2 * EVERY_MS;
    let said = there_and_back_of_each(rt, passed, now_ms);
    if !is_first && !said.is_empty() {
        tracing::info!(target: "leonida_coop::meter", "online, how far each is and how often they are told: {said}");
    }
}

fn there_and_back_of_each(rt: &mut CoopRuntime, passed_ms: u64, now_ms: u64) -> String {
    let each = rt.peers.iter_mut().enumerate().map(|(i, p)| {
        let places = std::mem::take(&mut p.ways.told) as f32 * 1_000.0 / passed_ms as f32;
        let way = p.ways.clock.lately(now_ms as u32).map_or("? ms".to_owned(), |(ms, by)| format!("{ms} ms (varies by {by})"));
        format!("player {}: {places:.0} places a second to them, {way} there and back", i + 1)
    });
    each.collect::<Vec<_>>().join("; ")
}
