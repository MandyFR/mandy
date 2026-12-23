// A game that stands still - a hitch of a quarter of a second, a loading, the map, another window in front - and its player
// with it: included into `coop.rs` so it can read its session. Written for Leonida.
//
// The others carry a player on along the way they had, and a car at 30 m/s went on for as long as its player's PC was busy,
// eight metres in a hitch; after a loading of 20 s the player was gone. The thread that reads the packets sees that no
// update of the game comes, and says for it that its player stands, where the game will have them next.

/// When the last update of the game was, by [`coop_now_ms`] (0: none yet), and how long one takes as a rule, in 1/16 ms.
static LAST_UPDATE_MS: AtomicU64 = AtomicU64::new(0);
static UPDATE_TAKES: AtomicU32 = AtomicU32::new(0);

/// How much of a long update the title makes up for in the next one, in ms: after a second without an update nobody has
/// gone a second further. It is learnt from this PC's own player ([`note_update`]); this until then.
static MADE_UP_MS: AtomicU32 = AtomicU32::new(100);

/// Said again so often while it lasts: a loading may be longer than the silence a player is taken away for.
const STANDS_AGAIN_MS: u64 = 250;

/// How long without an update is a halt, for a game whose updates take `takes_ms` and that makes up for `made_up_ms`.
fn is_a_halt(since_ms: u64, takes_ms: f32, made_up_ms: f32) -> bool {
    since_ms as f32 >= (1.8 * takes_ms + 12.0).max(made_up_ms).clamp(45.0, 250.0)
}

/// Where this PC's player was at the last update, and how fast.
type Went = (u64, [f32; 3], [f32; 3]);

/// Of an update that came `gap_ms` after the last, how much of that time the player was moved on by, in ms; `None` when
/// that cannot be told: they stood, or turned, or are somewhere else.
fn made_up_for(gap_ms: u64, (_, from, was): Went, to: [f32; 3], is: [f32; 3]) -> Option<f32> {
    let speed = dist3(was, [0.0; 3]);
    let same = dist3(was, is) < 0.25 * speed;
    if !(120..2_000).contains(&gap_ms) || speed < 5.0 || !same {
        return None;
    }
    let way: f32 = (0..3).map(|i| (to[i] - from[i]) * was[i] / speed).sum();
    let ms = way / speed * 1000.0;
    (-20.0..gap_ms as f32 * 1.2)
        .contains(&ms)
        .then_some(ms.max(0.0))
}

/// An update of the game began, `dt` s after the last.
fn note_update(rt: &mut CoopRuntime, now_ms: u64, dt: f32, local: &LocalCoopFrame) {
    let (was, is) = (UPDATE_TAKES.load(Ordering::Relaxed) as f32, dt * 16_000.0);
    // (One that was a halt says little of the others.)
    let weight = if is < 2.0 * was { 0.1 } else { 0.02 };
    let takes = if was == 0.0 {
        is
    } else {
        was + (is - was) * weight
    };
    UPDATE_TAKES.store(takes as u32, Ordering::Relaxed);
    let pos = if local.in_vehicle {
        local.veh_pos
    } else {
        local.pos
    };
    if let Some(went) = rt.went.replace((now_ms, pos, local.vel))
        && let Some(ms) = made_up_for(now_ms.saturating_sub(went.0), went, pos, local.vel)
    {
        let known = MADE_UP_MS.load(Ordering::Relaxed) as f32;
        MADE_UP_MS.store((known + (ms - known) * 0.4) as u32, Ordering::Relaxed);
        tracing::debug!(
            "online: no update for {} ms, and this player went on by {ms:.0} ms of their way",
            now_ms.saturating_sub(went.0)
        );
    }
    LAST_UPDATE_MS.store(now_ms, Ordering::Release);
}

/// The most of what came that waits for the next update.
const KEPT_MEANWHILE: usize = 256;

/// A packet that came while no update did, opened (`door_lets_in`).
struct Early {
    src: SocketAddr,
    came_ms: u64,
    bytes: Vec<u8>,
    passed_on: bool,
}

impl Early {
    /// As `Receiver::recv` gives one.
    fn read(&self, out: &mut [u8]) -> std::io::Result<(usize, SocketAddr, u64)> {
        let n = self.bytes.len().min(out.len());
        out[..n].copy_from_slice(&self.bytes[..n]);
        Ok((n, self.src, self.came_ms))
    }
}

/// What came while no update did, for the next one.
struct Meanwhile {
    packets: std::collections::VecDeque<Early>,
    at_door: Vec<AtDoor>,
}

impl Meanwhile {
    const fn new() -> Self {
        Self {
            packets: std::collections::VecDeque::new(),
            at_door: Vec::new(),
        }
    }
}

/// The guests of a direct session see each other through its host: while the host's game stands still, its thread passes
/// on what they do, or they would all stand still with it, and be gone from each other's after 20 s.
fn pass_on(rt: &mut CoopRuntime, now_ms: u64) {
    if !is_direct_host(rt) || rt.door.is_none() || rt.peers.len() < 2 {
        return;
    }
    let mut buf = [0u8; 2_048];
    for _ in 0..64 {
        let next = rt.receiver.as_ref().map(|r| r.recv(&mut buf));
        let Some(Ok((mut n, src, came_ms))) = next else {
            break;
        };
        let src = canonicalize_socket_addr(src);
        let mut seen = Vec::new();
        let is_in = door_lets_in(rt, src, &mut buf, &mut n, &mut seen);
        if rt.meanwhile.at_door.len() < KEPT_MEANWHILE {
            rt.meanwhile.at_door.append(&mut seen);
        }
        if !is_in || n < 8 {
            continue;
        }
        let bytes = buf[..n].to_vec();
        let mut passed_on = false;
        let packet = MycpPacket::decode(&bytes).filter(|p| direct_sender_ok(rt, src, p));
        let is_there = |id: u32| rt.peers.iter().any(|p| p.peer_id == id);
        match &packet {
            Some(what @ MycpPacket::State(p)) if p.kind == PKT_STATE && is_there(p.peer_id) => {
                if !within_rx_budget(&mut rt.rx_budgets, what, now_ms) {
                    continue;
                }
                // (As in the update: never the word of a guest that it is the host.)
                let flags = p.flags & !FLAG_IS_HOST;
                let said = CoopPacket { flags, ..p.clone() }.encode();
                for other in rt.peers.iter().filter(|o| o.peer_id != p.peer_id) {
                    send_udp_locked(rt, &said, other.addr);
                }
                // The update needs where they are, not where they were.
                rt.meanwhile
                    .packets
                    .retain(|e| !e.passed_on || e.src != src);
                passed_on = true;
            }
            Some(
                what @ (MycpPacket::Sure(SurePacket { to, .. })
                | MycpPacket::Time(TimePacket { to, .. })),
            ) if *to != rt.local_peer_id => {
                if is_there(*to) && within_rx_budget(&mut rt.rx_budgets, what, now_ms) {
                    send_raw_to_peer_locked(rt, *to, None, &bytes);
                }
                continue;
            }
            _ => {}
        }
        if rt.meanwhile.packets.len() >= KEPT_MEANWHILE {
            rt.meanwhile.packets.pop_front();
        }
        rt.meanwhile.packets.push_back(Early {
            src,
            came_ms,
            bytes,
            passed_on,
        });
    }
}

/// Called every few ms by the thread that reads the packets (`receive.rs`): never waits for long.
fn watch_for_a_halt() {
    let last = LAST_UPDATE_MS.load(Ordering::Acquire);
    let now_ms = coop_now_ms();
    let takes = UPDATE_TAKES.load(Ordering::Relaxed) as f32 / 16.0;
    let made_up = MADE_UP_MS.load(Ordering::Relaxed) as f32;
    if last == 0 || !is_a_halt(now_ms.saturating_sub(last), takes, made_up) {
        return;
    }
    let Ok(mut rt) = COOP_RUNTIME.try_lock() else {
        return;
    };
    pass_on(&mut rt, now_ms);
    if rt.peers.is_empty() || now_ms.saturating_sub(rt.stood_ms) < STANDS_AGAIN_MS {
        return;
    }
    let Some(said) = &rt.last_said else { return };
    let on = |pos: [f32; 3]| std::array::from_fn(|i| pos[i] + said.vel[i] * made_up / 1000.0);
    let stands = CoopPacket {
        seq: rt.seq.wrapping_add(1),
        tx_stamp_ms: now_ms as u32,
        pos: on(said.pos),
        veh_pos: if (said.flags & FLAG_IN_VEHICLE) != 0 {
            on(said.veh_pos)
        } else {
            said.veh_pos
        },
        vel: [0.0; 3],
        veh_yaw_rate_deg_s: 0.0,
        veh_throttle_brake: 0,
        action_flags: said.action_flags & !TX_ACTION_IMPULSE_MASK,
        ..said.clone()
    }
    .encode();
    (rt.seq, rt.stood_ms) = (rt.seq.wrapping_add(1), now_ms);
    rt.moments.said = Some(now_ms as u32);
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
            let is = |ms, made_up| is_a_halt(ms, takes, made_up);
            assert!(!is(usual, 0.0) && is(halt, 0.0), "{takes} ms an update");
            assert!(!is(halt.min(99), 100.0), "the title makes up for that");
        }
        assert!(
            is_a_halt(300, 16.7, 900.0),
            "a quarter of a second is one, whatever was learnt"
        );
    }

    #[test]
    fn what_the_title_makes_up_for_is_seen_from_the_way_of_its_player() {
        let north = |v: f32| [0.0, v, 0.0];
        let was = (0, north(100.0), north(20.0));
        let after = |gap, y: f32, v: f32| made_up_for(gap, was, north(y), north(v));
        // 300 ms without an update, and 2 m further at 20 m/s.
        assert!((after(300, 102.0, 20.0).unwrap() - 100.0).abs() < 0.1);
        assert!((after(300, 106.0, 19.0).unwrap() - 300.0).abs() < 0.1);
        assert_eq!(after(300, 100.0, 20.0), Some(0.0));
        // An update like the others, a crash, another place: nothing.
        for (gap, y, v) in [
            (36, 100.7, 20.0),
            (300, 102.0, 3.0),
            (300, 180.0, 20.0),
            (9_000, 102.0, 20.0),
        ] {
            assert_eq!(after(gap, y, v), None, "{gap} ms");
        }
        assert_eq!(
            made_up_for(300, (0, [0.0; 3], north(1.0)), north(0.1), north(1.0)),
            None
        );
    }
}
