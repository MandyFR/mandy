// What the players make appear, between the packets and `share.rs`: included into `coop.rs` so it
// can read its session. Written for Leonida.

use menyoo_mp_proto::{Offer, OfferKind, ShareMsg, SharePacket};

/// The last list of each kind a player said, by its number, and when it came.
#[derive(Clone, Copy, Debug)]
struct LastSaid {
    peer: u32,
    kind: menyoo_mp_proto::ThingKind,
    seq: u16,
    at: Instant,
}

static LAST_SAID: Mutex<Vec<LastSaid>> = Mutex::new(Vec::new());
/// A list older than the last one is that player's old word only for this long: after a silence they may count anew.
const COUNTS_FOR: Duration = Duration::from_secs(3);

/// Whether a list of a player's is newer than the last one of that kind. With four players and more a list may come
/// twice, straight and through the relay, and an old one after the one that took something away would bring it back.
fn is_news(last: &mut Vec<LastSaid>, (peer, kind, seq): (u32, menyoo_mp_proto::ThingKind, u16), now: Instant) -> bool {
    last.retain(|l| now.saturating_duration_since(l.at) < COUNTS_FOR);
    let Some(l) = last.iter_mut().find(|l| (l.peer, l.kind) == (peer, kind)) else {
        last.push(LastSaid { peer, kind, seq, at: now });
        return true;
    };
    // (The number starts over at its end.)
    let newer = matches!(seq.wrapping_sub(l.seq), 1..0x8000);
    if newer {
        (l.seq, l.at) = (seq, now);
    }
    newer
}

/// Hands a player's packet to the title's update; a direct host passes it on to the others first,
/// as it does the players' other packets (a room's relay does so by itself).
fn leonida_shared(rt: &CoopRuntime, passes_on: bool, packet: SharePacket, actions: &mut CoopTickActions) {
    if packet.peer_id == 0 || packet.peer_id == rt.local_peer_id {
        return;
    }
    if let ShareMsg::Things { kind, .. } = packet.msg
        && !is_news(&mut LAST_SAID.lock().unwrap_or_else(|e| e.into_inner()), (packet.peer_id, kind, packet.seq), Instant::now())
    {
        return;
    }
    if passes_on {
        let encoded = packet.encode();
        for other in rt.peers.iter().filter(|p| p.peer_id != packet.peer_id) {
            let _ = send_udp_locked(rt, &encoded, other.addr);
        }
    }
    actions.shared.push(crate::share::SharedCmd { peer_id: packet.peer_id, msg: packet.msg });
}

/// The original engine's invitation to come beside player `from`, as one of ours; its number 0 is not
/// answered.
pub(crate) fn leonida_invitation(from: u32, to: u32) -> crate::share::SharedCmd {
    let offer = Offer { kind: OfferKind::Come, item: 0, amount: 0 };
    crate::share::SharedCmd { peer_id: from, msg: ShareMsg::Offer { to, id: 0, offer } }
}

/// Says `messages` to the others.
pub(crate) fn leonida_share(messages: Vec<ShareMsg>) {
    static SEQ: AtomicU16 = AtomicU16::new(0);
    if messages.is_empty() || !is_active() {
        return;
    }
    let Ok(rt) = COOP_RUNTIME.try_lock() else { return };
    if rt.mode == COOP_MODE_OFF || rt.peers.is_empty() {
        return;
    }
    for msg in messages {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let packet = SharePacket { peer_id: rt.local_peer_id, seq, msg };
        let _ = send_raw_to_all_locked(&rt, &packet.encode());
    }
}

/// Another player as the copies need them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SharePlayer {
    pub(crate) id: u32,
    /// Where they are, once their game said so.
    pub(crate) at: Option<[f32; 3]>,
    /// The vehicle they are in here, and the one they left.
    pub(crate) in_vehicle: u64,
    pub(crate) left: u64,
}

/// The others, or `None` while the session is held by another thread: not that nobody is there.
pub(crate) fn leonida_share_players() -> Option<Vec<SharePlayer>> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let one = |p: &RemotePeer| SharePlayer {
        id: p.peer_id,
        at: p.has_valid_pose.then_some(if p.in_vehicle { p.interp_veh_pos } else { p.interp_pos }),
        in_vehicle: if p.in_vehicle { p.spawned_veh_ptr } else { 0 },
        left: p.parked_veh_ptr,
    };
    Some(rt.peers.iter().map(one).collect())
}

/// Who is « it » in the game of tag: this player (0), another, or nobody; `None` when the session is
/// held by another thread.
pub fn leonida_tag() -> Option<Option<u32>> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    let it = rt.tag.active.then_some(rt.tag.it_peer_id);
    Some(it.map(|id| if id == rt.local_peer_id { 0 } else { id }))
}

/// A copy goes: the engine no longer has it as a vehicle some player left.
pub(crate) fn leonida_forget_vehicle(entity: u64) {
    if let Ok(mut rt) = COOP_RUNTIME.try_lock() {
        for p in &mut rt.peers {
            if p.parked_veh_ptr == entity {
                (p.parked_veh_ptr, p.parked_veh_model) = (0, 0);
                (p.parked_veh_pos, p.parked_veh_door_mask) = ([0.0; 3], 0);
            }
            if p.spawned_veh_ptr == entity {
                (p.spawned_veh_ptr, p.spawned_veh_model) = (0, 0);
            }
        }
        for r in rt.veh_ownership.iter_mut().filter(|r| r.local_veh_ptr == entity) {
            r.local_veh_ptr = 0;
        }
    }
}

/// The addresses of the vehicles the engine has a shared number for; `None` when the session is held by another thread.
pub(crate) fn leonida_bound_vehicles() -> Option<Vec<u64>> {
    let rt = COOP_RUNTIME.try_lock().ok()?;
    Some(rt.veh_ownership.iter().map(|r| r.local_veh_ptr).filter(|&v| v != 0).collect())
}

/// Those of `gone` are no longer where their shared numbers say: the numbers stay, without an address. `false` when the
/// session is held by another thread, and nothing was done.
pub(crate) fn leonida_unbind_vehicles(gone: &[u64]) -> bool {
    #[cfg(test)]
    if LEONIDA_TEST_HELD.load(Ordering::SeqCst) {
        return false;
    }
    let Ok(mut rt) = COOP_RUNTIME.try_lock() else { return false };
    for r in rt.veh_ownership.iter_mut().filter(|r| gone.contains(&r.local_veh_ptr)) {
        r.local_veh_ptr = 0;
    }
    true
}

/// For the tests of `hook.rs`: the session is held by another thread when an address is to be taken back.
#[cfg(test)]
pub(crate) static LEONIDA_TEST_HELD: AtomicBool = AtomicBool::new(false);

/// For the tests of `hook.rs`: gives `veh_net_id` an address, and the one it has now.
#[cfg(test)]
pub(crate) fn leonida_test_binding(veh_net_id: u64, bind: Option<u64>) -> u64 {
    let mut rt = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(veh) = bind {
        rt.veh_ownership.retain(|r| r.veh_net_id != veh_net_id);
        rt.veh_ownership.push(VehOwnershipRecord {
            veh_net_id,
            owner_peer_id: 0,
            epoch: 0,
            seat_mask: 0,
            local_veh_ptr: veh,
            local_veh_number: number_of_vehicle(veh),
            released: false,
            updated_ms: 0,
        });
    }
    rt.veh_ownership.iter().find(|r| r.veh_net_id == veh_net_id).map_or(0, |r| r.local_veh_ptr)
}

#[cfg(test)]
mod leonida_share_net_tests {
    use super::*;
    use menyoo_mp_proto::{Thing, ThingKind};

    #[test]
    fn an_old_list_that_comes_late_is_not_heard() {
        let (mut last, start) = (Vec::new(), Instant::now());
        let mut news = |peer, kind, seq, ms| is_news(&mut last, (peer, kind, seq), start + Duration::from_millis(ms));
        let (car, prop) = (ThingKind::Vehicle, ThingKind::Object);
        assert!(news(7, car, 65_534, 0) && news(7, car, 65_535, 100) && news(7, car, 3, 200), "it starts over at its end");
        assert!(!news(7, car, 3, 210), "the same one, through the relay");
        assert!(!news(7, car, 65_535, 220), "an old one");
        assert!(news(7, prop, 2, 230) && news(8, car, 1, 240), "another kind, another player");
        assert!(!news(7, car, 2, 3_100) && news(7, car, 1, 3_200), "after a silence they may count anew");
    }

    /// Over this PC's own loopback, two guests being sockets: what one makes appear reaches the
    /// host's game and the other guest, and nobody makes anything in another's name.
    #[test]
    fn a_direct_host_takes_a_players_things_and_passes_them_on() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        let (_, port) = host_lobby_ephemeral("ShareHost").expect("host lobby");
        let to = (Ipv4Addr::LOCALHOST, port);
        const GUESTS: [u32; 2] = [0x5348_0001, 0x5348_0002];
        let sockets = GUESTS.map(|_| {
            let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a socket");
            s.set_nonblocking(true).unwrap();
            s
        });
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        let mut seq = 0;
        let mut said = |own: &[(usize, SharePacket)]| {
            let mut got = Vec::new();
            for _ in 0..60 {
                seq += 1;
                for (id, socket) in GUESTS.iter().zip(&sockets) {
                    let state = CoopPacket {
                        kind: PKT_STATE,
                        peer_id: *id,
                        name: format!("G{id:x}"),
                        pos: [100.0, 205.0, 10.0],
                        health_pct: 100,
                        seq,
                        ..CoopPacket::default()
                    };
                    let _ = socket.send_to(&state.encode(), to);
                }
                if seq % 20 == 10 {
                    for (from, packet) in own {
                        let _ = sockets[*from].send_to(&packet.encode(), to);
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
                got.extend(tick_network_and_peers(&local).shared);
            }
            got
        };
        let car = Thing { model: 7, pos: [103.0, 205.0, 10.0], ..Thing::default() };
        let msg = ShareMsg::Things { kind: ThingKind::Vehicle, things: vec![car] };
        let of = |peer_id, msg: &ShareMsg| SharePacket { peer_id, seq: 1, msg: msg.clone() };
        assert!(said(&[]).is_empty());
        let got = said(&[(0, of(GUESTS[0], &msg))]);
        assert!(!got.is_empty() && got.iter().all(|c| c.peer_id == GUESTS[0] && c.msg == msg), "{got:?}");
        let mut buf = [0u8; 1500];
        let mut heard = |socket: &UdpSocket| {
            let mut all = Vec::new();
            while let Ok(n) = socket.recv(&mut buf) {
                all.extend(SharePacket::decode(&buf[..n]));
            }
            all
        };
        let passed = heard(&sockets[1]);
        assert!(!passed.is_empty() && passed.iter().all(|p| *p == of(GUESTS[0], &msg)), "{passed:?}");
        assert!(heard(&sockets[0]).is_empty(), "not back to who said it");
        // In the name of the host, of nobody, and of a player who is not there.
        let host = COOP_RUNTIME.lock().unwrap().local_peer_id;
        let offer = ShareMsg::Offer { to: host, id: 1, offer: Offer { kind: OfferKind::Money, item: 0, amount: 1 } };
        let forged: Vec<_> = [host, 0, 0x5348_0009].into_iter().map(|id| (0, of(id, &offer))).collect();
        assert!(said(&forged).is_empty());
        assert!(heard(&sockets[1]).is_empty(), "nor passed on");
        // This game's own list reaches both.
        leonida_share(vec![msg.clone()]);
        std::thread::sleep(Duration::from_millis(20));
        for socket in &sockets {
            assert_eq!(heard(socket).iter().map(|p| (p.peer_id, p.msg.clone())).collect::<Vec<_>>(), [(host, msg.clone())]);
        }
        let _ = leave_lobby();
        leonida_share(vec![msg]);
    }
}
