// A game that stands still - a hitch of a quarter of a second, a loading, the map, another window in front - and its player
// with it: included into `coop.rs` so it can read its session. Written for Leonida.
//
// The others carry a player on along the way they had, and a car at 30 m/s went on for as long as its player's PC was busy,
// eight metres in a hitch; after a loading of 20 s the player was gone. The thread that reads the packets sees that no
// update of the game comes, and says for it that its player stands, where they were last.

/// When the last update of the game was, by [`coop_now_ms`] (0: none yet), and how long one takes as a rule, in 1/16 ms.
static LAST_UPDATE_MS: AtomicU64 = AtomicU64::new(0);
static UPDATE_TAKES: AtomicU32 = AtomicU32::new(0);

/// Said again so often while it lasts: a loading may be longer than the silence a player is taken away for.
const STANDS_AGAIN_MS: u64 = 250;

/// How long without an update is a halt, for a game whose updates take `takes_ms`.
fn is_a_halt(since_ms: u64, takes_ms: f32) -> bool {
    since_ms as f32 >= (1.8 * takes_ms + 12.0).clamp(45.0, 250.0)
}

/// An update of the game began, `dt` s after the last.
fn note_update(now_ms: u64, dt: f32) {
    let (was, is) = (UPDATE_TAKES.load(Ordering::Relaxed) as f32, dt * 16_000.0);
    // (One that was a halt says nothing of the others.)
    if was == 0.0 {
        UPDATE_TAKES.store(is as u32, Ordering::Relaxed);
    } else if !is_a_halt((dt * 1000.0) as u64, was / 16.0) || is < was {
        UPDATE_TAKES.store((was + (is - was) * 0.1) as u32, Ordering::Relaxed);
    } else {
        UPDATE_TAKES.store((was + (is - was) * 0.02) as u32, Ordering::Relaxed);
    }
    LAST_UPDATE_MS.store(now_ms, Ordering::Release);
}

/// Called every few ms by the thread that reads the packets (`receive.rs`): never waits.
fn watch_for_a_halt() {
    let last = LAST_UPDATE_MS.load(Ordering::Acquire);
    let now_ms = coop_now_ms();
    let takes = UPDATE_TAKES.load(Ordering::Relaxed) as f32 / 16.0;
    if last == 0 || !is_a_halt(now_ms.saturating_sub(last), takes) {
        return;
    }
    let Ok(mut rt) = COOP_RUNTIME.try_lock() else {
        return;
    };
    if rt.peers.is_empty() || now_ms.saturating_sub(rt.stood_ms) < STANDS_AGAIN_MS {
        return;
    }
    let Some(said) = &rt.last_said else { return };
    let stands = CoopPacket {
        seq: rt.seq.wrapping_add(1),
        tx_stamp_ms: now_ms as u32,
        vel: [0.0; 3],
        veh_yaw_rate_deg_s: 0.0,
        veh_throttle_brake: 0,
        action_flags: said.action_flags & !TX_ACTION_IMPULSE_MASK,
        ..said.clone()
    }
    .encode();
    (rt.seq, rt.stood_ms) = (rt.seq.wrapping_add(1), now_ms);
    send_raw_to_all_locked(&rt, &stands);
}

#[cfg(test)]
mod leonida_halt_tests {
    use super::*;

    #[test]
    fn a_long_update_is_a_halt_and_a_slow_game_is_not_one() {
        for (takes, usual, halt) in [
            (16.7, 40, 50),
            (36.0, 70, 80),
            (67.0, 120, 140),
            (200.0, 240, 260),
        ] {
            assert!(
                !is_a_halt(usual, takes) && is_a_halt(halt, takes),
                "{takes} ms an update"
            );
        }
    }
}
