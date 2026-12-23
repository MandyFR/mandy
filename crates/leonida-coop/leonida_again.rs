// One of the host's cars or passers-by that does not stay here, included into `hook.rs`. Written for Leonida.
//
// The title may take one away as soon as it is made: where the ground is not loaded yet, where there is no room for it. It
// was made again a tenth of a second later, and again: sixteen a second for the first forty seconds of a real session, each
// seen for a moment. One that goes within a few seconds is now asked for again after half a second, a second, two, up to
// half a minute; one that stayed begins anew.

/// Less than this is no stay.
const A_STAY_MS: u64 = 5_000;
const FIRST_WAIT_MS: u64 = 500;
const LONGEST_WAIT_MS: u64 = 30_000;
/// A mission's own are needed: never longer than this.
const LONGEST_FOR_A_MISSION_MS: u64 = 2_000;
const AGAIN_KEPT: usize = 256;

#[derive(Clone, Copy, Debug)]
struct ComesAndGoes {
    who: (bool, u32),
    made_ms: u64,
    /// How often it went at once, one time after the other.
    times: u32,
    gone_ms: u64,
}

static COME_AND_GO: Mutex<Vec<ComesAndGoes>> = Mutex::new(Vec::new());

impl ComesAndGoes {
    fn wait_ms(&self, mission: bool) -> u64 {
        let most = if mission { LONGEST_FOR_A_MISSION_MS } else { LONGEST_WAIT_MS };
        match self.times {
            0 => 0,
            n => (FIRST_WAIT_MS << (n - 1).min(16)).min(most),
        }
    }
}

fn now_stands(all: &mut Vec<ComesAndGoes>, who: (bool, u32), now_ms: u64) {
    if let Some(one) = all.iter_mut().find(|o| o.who == who) {
        one.made_ms = now_ms;
        return;
    }
    if all.len() >= AGAIN_KEPT {
        all.remove(0);
    }
    all.push(ComesAndGoes { who, made_ms: now_ms, times: 0, gone_ms: 0 });
}

fn now_gone(all: &mut [ComesAndGoes], who: (bool, u32), now_ms: u64) {
    if let Some(one) = all.iter_mut().find(|o| o.who == who) {
        let stayed = now_ms.saturating_sub(one.made_ms) >= A_STAY_MS;
        (one.times, one.gone_ms) = (if stayed { 0 } else { one.times + 1 }, now_ms);
    }
}

fn is_to_wait(all: &[ComesAndGoes], who: (bool, u32), mission: bool, now_ms: u64) -> bool {
    all.iter().any(|o| o.who == who && now_ms.saturating_sub(o.gone_ms) < o.wait_ms(mission))
}

fn come_and_go() -> std::sync::MutexGuard<'static, Vec<ComesAndGoes>> {
    COME_AND_GO.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of the host's stands here now.
fn host_thing_made(is_veh: bool, net_id: u32) {
    crate::meter::made(is_veh, net_id);
    now_stands(&mut come_and_go(), (is_veh, net_id), hook_monotonic_ms());
}

/// The title took it away, or it turned out to be a player's: the same car can go round and round that way too.
fn host_thing_went(is_veh: bool, net_id: u32, why: crate::meter::Why) {
    crate::meter::went(is_veh, net_id, why);
    now_gone(&mut come_and_go(), (is_veh, net_id), hook_monotonic_ms());
}

#[cfg(test)]
mod leonida_again_tests {
    use super::*;

    #[test]
    fn one_that_does_not_stay_is_asked_for_less_and_less() {
        let (mut all, car) = (Vec::new(), (true, 7));
        // The title takes it away the update after, for two minutes on end; looked at every tenth of a second.
        let (mut made, mut stands) = (0, false);
        for now in (0..120_000u64).step_by(100) {
            if stands {
                now_gone(&mut all, car, now);
                stands = false;
            } else if !is_to_wait(&all, car, false, now) {
                now_stands(&mut all, car, now);
                (made, stands) = (made + 1, true);
            }
        }
        assert!((7..=11).contains(&made), "{made} times in two minutes, not six hundred");
        assert!(is_to_wait(&all, car, false, 120_000) && !is_to_wait(&all, (false, 7), false, 120_000));
        assert!(!is_to_wait(&all, car, true, all[0].gone_ms + 2_000), "a mission's own is asked for sooner");
        // It stays at last, and goes much later: at once again.
        now_stands(&mut all, car, 200_000);
        now_gone(&mut all, car, 230_000);
        assert!(!is_to_wait(&all, car, false, 230_000));
    }
}
