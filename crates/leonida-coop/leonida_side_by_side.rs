// The host's cars stand here as near to each other as there: included into `hook.rs`. Written for Leonida.
//
// Whoever asks the title for a vehicle says whether it is to make room for it. If so the vehicle is put on a list once it is
// made (`0x1c8dc30`), and a little later in the same picture whatever touches it goes (`0xe44300`, `0x1aa4eb0`), but what a
// mission made and what is of the sort that stays. The engine always said so. In a street that is right for a car that is put
// where something may stand; the host's own cars stand where they are because nothing is in their way there.
//
// And they do touch: of the 220 cars around a real host some twenty pairs did by the title's measure, in a row beside the
// kerb, on a trailer, on the back of a lorry. One made here is of the traffic's sort until the engine's next look, which gives
// it the one that stays. So of two that touch and were made in one picture each had the other taken away, both were asked for
// again together, and went together again. Nothing is taken away for one of the host's cars any more.

/// In what a vehicle is asked for with: whether room is made for it.
const ROOM_IS_MADE: usize = 0x693;

#[cfg(test)]
static ROOM_IS_MADE_FOR_TESTS: AtomicBool = AtomicBool::new(false);

/// `LEONIDA_ONLINE_SIDE_BY_SIDE=0`: whatever touches one of the host's cars when it is made goes, as before.
fn they_stand_side_by_side() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    #[cfg(test)]
    if ROOM_IS_MADE_FOR_TESTS.load(Ordering::SeqCst) {
        return false;
    }
    stays_on(&ON, "LEONIDA_ONLINE_SIDE_BY_SIDE")
}

/// `key`: what the vehicle is asked for. For one of the host's streets nothing else goes.
fn takes_nobodys_place(params: &mut VehCreationParams, key: u64) {
    if coop_is_world_sync_spawn_key(key) && they_stand_side_by_side() {
        params.0[ROOM_IS_MADE] = 0;
    }
}

#[cfg(test)]
mod leonida_side_by_side_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    /// Twelve cars of a host's: eight side by side at the kerb, 1.8 m from one to the next, and four that nothing touches. The
    /// guest asks for all that are not there, half a second later for those that are not there then, and so on for ten
    /// times. How many the title made, and how many are there at the end.
    fn a_row_at_the_kerb() -> (usize, usize) {
        let mut t = title();
        t.makes_vehicles();
        t.table.entity_pop_type_flags_off = 0xE8;
        COOP_SPAWNED_VEHS.lock().unwrap().clear();
        COOP_VEH_INFLIGHT_MAP.lock().unwrap().clear();
        let place = |i: usize| [HERE[0] + if i < 8 { 1.8 * i as f32 } else { 40.0 + 12.0 * i as f32 }, HERE[1], HERE[2]];
        let mut here = [0u64; 12];
        let is_there = |veh: u64| veh != 0 && t.live(veh);
        let mut made = 0;
        for round in 0..10 {
            for i in (0..here.len()).filter(|i| !is_there(here[*i])).collect::<Vec<_>>() {
                let key = coop_world_sync_spawn_key(0x100 + i as u32);
                assert!(request_coop_peer_vehicle_spawn(BASE, &t.table, key, 77, place(i), 0.0, 0.0, 0.0, 1_000 * (round + 1)));
                made += 1;
            }
            fake_title::finishes_vehicles();
            // (The engine's next look.)
            for (key, veh) in COOP_SPAWNED_VEHS.lock().unwrap().drain(..).filter(|one| t.live(one.1)) {
                assert!(set_vehicle_pop_type_safe(BASE, &t.table, veh, VEH_POP_TYPE_PERMANENT));
                here[coop_spawn_key_id32(key) as usize - 0x100] = veh;
            }
        }
        (made, here.iter().filter(|veh| is_there(**veh)).count())
    }

    #[test]
    fn cars_that_touch_at_the_hosts_touch_here_and_stay() {
        ROOM_IS_MADE_FOR_TESTS.store(true, Ordering::SeqCst);
        let before = std::panic::catch_unwind(a_row_at_the_kerb);
        ROOM_IS_MADE_FOR_TESTS.store(false, Ordering::SeqCst);
        // The title's rule: the row goes as often as it is made.
        assert_eq!(before.unwrap(), (4 + 8 * 10, 4));
        assert_eq!(a_row_at_the_kerb(), (12, 12));
    }

    /// The vehicle of another player still has room made for it: it may be put where something stands.
    #[test]
    fn a_players_own_vehicle_has_room_made_for_it() {
        let mut t = title();
        t.makes_vehicles();
        COOP_VEH_INFLIGHT_MAP.lock().unwrap().clear();
        let own = t.make(Kind::Vehicle, HERE);
        fake_title::set_kind(own, 5);
        assert!(request_coop_peer_vehicle_spawn(BASE, &t.table, coop_peer_spawn_key(9), 77, HERE, 0.0, 0.0, 0.0, 5_000));
        fake_title::finishes_vehicles();
        assert!(!t.live(own));
        COOP_SPAWNED_VEHS.lock().unwrap().clear();
    }
}
