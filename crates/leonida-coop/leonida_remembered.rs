// Addresses kept from one update to the next: included into `hook.rs`. Written for Leonida.
//
// The title takes a vehicle away whenever it likes and gives its address to another, and what it is asked to take away
// goes some updates later. An address kept is used only while the title has that very one there ([`still_stands`]), and
// not once it was asked away.

/// The title's number of the vehicle the player was in last ([`COOP_LAST_LOCAL_VEH`]).
static LAST_VEH_NUMBER: AtomicU32 = AtomicU32::new(0);
/// The vehicles that have a shared number, with the title's number of each when first looked at.
static BOUND: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());
/// What the title was asked to take away, while it still has that very one.
static GOING: Mutex<Vec<Going>> = Mutex::new(Vec::new());
/// How long one is remembered: what the title refused to take away is its own again after that.
const GOING_FOR_MS: u64 = 10_000;

#[derive(Clone, Copy)]
struct Going {
    entity: u64,
    number: u32,
    /// Where the title keeps that number in an entity.
    number_at: u64,
    since_ms: u64,
}

fn is_going(entity: u64) -> bool {
    GOING.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|g| {
        g.entity == entity && trainer::safe_read::<u32>((entity + g.number_at) as usize) == Some(g.number)
    })
}

/// Whether the title still has the very one that had `number`. A number that could not be read names nobody.
fn same_one(base: u64, rvas: &RvaTable, entity: u64, number: u32) -> bool {
    number != 0 && still_stands(base, rvas, entity, number)
}

/// The session's own `goes` are about to be asked away: nothing kept names them any more. Not the vehicle the player
/// sits in: the title is not asked for that one ([`despawn_any_entities`]).
fn forget_what_goes(base: u64, rvas: &RvaTable, goes: &[u64], local_ped: u64, local_veh: u64) {
    let sat_in = if local_ped > 0x10000 { read_ped_vehicle_ptr(base, rvas, local_ped) } else { None };
    let goes: Vec<u64> =
        goes.iter().copied().filter(|&e| e > 0x10000 && e != local_veh && Some(e) != sat_in).collect();
    if goes.is_empty() {
        return;
    }
    let mut going = GOING.lock().unwrap_or_else(|e| e.into_inner());
    let since_ms = hook_monotonic_ms();
    for &entity in &goes {
        let number = entity_number(rvas, entity);
        // (Asked for again, it is not remembered longer.)
        if number != 0 && !going.iter().any(|g| (g.entity, g.number) == (entity, number)) {
            going.push(Going { entity, number, number_at: rvas.ped_entity_id, since_ms });
        }
    }
    drop(going);
    unbind(&mut BOUND.lock().unwrap_or_else(|e| e.into_inner()), &goes);
}

/// Takes their address from the shared numbers. Where that cannot be done now, they are noted as nobody's, and it is
/// tried again at the next update.
fn unbind(noted: &mut Vec<(u64, u32)>, gone: &[u64]) {
    noted.retain(|n| !gone.contains(&n.0));
    if !crate::coop::leonida_unbind_vehicles(gone) {
        noted.extend(gone.iter().map(|&veh| (veh, 0)));
    }
}

/// The vehicle the player was in last loses its address when another has it, or none, or it was asked away; its place
/// stays.
fn check_last_vehicle(base: u64, rvas: &RvaTable, last: &mut (u64, [f32; 3], u64)) {
    let number = LAST_VEH_NUMBER.load(Ordering::Acquire);
    if last.0 > 0x10000 && (!same_one(base, rvas, last.0, number) || is_going(last.0)) {
        last.0 = 0;
    }
}

/// Forgets what has gone since it was asked away, or was not taken in time.
fn forget_old_goings(base: u64, rvas: &RvaTable, now_ms: u64) {
    GOING.lock().unwrap_or_else(|e| e.into_inner()).retain(|g| {
        now_ms.saturating_sub(g.since_ms) < GOING_FOR_MS && same_one(base, rvas, g.entity, g.number)
    });
}

/// Once an update, before anything else.
fn forget_gone_vehicles(base: u64, rvas: &RvaTable) {
    forget_old_goings(base, rvas, hook_monotonic_ms());
    if let Ok(mut last) = COOP_LAST_LOCAL_VEH.try_lock() {
        check_last_vehicle(base, rvas, &mut last);
    }
    let Some(bound) = crate::coop::leonida_bound_vehicles() else { return };
    let mut noted = BOUND.lock().unwrap_or_else(|e| e.into_inner());
    noted.retain(|n| bound.contains(&n.0));
    let mut gone = Vec::new();
    for veh in bound {
        let number = noted.iter().find(|n| n.0 == veh).map(|n| n.1).unwrap_or_else(|| {
            let number = entity_number(rvas, veh);
            noted.push((veh, number));
            number
        });
        if !same_one(base, rvas, veh, number) {
            gone.push(veh);
        }
    }
    if !gone.is_empty() {
        unbind(&mut noted, &gone);
    }
}

/// The vehicle the player is in, or was in within the last minute: its address, 0 once that very one is gone or asked
/// away, and where it was seen last (nothing else is put there).
fn last_local_vehicle(
    base: u64,
    rvas: &RvaTable,
    local_veh: u64,
    local_veh_pos: Option<[f32; 3]>,
    tick: u64,
) -> Option<(u64, [f32; 3])> {
    let mut last = COOP_LAST_LOCAL_VEH.try_lock().ok()?;
    if local_veh > 0x10000
        && let Some(place) = local_veh_pos
    {
        *last = (local_veh, place, tick);
        LAST_VEH_NUMBER.store(entity_number(rvas, local_veh), Ordering::Release);
        return Some((local_veh, place));
    }
    if (last.0 == 0 && last.2 == 0) || tick.saturating_sub(last.2) > 3600 {
        *last = (0, [0.0; 3], 0);
        return None;
    }
    check_last_vehicle(base, rvas, &mut last);
    if last.0 > 0x10000
        && let Some((_, _, _, place)) = trainer::read_entity_basis_and_pos(last.0, rvas)
    {
        last.1 = place;
    }
    Some((last.0, last.1))
}

/// The character or vehicle of the shared streets the host told the others of by `net_id`, if it is still that very one:
/// a driver goes by its vehicle's number, so the title's own number of each is kept beside its address.
fn host_net_entity(base: u64, rvas: &RvaTable, net_id: u32, vehicle: bool) -> Option<u64> {
    let (is_v, entity, number) = *COOP_WS_HOST_NET_MAP.try_lock().ok()?.as_ref()?.get(&net_id)?;
    (is_v == vehicle && same_one(base, rvas, entity, number) && !is_going(entity)).then_some(entity)
}

#[cfg(test)]
mod leonida_remembered_tests {
    use super::fake_title::{BASE, Kind, Title, number, remove, renumber, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    /// An empty world, and nothing kept.
    fn clean() -> Title {
        let t = title();
        *COOP_LAST_LOCAL_VEH.lock().unwrap_or_else(|e| e.into_inner()) = (0, [0.0; 3], 0);
        GOING.lock().unwrap().clear();
        BOUND.lock().unwrap().clear();
        crate::coop::LEONIDA_TEST_HELD.store(false, Ordering::SeqCst);
        t
    }

    /// The player drove a car, and got out.
    fn drove(t: &Title) -> u64 {
        let car = t.make(Kind::Vehicle, HERE);
        assert_eq!(last_local_vehicle(BASE, &t.table, car, Some(HERE), 10), Some((car, HERE)));
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 11), Some((car, HERE)));
        car
    }

    #[test]
    fn the_car_the_player_left_is_not_named_once_it_is_gone() {
        let t = clean();
        let car = drove(&t);
        remove(car);
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 12), Some((0, HERE)));
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 13), Some((0, HERE)), "its place for the minute");
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 3_611), None);
        // Another one at its address, before the next update reads it.
        let car = drove(&t);
        renumber(car);
        forget_gone_vehicles(BASE, &t.table);
        assert_eq!(COOP_LAST_LOCAL_VEH.lock().unwrap().0, 0);
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 12), Some((0, HERE)));
    }

    static SEATED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

    extern "system" fn set_into(ped: u64, veh: u64, _any: u8, _seat: i32) {
        SEATED.lock().unwrap().push((ped, veh));
    }

    #[test]
    fn nobody_is_put_into_a_vehicle_that_is_gone() {
        let mut t = clean();
        t.table.fn_set_ped_into_vehicle_direct = set_into as *const () as u64 - BASE;
        let (ped, car) = (t.make(Kind::Ped, HERE), t.make(Kind::Vehicle, HERE));
        SEATED.lock().unwrap().clear();
        seat_ped_in_any_passenger_seat(BASE, &t.table, ped, car);
        assert_eq!(std::mem::take(&mut *SEATED.lock().unwrap()), [(ped, car)]);
        remove(car);
        seat_ped_in_any_passenger_seat(BASE, &t.table, ped, car);
        assert_eq!(*SEATED.lock().unwrap(), []);
        // Nor a character that is gone.
        let car = t.make(Kind::Vehicle, HERE);
        remove(ped);
        seat_ped_in_any_passenger_seat(BASE, &t.table, ped, car);
        assert_eq!(*SEATED.lock().unwrap(), []);
    }

    #[test]
    fn a_passenger_is_not_given_a_vehicle_taken_away_in_this_update() {
        let t = clean();
        let me = t.player(HERE);
        let car = t.make(Kind::Vehicle, HERE);
        note_made(&t.table, car);
        t.keeps_all(true);
        let drivers = [(2, car, HERE)];
        // Named by its driver, or only near; and this player's own last one.
        let ask = |ride_host, last| {
            resolve_shared_vehicle_target_ex(3, 1, ride_host, HERE, 1, 0, None, last, &drivers).map(|s| s.0)
        };
        let all = || [ask(2, None), ask(0, None), ask(1, Some((car, HERE)))];
        assert_eq!(all(), [Some(car); 3]);
        despawn_coop_entities(BASE, &t.table, &[car], me, 0, &[]);
        assert!(t.live(car), "the title takes its time");
        let own = resolve_shared_vehicle_target_ex(3, 1, 1, HERE, 1, 0, None, Some((car, HERE)), &[]);
        assert_eq!((all(), own), ([None; 3], None));
        // The updates after: the title has it still.
        forget_gone_vehicles(BASE, &t.table);
        assert!(t.live(car));
        assert_eq!(all(), [None; 3]);
        // Refused for good: after a while it is a vehicle again.
        forget_old_goings(BASE, &t.table, hook_monotonic_ms() + GOING_FOR_MS);
        assert_eq!(all(), [Some(car); 3]);
        // Another at the address of one asked away is not that one.
        despawn_coop_entities(BASE, &t.table, &[car], me, 0, &[]);
        assert_eq!(all(), [None; 3]);
        renumber(car);
        assert_eq!(all(), [Some(car); 3]);
    }

    #[test]
    fn the_players_last_car_asked_away_stays_without_an_address() {
        let t = clean();
        let me = t.player(HERE);
        let car = drove(&t);
        note_made(&t.table, car);
        t.keeps_all(true);
        {
            // Held by another thread while it is asked away: the next look finds out.
            let _held = COOP_LAST_LOCAL_VEH.lock().unwrap();
            despawn_coop_entities(BASE, &t.table, &[car], me, 0, &[]);
        }
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 12), Some((0, HERE)));
        forget_gone_vehicles(BASE, &t.table);
        forget_old_goings(BASE, &t.table, hook_monotonic_ms() + GOING_FOR_MS);
        assert!(t.live(car) && !is_going(car));
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 13), Some((0, HERE)), "for good");
    }

    #[test]
    fn the_vehicle_the_player_sits_in_is_not_asked_away_and_keeps_its_number() {
        let t = clean();
        let me = t.player(HERE);
        let car = t.make(Kind::Vehicle, HERE);
        note_made(&t.table, car);
        t.sit(me, car, 1);
        let nid = 0x51A1_E000_0002;
        crate::coop::leonida_test_binding(nid, Some(car));
        despawn_coop_entities(BASE, &t.table, &[car], me, 0, &[]);
        assert!(!is_going(car));
        assert_eq!(crate::coop::leonida_test_binding(nid, None), car);
    }

    #[test]
    fn an_address_that_could_not_be_taken_back_is_taken_back_later() {
        let t = clean();
        let me = t.player(HERE);
        let held = &crate::coop::LEONIDA_TEST_HELD;
        // Another at the address while the session is held; then one the engine asks away while it is.
        for (nid, asked_away) in [(0x51A1_E000_0003, false), (0x51A1_E000_0004, true)] {
            let car = t.make(Kind::Vehicle, HERE);
            note_made(&t.table, car);
            t.keeps_all(true);
            crate::coop::leonida_test_binding(nid, Some(car));
            (0..3).for_each(|_| forget_gone_vehicles(BASE, &t.table));
            held.store(true, Ordering::SeqCst);
            if asked_away {
                despawn_coop_entities(BASE, &t.table, &[car], me, 0, &[]);
                renumber(car);
            } else {
                renumber(car);
                (0..3).for_each(|_| forget_gone_vehicles(BASE, &t.table));
            }
            assert_eq!(crate::coop::leonida_test_binding(nid, None), car, "held");
            held.store(false, Ordering::SeqCst);
            assert!(unbound(nid, || forget_gone_vehicles(BASE, &t.table)), "asked away: {asked_away}");
        }
    }

    /// The whole update of the engine, without a session: it looks before anything else.
    #[test]
    fn an_update_of_the_engine_lets_go_of_what_is_gone() {
        let t = clean();
        let car = t.make(Kind::Vehicle, HERE);
        let nid = 0x51A1_E000_0005;
        crate::coop::leonida_test_binding(nid, Some(car));
        step_coop_main_tick(BASE, &t.table, 1);
        renumber(car);
        assert!(unbound(nid, || step_coop_main_tick(BASE, &t.table, 2)));
    }

    #[test]
    fn a_number_that_reads_as_nothing_names_nobody() {
        let t = clean();
        let car = t.make(Kind::Vehicle, HERE);
        assert!(number(car) != 0 && trainer::safe_write::<u32>((car + t.table.ped_entity_id) as usize, 0));
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some([(9, (true, car, 0))].into_iter().collect());
        assert_eq!(host_net_entity(BASE, &t.table, 9, true), None);
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        assert_eq!(last_local_vehicle(BASE, &t.table, car, Some(HERE), 10), Some((car, HERE)));
        assert_eq!(last_local_vehicle(BASE, &t.table, 0, None, 11), Some((0, HERE)));
        let nid = 0x51A1_E000_0006;
        crate::coop::leonida_test_binding(nid, Some(car));
        assert!(unbound(nid, || forget_gone_vehicles(BASE, &t.table)));
    }

    /// Whether the shared number `nid` has no address any more, after looks of `how` (the session may be another's).
    fn unbound(nid: u64, how: impl Fn()) -> bool {
        (0..200).any(|_| {
            how();
            let now = crate::coop::leonida_test_binding(nid, None);
            std::thread::sleep(Duration::from_millis(u64::from(now != 0)));
            now == 0
        })
    }

    #[test]
    fn a_shared_number_lets_go_of_a_vehicle_that_is_gone() {
        let t = clean();
        let me = t.player(HERE);
        let car = t.make(Kind::Vehicle, HERE);
        let nid = 0x51A1_E000_0001;
        crate::coop::leonida_test_binding(nid, Some(car));
        for _ in 0..3 {
            forget_gone_vehicles(BASE, &t.table);
        }
        assert_eq!(crate::coop::leonida_test_binding(nid, None), car, "still that one");
        // The title's own doing: another at the same address.
        renumber(car);
        assert!(unbound(nid, || forget_gone_vehicles(BASE, &t.table)));
        // Taken away by the engine: at once, while the title still has it.
        note_made(&t.table, car);
        t.keeps_all(true);
        crate::coop::leonida_test_binding(nid, Some(car));
        assert!(unbound(nid, || despawn_coop_entities(BASE, &t.table, &[car], me, 0, &[])));
    }

    #[test]
    fn a_number_of_the_shared_streets_names_only_the_very_one() {
        let t = clean();
        let me = t.player(HERE);
        let (car, driver) = (t.make(Kind::Vehicle, HERE), t.make(Kind::Ped, HERE));
        let (car_id, driver_id) = (entity_number(&t.table, car), entity_number(&t.table, car) ^ 0x4000_0000);
        let kept = [(car_id, (true, car, car_id)), (driver_id, (false, driver, entity_number(&t.table, driver)))];
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(kept.into_iter().collect());
        let named = || [host_net_entity(BASE, &t.table, car_id, true), host_net_entity(BASE, &t.table, driver_id, false)];
        assert_eq!(named(), [Some(car), Some(driver)]);
        [car, driver].into_iter().for_each(renumber);
        assert_eq!(named(), [None, None]);
        // One taken away in this update, still in the title's tables.
        let other = t.make(Kind::Vehicle, HERE);
        let id = entity_number(&t.table, other);
        COOP_WS_HOST_NET_MAP.lock().unwrap().as_mut().unwrap().insert(id, (true, other, id));
        note_made(&t.table, other);
        t.keeps_all(true);
        despawn_coop_entities(BASE, &t.table, &[other], me, 0, &[]);
        assert_eq!(host_net_entity(BASE, &t.table, id, true), None);
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
    }
}
