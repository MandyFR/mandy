// Who is taken out of a vehicle, and when: included into `hook.rs`. Written for Leonida.
//
// The title takes a character out of the vehicle they sit in by a call that marks a part of theirs without a look whether
// it is there, and goes on with a way out that has begun by the vehicle it began at, there or not. A character that is not
// whole yet - a driver just made, seated before the title was done with them - has not that part, and the game ended as
// their car was taken away. `leonida_seats.rs` looks for it before somebody is seated; this does before they get out.
//
// So nobody is taken out who cannot be ([`can_be_taken_out`], for every place that does it), and what somebody like that sits
// in is left alone, they with it, until the title is done with them: it is asked for again at the updates after.

/// In the part of a character with their seat: how far their way out is (-1: they are on none), and the vehicle it is out of,
/// as the title names one: its place in the table and how often that place was given.
const WAY_OUT: u64 = 0x910;
const WAY_OUT_OF: u64 = 0x928;
const NO_WAY_OUT: i32 = -1;
/// What of a mark in the title's tables says how often the place was given.
const GIVEN: u32 = 0x07FE_0000;

/// The way out that has begun for a character, by the part with their seat.
fn way_out_of(seat: u64) -> Option<u32> {
    let step = trainer::safe_read::<i32>((seat + WAY_OUT) as usize)?;
    (step != NO_WAY_OUT).then(|| trainer::safe_read::<u32>((seat + WAY_OUT_OF) as usize)).flatten()
}

/// How the title names a vehicle that is in its table.
fn name_of_vehicle(base: u64, rvas: &RvaTable, veh: u64) -> Option<u32> {
    let pool = trainer::safe_read::<u64>((base + rvas.vehicle_pool) as usize).filter(|pool| *pool > 0x10000)?;
    let first = trainer::safe_read::<u64>((pool + rvas.pool_storage) as usize)?;
    let each = u64::from(trainer::safe_read::<u32>((pool + rvas.pool_elem_size) as usize)?).max(1);
    let marks = trainer::safe_read::<u64>((pool + rvas.pool_flags) as usize).filter(|marks| *marks > 0x10000)?;
    let place = veh.checked_sub(first)? / each;
    let mark = trainer::safe_read::<u32>((marks + 4 * place) as usize)?;
    Some(mark & GIVEN | u32::try_from(place).ok()?)
}

fn seat_part_of(base: u64, rvas: &RvaTable, ped: u64) -> Option<u64> {
    if rvas.fn_get_ped_seat_warp_comp == 0 {
        return None;
    }
    // SAFETY: the title's own look-up, as everywhere above, for a character in its table.
    let part: extern "system" fn(u64) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_ped_seat_warp_comp) as usize) };
    Some(part(ped)).filter(|part| *part > 0x10000)
}

/// Whether the title can take this character out of the vehicle they are in, right now. No for one who is in none: it would
/// do nothing.
fn can_be_taken_out(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    if !trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped) || !ped_is_complete(base, rvas, ped) {
        return false;
    }
    let Some(veh) = read_ped_vehicle_ptr(base, rvas, ped) else { return false };
    let on_the_way = seat_part_of(base, rvas, ped).and_then(way_out_of);
    trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh)
        && on_the_way.is_none_or(|of| name_of_vehicle(base, rvas, veh) == Some(of))
}

/// Whether somebody sits in this vehicle and nothing is on its way with them: neither are they being made, nor do they get
/// out of it, or into it.
fn sits_still(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> bool {
    read_ped_vehicle_ptr(base, rvas, ped) == Some(veh)
        && can_be_taken_out(base, rvas, ped)
        && seat_part_of(base, rvas, ped).and_then(way_out_of).is_none()
}

/// What is to be taken away and waits for the title, with its number, and how often it was asked for since.
static WAITS: Mutex<Vec<(u64, u32, u16)>> = Mutex::new(Vec::new());
static ANY_WAITS: AtomicBool = AtomicBool::new(false);
/// It is asked for again so often, once an update, and then left as it is: some ten seconds.
const ASKED_AGAIN: u16 = 600;
const WAITS_MOST: usize = 128;

fn waits() -> std::sync::MutexGuard<'static, Vec<(u64, u32, u16)>> {
    WAITS.lock().unwrap_or_else(|e| e.into_inner())
}

/// This one is not taken away now, but at an update after this.
fn is_taken_later(ptr: u64, number: u32) {
    let mut all = waits();
    let room = all.len() < WAITS_MOST;
    match all.iter_mut().find(|w| (w.0, w.1) == (ptr, number)) {
        Some(w) => w.2 += 1,
        None if room => all.push((ptr, number, 1)),
        None => {}
    }
    ANY_WAITS.store(true, Ordering::Release);
}

/// At each update: those that wait are asked for again.
fn take_who_waited(base: u64, rvas: &RvaTable) {
    if !ANY_WAITS.load(Ordering::Acquire) {
        return;
    }
    let before = {
        let mut all = waits();
        // (One a player has got into since is theirs.)
        all.retain(|w| still_stands(base, rvas, w.0, w.1) && !crate::coop::is_veh_ptr_claimed_by_any_peer(w.0));
        let given_up = all.extract_if(.., |w| w.2 >= ASKED_AGAIN).count();
        if given_up != 0 {
            tracing::warn!("online: {given_up} left where they are: the title was never done with who sits there");
        }
        ANY_WAITS.store(!all.is_empty(), Ordering::Release);
        all.clone()
    };
    if before.is_empty() {
        return;
    }
    let (me, mine) = (read_local_ped(base, rvas).unwrap_or(0), read_current_vehicle(base, rvas).unwrap_or(0));
    let ptrs: Vec<u64> = before.iter().map(|w| w.0).collect();
    despawn_any_entities(base, rvas, &ptrs, me, mine, &[]);
    // (Who was not put off again was asked of the title just now, or is not to go.)
    let mut all = waits();
    all.retain(|w| !before.contains(w));
    ANY_WAITS.store(!all.is_empty(), Ordering::Release);
}

#[cfg(test)]
fn nobody_waits() {
    waits().clear();
    ANY_WAITS.store(false, Ordering::Release);
}

#[cfg(test)]
mod leonida_way_out_tests {
    use super::fake_title::{self, BASE, Did, Kind, Title, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    /// The player, a car 30 m ahead of them and who drives it.
    fn street() -> (Title, u64, u64, u64) {
        let t = title();
        nobody_waits();
        let (me, car) = (t.player(HERE), t.make(Kind::Vehicle, at(30.0)));
        let driver = t.make(Kind::Ped, at(30.0));
        t.sit(driver, car, 0);
        (t, me, car, driver)
    }

    /// (The tests' title fails where the real one ends the game.)
    #[test]
    fn a_car_whose_driver_is_still_being_made_waits_for_them() {
        let (t, me, car, driver) = street();
        fake_title::take_seating_part(driver);
        for goes in [vec![car], vec![car, driver], vec![driver]] {
            despawn_any_entities(BASE, &t.table, &goes, me, 0, &[]);
            take_who_waited(BASE, &t.table);
            assert_eq!(t.did(), [], "{goes:?}: nothing is asked of the title");
        }
        fake_title::give_seating_part(driver);
        take_who_waited(BASE, &t.table);
        assert_eq!(t.did(), [Did::Out(driver), Did::Deleted(car), Did::Deleted(driver)]);
        assert!(!ANY_WAITS.load(Ordering::SeqCst) && waits().is_empty());
        // The place of either may be another's by now: that one stays.
        let another = t.make(Kind::Vehicle, at(30.0));
        assert_eq!(another, car);
        take_who_waited(BASE, &t.table);
        assert!(t.did().is_empty() && t.live(another));
    }

    #[test]
    fn a_car_somebody_gets_out_of_waits_until_they_are() {
        let (t, me, car, driver) = street();
        fake_title::begins_to_get_out(driver, Some(car));
        despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
        assert_eq!(t.did(), []);
        // The next time they stand beside it.
        fake_title::is_out(driver);
        take_who_waited(BASE, &t.table);
        assert_eq!(t.did(), [Did::Deleted(car)]);
        assert!(t.live(driver));
    }

    #[test]
    fn who_is_never_whole_is_left_where_they_are_in_the_end() {
        let (t, me, car, driver) = street();
        fake_title::take_seating_part(driver);
        despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
        let updates = (0..5_000).take_while(|_| {
            take_who_waited(BASE, &t.table);
            ANY_WAITS.load(Ordering::SeqCst)
        });
        assert!((500..700).contains(&updates.count()));
        assert!(t.did().is_empty() && t.live(car) && waits().is_empty());
    }

    /// Every place that takes somebody out goes through this one call.
    #[test]
    fn nobody_is_taken_out_who_cannot_be() {
        let (t, _, car, driver) = street();
        let stands = t.make(Kind::Ped, at(5.0));
        detach_ped_from_vehicle(BASE, &t.table, stands);
        fake_title::take_seating_part(driver);
        detach_ped_from_vehicle(BASE, &t.table, driver);
        fake_title::give_seating_part(driver);
        // On their way out of a vehicle that is not there any more, or not the one they are said to be in.
        fake_title::begins_to_get_out(driver, None);
        detach_ped_from_vehicle(BASE, &t.table, driver);
        assert_eq!(t.did(), []);
        // On their way out of the one they are in: it is ended at once, as the engine wants of its own player.
        fake_title::begins_to_get_out(driver, Some(car));
        detach_ped_from_vehicle(BASE, &t.table, driver);
        assert_eq!(t.did(), [Did::Out(driver)]);
        assert_eq!(read_ped_vehicle_ptr(BASE, &t.table, driver), None);
    }

    /// The engine's own pass over a guest's streets.
    #[test]
    fn a_guests_streets_are_emptied_around_a_driver_who_is_not_whole() {
        let (t, me, car, driver) = street();
        let (other, whole) = (t.make(Kind::Vehicle, at(40.0)), t.make(Kind::Ped, at(40.0)));
        t.sit(whole, other, 0);
        fake_title::take_seating_part(driver);
        for tick in (0..80).step_by(8) {
            take_own_streets_away(BASE, &t.table, tick, me, 0, 0, HERE, &[me], 0);
            take_who_waited(BASE, &t.table);
        }
        assert!(t.live(car) && t.live(driver) && !t.live(other) && !t.live(whole), "{:?}", t.did());
        fake_title::give_seating_part(driver);
        take_who_waited(BASE, &t.table);
        assert!(!t.live(car) && !t.live(driver));
    }
}
