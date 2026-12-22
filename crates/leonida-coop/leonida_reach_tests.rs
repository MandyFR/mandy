// Tests of how far the host's streets reach, and of what is on them: included into `coop.rs`. Written for Leonida.

mod leonida_reach_tests {
    use super::*;

    const GUEST: u32 = 20;
    const SPOT: [f32; 3] = [210.0, 300.0, 18.0];

    /// A session with one guest who said where they are, for the test alone.
    struct With {
        _alone: std::sync::MutexGuard<'static, ()>,
    }

    impl With {
        fn a_guest() -> With {
            let alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let _ = leave_lobby();
            let (_, port) = host_lobby_ephemeral("Host").expect("host");
            let guest = UdpSocket::bind("127.0.0.1:0").expect("bind");
            let state = CoopPacket {
                kind: PKT_STATE,
                peer_id: GUEST,
                name: "Guest".into(),
                pos: SPOT,
                seq: 1,
                tx_stamp_ms: 1_000,
                ..Default::default()
            };
            guest.send_to(&state.encode(), ("127.0.0.1", port)).expect("send");
            std::thread::sleep(Duration::from_millis(20));
            step(false, SPOT);
            assert_eq!(COOP_RUNTIME.lock().unwrap().peers.len(), 1, "the guest is not there");
            With { _alone: alone }
        }

        fn guest_at(&self, metres: f32) {
            let at = [SPOT[0] + metres, SPOT[1], SPOT[2]];
            let mut rt = COOP_RUNTIME.lock().unwrap();
            (rt.peers[0].interp_pos, rt.last_world_sync_tx) = (at, None);
        }
    }

    impl Drop for With {
        fn drop(&mut self) {
            LEONIDA_HOST_TRAFFIC_MS.store(0, Ordering::SeqCst);
            LEONIDA_HOST_SAYS_NOBODY.store(false, Ordering::SeqCst);
            let _ = leave_lobby();
            let _ = drain_pending_despawns();
        }
    }

    fn step(in_vehicle: bool, at: [f32; 3]) {
        let local = LocalPlayerSnapshot { pos: at, veh_pos: at, in_vehicle, ..Default::default() };
        let _ = tick_network_and_peers(&local);
    }

    fn passer_by(net_id: u32, dist_m: f32) -> WorldSyncPedCandidate {
        let entity = WorldSyncEntity {
            net_id,
            is_veh: false,
            model_hash: 7,
            pos: [SPOT[0] + dist_m, SPOT[1], SPOT[2]],
            heading_deg: 0.0,
            vel: [0.0; 3],
            flags: 0,
        };
        WorldSyncPedCandidate { entity, dist_m, flags: 0, weapon_hash: 0, health_pct: 100, outfit_hash: 0 }
    }

    /// A guest who walks to and fro 140 m from the host: their streets came and went with each step.
    #[test]
    fn the_hosts_streets_do_not_come_and_go_at_the_edge_of_their_reach() {
        let with = With::a_guest();
        let sent_at = |metres: f32| {
            with.guest_at(metres);
            let there = proximity_world_sync_midpoint(SPOT).is_some();
            if there {
                submit_host_world_sync(SPOT, &[], &[passer_by(5, 10.0).entity]);
            }
            there
        };
        assert!(!sent_at(145.0), "nobody comes that near");
        let to_and_fro = [138.0, 142.0, 138.5, 144.0, 149.0, 139.0].map(sent_at);
        assert_eq!(to_and_fro, [true; 6]);
        assert!(!sent_at(151.0));
        assert!(!sent_at(145.0), "they left");
        assert!(sent_at(139.0));
    }

    /// Thirteen people around the host, and twelve go to the guest: each step of theirs made another one the thirteenth.
    #[test]
    fn who_is_on_the_guests_streets_is_not_another_at_every_step() {
        let mut last: Vec<u32> = Vec::new();
        let mut changes = 0;
        for step in 0..40 {
            let near = |i: u32| if (i + step) % 13 == 0 { 34.0 } else { 30.0 + (i % 4) as f32 };
            let mut people: Vec<_> = (0..13).map(|i| passer_by(i + 1, near(i))).collect();
            the_last_people_first(&mut people, &last);
            let mut now: Vec<u32> =
                select_prioritized_world_sync_peds(&people, 12).iter().map(|p| p.entity.net_id).collect();
            now.sort_unstable();
            changes += usize::from(!last.is_empty() && now != last);
            last = now;
        }
        assert_eq!(changes, 0);
        // Somebody much nearer does come, and somebody who went is not held.
        let mut people: Vec<_> = (0..13).map(|i| passer_by(i + 1, 40.0)).collect();
        people.push(passer_by(99, 5.0));
        the_last_people_first(&mut people, &last);
        let now = select_prioritized_world_sync_peds(&people, 12);
        assert!(now.iter().any(|p| p.entity.net_id == 99));
    }

    /// A guest beside a host with nobody around: the host says so once. The guest's own streets stay away, and are theirs
    /// again at once out of the host's reach, or when the host says no more.
    #[test]
    fn an_empty_street_of_the_hosts_is_not_the_guests_own() {
        let with = With::a_guest();
        let mut rt = COOP_RUNTIME.lock().unwrap();
        (rt.mode, rt.host_peer_id) = (COOP_MODE_CLIENT, GUEST);
        rt.peers[0].interp_pos = SPOT;
        let heard = |ago: u64| LEONIDA_HOST_TRAFFIC_MS.store(coop_now_ms().max(20_000) - ago, Ordering::SeqCst);
        let now = coop_now_ms().max(20_000);
        let at = |metres: f32| [SPOT[0] + metres, SPOT[1], SPOT[2]];
        let theirs = || LEONIDA_HOST_TRAFFIC_MS.load(Ordering::SeqCst);
        // Nothing for nine seconds, and the last word was a car: ten are waited for.
        heard(9_000);
        follow_the_hosts_streets(&rt, at(50.0), WORLD_SYNC_DESPAWN_M, now);
        assert_eq!(theirs(), now - 9_000);
        // The last word was that there is nobody.
        LEONIDA_HOST_SAYS_NOBODY.store(true, Ordering::SeqCst);
        if leonida_host_traffic_comes() {
            follow_the_hosts_streets(&rt, at(50.0), WORLD_SYNC_DESPAWN_M, now);
            assert_eq!(theirs(), now);
            follow_the_hosts_streets(&rt, at(170.0), WORLD_SYNC_DESPAWN_M, now);
            assert_eq!(theirs(), 0);
        }
        rt.mode = COOP_MODE_HOST;
        drop(rt);
        drop(with);
    }

    /// The host gets out of a car, and into another: the first is a car of the street from then on, that the guests are to
    /// have in their streets.
    #[test]
    fn the_car_the_host_left_is_shared_as_soon_as_they_are_in_another() {
        let _with = With::a_guest();
        let car = |rt: &CoopRuntime| {
            collect_protected_world_sync_veh_positions(rt, None, Instant::now(), coop_now_ms())
                .iter()
                .any(|p| dist3(*p, SPOT) < 1.0)
        };
        step(true, SPOT);
        step(false, SPOT);
        assert!(car(&COOP_RUNTIME.lock().unwrap()), "just left: nobody is given a second one");
        step(false, [SPOT[0] + 20.0, SPOT[1], SPOT[2]]);
        assert!(car(&COOP_RUNTIME.lock().unwrap()));
        step(true, [SPOT[0] + 20.0, SPOT[1], SPOT[2]]);
        assert!(!car(&COOP_RUNTIME.lock().unwrap()));
    }
}
