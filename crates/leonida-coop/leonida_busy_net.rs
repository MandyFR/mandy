// What the host's people do where they stand (`leonida-mp`'s `busy.rs`): the engine's side of it, included into `coop.rs`.
// Written for Leonida.
//
// The host looks at its people now and then (`leonida_busy.rs`) and gives the whole list here; what is new or other on it is
// said three times over, a tenth of a second apart, and everything again every four seconds.

pub(crate) use menyoo_mp_proto::busy::Busy;
use menyoo_mp_proto::busy::BusyPacket;

const BUSY_SOONEST_MS: u64 = 100;
const BUSY_AGAIN_MS: u64 = 4_000;
const BUSY_SAID: u8 = 3;
/// A word of the host's holds for this long: it comes again four times within it.
const BUSY_HOLDS_MS: u64 = 18_000;
const BUSY_KEPT: usize = 1_000;

struct AllBusy {
    /// This host's: what each does, how often that was said, and when last.
    own: std::collections::BTreeMap<u32, (Busy, u8, u64)>,
    /// For a guest: the host's time of the word, when it was heard, what it was, and when that was heard first.
    hosts: std::collections::BTreeMap<u32, (u32, u64, Busy, u64)>,
}

static ALL_BUSY: Mutex<AllBusy> = Mutex::new(AllBusy { own: std::collections::BTreeMap::new(), hosts: std::collections::BTreeMap::new() });

fn all_busy() -> std::sync::MutexGuard<'static, AllBusy> {
    ALL_BUSY.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_BUSY=0`: what the host's people do where they stand is neither told by this host nor done by this guest's:
/// they stand there, as before.
pub(crate) fn leonida_busy_is_told() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_BUSY")
}

/// All of this host's people who do something.
pub(crate) fn leonida_say_busy(now: &[Busy]) {
    let own = &mut all_busy().own;
    let there: std::collections::BTreeSet<u32> = now.iter().map(|one| one.net_id).collect();
    own.iter_mut().filter(|(id, was)| was.0.kind != 0 && !there.contains(id)).for_each(|(_, was)| (was.0.kind, was.1) = (0, 0));
    for one in now {
        let was = own.entry(one.net_id).or_insert((*one, 0, 0));
        // (Who sits moves a little.)
        if was.0.kind != one.kind || (0..3).any(|i| (was.0.at[i] - one.at[i]).abs() > 0.3) {
            (was.0, was.1) = (*one, 0);
        }
    }
}

/// What one of the host's people does, by its last word, and how long ago that was heard first. `None`: nothing.
pub(crate) fn leonida_what_they_do(net_id: u32) -> Option<(Busy, u64)> {
    let now_ms = coop_now_ms();
    let all = all_busy();
    let one = all.hosts.get(&net_id).filter(|one| now_ms.saturating_sub(one.1) < BUSY_HOLDS_MS && one.2.kind != 0)?;
    Some((one.2, now_ms.saturating_sub(one.3)))
}

fn forget_busy() {
    let mut all = all_busy();
    all.own.clear();
    all.hosts.clear();
}

/// Says it, when it is time, to the guests that have a list of their own: an older engine has no use for the packet.
fn say_busy(rt: &CoopRuntime, now_ms: u64) {
    if rt.mode != COOP_MODE_HOST {
        return;
    }
    let guests: Vec<u32> = rt.peers.iter().map(|p| p.peer_id).filter(|id| has_own_list(rt, *id)).collect();
    if guests.is_empty() || !leonida_busy_is_told() {
        // (Nothing is kept for nobody: whoever comes hears all of it from the start.)
        all_busy().own.clear();
        return;
    }
    let mut due = Vec::new();
    all_busy().own.retain(|_, (one, times, said_ms)| {
        let every_ms = if *times < BUSY_SAID { BUSY_SOONEST_MS } else { BUSY_AGAIN_MS };
        if *said_ms == 0 || now_ms.saturating_sub(*said_ms) >= every_ms {
            (*times, *said_ms) = (times.saturating_add(1), now_ms.max(1));
            due.push(*one);
        }
        one.kind != 0 || *times < BUSY_SAID
    });
    for packet in BusyPacket::of(rt.local_peer_id, now_ms as u32, &due) {
        let packet = packet.encode();
        for id in &guests {
            send_raw_to_peer_locked(rt, *id, None, &packet);
        }
    }
}

fn hear_busy(rt: &CoopRuntime, heard: BusyPacket, now_ms: u64) {
    if rt.mode != COOP_MODE_CLIENT || !speaks_for_host(rt, heard.host_peer_id) || !leonida_far_is_on() || !leonida_busy_is_told() {
        return;
    }
    let hosts = &mut all_busy().hosts;
    if hosts.len() >= BUSY_KEPT {
        hosts.retain(|_, one| now_ms.saturating_sub(one.1) < BUSY_HOLDS_MS);
    }
    for one in heard.people {
        let was = hosts.get(&one.net_id).copied();
        let old = was.is_some_and(|was| (heard.at_ms.wrapping_sub(was.0) as i32) < 0);
        if !old && (hosts.len() < BUSY_KEPT || was.is_some()) {
            let since_ms = was.filter(|was| was.2.kind == one.kind).map_or(now_ms, |was| was.3);
            hosts.insert(one.net_id, (heard.at_ms, now_ms, one, since_ms));
        }
    }
}

/// For the tests of what a guest does with it.
#[cfg(test)]
pub(crate) fn leonida_busy_for_tests(one: Busy, for_ms: u64) {
    let now_ms = coop_now_ms();
    all_busy().hosts.insert(one.net_id, (1, now_ms, one, now_ms.saturating_sub(for_ms)));
}

#[cfg(test)]
pub(crate) fn leonida_forget_busy_for_tests() {
    forget_busy();
}

/// What this host says of its people.
#[cfg(test)]
pub(crate) fn leonida_own_busy() -> Vec<Busy> {
    all_busy().own.values().map(|one| one.0).collect()
}
