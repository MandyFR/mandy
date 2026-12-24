// A line that is cut for a while, for a guest: included into `coop.rs`. Written for Leonida.
//
// The host's things go by the clock when nothing is heard of them: a person or a far car after 2.5 s, a near one after 4.5,
// the list of them after nine, and after ten the guest's own streets come back. Each of these is right for one thing the host
// does not speak of any more, or a host that shares no streets any more. When the line is cut nobody speaks of anything: the
// street around the guest was empty after three seconds, then full of others, and with the line it was the host's again.
//
// So while the host is there and is not heard of, nothing gets older: each of these clocks stands still. What went goes on for a
// moment and stands (`leonida-mp`'s `path.rs`), and all of it is there still when the line is back; or, when the host is taken
// for gone after [`PEER_SILENCE_TIMEOUT`], it goes, and the guest's own streets come back at once.
//
// (A host whose game hangs is not silent: the thread beside it speaks for it four times a second.)

/// So long without a word of the host's the line is taken for cut.
const CUT_AFTER_MS: u128 = 1_000;

/// `LEONIDA_ONLINE_CUT=0`: the host's streets go after a few seconds without a word, as before.
fn holds_while_cut() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let off = std::env::var("LEONIDA_ONLINE_CUT").is_ok_and(|v| v.trim() == "0");
        if off {
            tracing::info!("online: the host's streets go when the line is cut for some seconds (LEONIDA_ONLINE_CUT=0)");
        }
        !off
    })
}

/// How a guest hears their host.
#[derive(Clone, Copy, Debug)]
struct Hearing {
    /// The update before.
    looked_ms: u64,
    host: u32,
    cut_since_ms: u64,
}

impl Hearing {
    const NONE: Self = Self { looked_ms: 0, host: 0, cut_since_ms: 0 };
}

// ---- A host's side ----
//
// What stands is said three times and then seldom, harm until it is answered and for three seconds at the most, and that
// something is flat again three times: a guest whose line was cut meanwhile had a car stand where it was not for up to twenty
// seconds more, and one on fire, or repaired, as it was before for good. So whoever is back is told all of it again
// (`leonida_back.rs`).

/// A guest of this host's: whether nothing is heard of them, and how often they were back since they came.
#[derive(Clone, Copy, Debug)]
struct Back {
    guest: u32,
    silent: bool,
    times: u32,
}

static BACKS: Mutex<Vec<Back>> = Mutex::new(Vec::new());

fn backs() -> std::sync::MutexGuard<'static, Vec<Back>> {
    BACKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Once an update of a host's.
fn note_who_is_back(rt: &CoopRuntime, now: Instant) {
    let mut all = backs();
    all.retain(|b| rt.peers.iter().any(|p| p.peer_id == b.guest));
    for peer in &rt.peers {
        let silent = now.saturating_duration_since(peer.last_rx).as_millis() > CUT_AFTER_MS;
        match all.iter_mut().find(|b| b.guest == peer.peer_id) {
            Some(back) => {
                back.times += u32::from(back.silent && !silent);
                back.silent = silent;
            }
            None => all.push(Back { guest: peer.peer_id, silent, times: 0 }),
        }
    }
}

/// Most of what went to a guest in a while did not come (`leonida_heard_net.rs`), though they were heard all along: the line
/// was cut one way alone.
fn note_they_missed_it(guest: u32) {
    backs().iter_mut().filter(|b| b.guest == guest).for_each(|b| b.times += 1);
}

/// How often `guest` was back after a while without a word, or without what was said to them.
pub(crate) fn leonida_times_back(guest: u32) -> u32 {
    if !holds_while_cut() {
        return 0;
    }
    backs().iter().find(|b| b.guest == guest).map_or(0, |b| b.times)
}

/// They are back once more.
#[cfg(test)]
pub(crate) fn leonida_back_for_tests(guest: u32) {
    let mut all = backs();
    if all.iter().all(|b| b.guest != guest) {
        all.push(Back { guest, silent: false, times: 0 });
    }
    drop(all);
    note_they_missed_it(guest);
}

// ---- A guest's side ----

/// Whether this player is a guest who hears nothing of their host: silent for a second, taken for gone, or not met yet. Such a
/// session is left for another without a word; one with a host in it is not lost by an invitation that is typed.
pub fn leonida_host_is_silent() -> bool {
    let rt = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    let now = crate::clock::now();
    let heard = |p: &&RemotePeer| p.peer_id == rt.host_peer_id && now.saturating_duration_since(p.last_rx).as_millis() <= CUT_AFTER_MS;
    rt.mode == COOP_MODE_CLIENT && rt.peers.iter().find(heard).is_none()
}

/// By how much the clocks of the host's things here are still to be held, in ms (`hook.rs` has some of them).
static HELD_BY_MS: AtomicU64 = AtomicU64::new(0);

/// That, once.
pub(crate) fn leonida_held_by_ms() -> u64 {
    HELD_BY_MS.swap(0, Ordering::Relaxed)
}

/// Once an update, after what came was heard and before anything is looked at by the clock.
fn hold_the_hosts_streets(rt: &mut CoopRuntime, now: Instant, now_ms: u64) {
    if rt.mode != COOP_MODE_CLIENT {
        note_who_is_back(rt, now);
    }
    let before = rt.hearing;
    let host = rt.peers.iter().find(|p| p.peer_id == rt.host_peer_id && rt.mode == COOP_MODE_CLIENT);
    let silent = host.map(|h| now.saturating_duration_since(h.last_rx).as_millis() > CUT_AFTER_MS);
    let is_cut = silent == Some(true) && holds_while_cut();
    let passed = now_ms.saturating_sub(before.looked_ms);
    let by = if is_cut && before.looked_ms != 0 { passed } else { 0 };
    HELD_BY_MS.fetch_add(by, Ordering::Relaxed);
    let cut_since_ms = match (is_cut, before.cut_since_ms) {
        (true, 0) => {
            tracing::info!("online: nothing of the host for a second: its streets wait as they are");
            now_ms.max(1)
        }
        (true, since) => since,
        (false, 0) => 0,
        (false, since) => {
            let s = now_ms.saturating_sub(since) as f32 / 1_000.0 + 1.0;
            let how = if host.is_some() { "the host is heard again" } else { "the host is taken for gone" };
            tracing::info!("online: {how}, after {s:.1} s");
            0
        }
    };
    let host_id = host.map_or(0, |h| h.peer_id);
    // The host went for good while they were silent: so do their streets, and this player's own come back.
    let gone = before.host != 0 && host_id == 0 && before.cut_since_ms != 0;
    rt.hearing = Hearing { looked_ms: now_ms, host: host_id, cut_since_ms };
    if gone {
        HELD_BY_MS.store(0, Ordering::Relaxed);
        LEONIDA_HOST_TRAFFIC_MS.store(0, Ordering::Relaxed);
        LEONIDA_HOST_SAYS_NOBODY.store(false, Ordering::Relaxed);
        forget_named();
        return;
    }
    if by == 0 {
        return;
    }
    let heard = LEONIDA_HOST_TRAFFIC_MS.load(Ordering::Relaxed);
    if heard != 0 {
        LEONIDA_HOST_TRAFFIC_MS.store(heard + by, Ordering::Relaxed);
    }
    hold_the_names(by);
    hold_the_riders(by);
    if let Some(at) = &mut rt.last_world_sync_rx {
        *at += Duration::from_millis(by);
    }
}
