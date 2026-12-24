// Whether a vehicle's siren is on. Included into `hook.rs`. Written for Leonida.
//
// The engine read the mark of it in the vehicle, at a place that belongs to one of its parts: what is there of the vehicle
// is something else, and the streets a guest is shown had no siren, or one on a car that has none.

/// The marks of a siren, in the part of a vehicle that has them: which of its sounds is on, 0 for none.
const SIREN_SOUND: u8 = 0x38;

/// Whether a vehicle's siren is on, as the title's own call for its scripts has it. Nothing is made to look.
fn siren_is_on(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    // (The table has this part of a vehicle, and the place in it, by another name.)
    let (part_of, marks) = (rvas.fn_get_veh_door_lock_comp, rvas.veh_door_lock_flags_off);
    if part_of == 0 || marks == 0 || veh <= 0x10000 {
        return false;
    }
    let Some(number) = trainer::safe_read::<u32>((veh + rvas.ped_entity_id) as usize) else { return false };
    // SAFETY: the title's own look-up, by the number of an entity: it reads its tables, and has null for one with none.
    let part_of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + part_of) as usize) };
    let part = part_of(number);
    part > 0x10000 && trainer::safe_read::<u8>((part + marks) as usize).is_some_and(|is| is & SIREN_SOUND != 0)
}

#[cfg(test)]
mod leonida_sirens_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    /// The car with a siren: itself, its number, and its two parts as the title has them, by the word.
    static CAR: AtomicU64 = AtomicU64::new(0);
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    static ENGINE: [AtomicU32; 0x100] = [const { AtomicU32::new(0) }; 0x100];
    static SIREN: [AtomicU32; 0x100] = [const { AtomicU32::new(0) }; 0x100];
    /// What the title was given that it does not take: it writes there, or follows it.
    static WRONG: AtomicU32 = AtomicU32::new(0);

    fn if_its(number: u32, part: &[AtomicU32]) -> u64 {
        if number == NUMBER.load(Ordering::SeqCst) { part.as_ptr() as u64 } else { 0 }
    }

    extern "system" fn engine_of(number: u32) -> u64 {
        if_its(number, &ENGINE)
    }

    extern "system" fn siren_of(number: u32) -> u64 {
        if_its(number, &SIREN)
    }

    extern "system" fn sets_its_mark(part: u64, on: u8) {
        if part != ENGINE.as_ptr() as u64 {
            WRONG.fetch_add(1, Ordering::SeqCst);
            return;
        }
        ENGINE[0x220 / 4].store(u32::from(on), Ordering::SeqCst);
    }

    extern "system" fn sets_its_sound(handle: *const trainer::ScriptHandle, sound: i32, _: i32, _: i32) {
        // SAFETY: two words of what the engine gives the title, whatever it is.
        if unsafe { (*handle).0 } != [CAR.load(Ordering::SeqCst), 1] {
            WRONG.fetch_add(1, Ordering::SeqCst);
            return;
        }
        SIREN[0x60 / 4].store((sound as u32) << 3, Ordering::SeqCst);
    }

    /// The engine takes it for the lock of the doors, which it opens.
    extern "system" fn opens_a_lock(part: u64, _: u8, sound: u8, _: u8) {
        assert_eq!(part, SIREN.as_ptr() as u64);
        SIREN[0x60 / 4].store(u32::from(sound) << 3, Ordering::SeqCst);
    }

    /// The title with one car, whose siren is off.
    fn with_a_car() -> (fake_title::Title, u64) {
        let mut t = title();
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_veh_engine_comp = of(engine_of as *const ());
        t.table.fn_get_veh_door_lock_comp = of(siren_of as *const ());
        t.table.veh_door_lock_flags_off = 0x60;
        t.table.veh_siren_flags = 0x220;
        t.table.fn_veh_set_siren = of(sets_its_mark as *const ());
        t.table.fn_veh_set_emergency_siren_state = of(sets_its_sound as *const ());
        t.table.fn_veh_door_lock_set_state = of(opens_a_lock as *const ());
        COOP_WS_VEH_SIREN_STATE.lock().unwrap().clear();
        [&ENGINE, &SIREN].iter().for_each(|part| part.iter().for_each(|word| word.store(0, Ordering::SeqCst)));
        WRONG.store(0, Ordering::SeqCst);
        let car = t.make(Kind::Vehicle, [0.0; 3]);
        CAR.store(car, Ordering::SeqCst);
        NUMBER.store(fake_title::number(car), Ordering::SeqCst);
        (t, car)
    }

    #[test]
    fn a_siren_of_the_hosts_streets_sounds_here_and_goes_quiet_again() {
        let (t, car) = with_a_car();
        for on in [true, false] {
            apply_world_sync_veh_siren(BASE, &t.table, car, on);
            assert_eq!(WRONG.load(Ordering::SeqCst), 0, "the title takes the part for the one and a handle for the other");
            let mark = ENGINE[0x220 / 4].load(Ordering::SeqCst) != 0;
            assert_eq!((siren_is_on(BASE, &t.table, car), mark), (on, on));
        }
    }

    /// Every half second, within twelve metres of a friend's vehicle.
    #[test]
    fn a_friends_siren_goes_on_as_their_car_is_unlocked_for_who_is_near_it() {
        let (t, car) = with_a_car();
        SIREN[0x60 / 4].store(1 << 3, Ordering::SeqCst);
        ensure_warped_vehicle_ready(BASE, &t.table, car);
        assert!(siren_is_on(BASE, &t.table, car));
    }

    #[test]
    fn a_host_tells_the_siren_that_is_on_and_no_other() {
        let (t, car) = with_a_car();
        let other = t.make(Kind::Vehicle, [9.0, 0.0, 0.0]);
        let told = |veh| vehicle_state(BASE, &t.table, veh).flags & WS_VEH_FLAG_SIREN_ON != 0;
        assert_eq!((told(car), told(other)), (false, false));
        SIREN[0x60 / 4].store(2 << 3, Ordering::SeqCst);
        assert_eq!((told(car), told(other)), (true, false), "whichever of its sounds it is");
        // (The low bits are no siren's.)
        SIREN[0x60 / 4].store(!u32::from(SIREN_SOUND), Ordering::SeqCst);
        assert!(!told(car));
    }
}
