// The title's script handles, and an entity's speed without one: included into `hook.rs`. Written for Leonida.
//
// Most of the title's calls the engine makes take an entity by a script's handle. The title makes one for an entity the
// first time it is asked, keeps it for as long as the entity is there, and has room for so many: when there is none left,
// it stops the game. A session asked for one of each car and passer-by whose speed it read. In a busy street there are a
// thousand.
//
// So an entity's speed is read the way the title's own call does it once it has the entity ([`speed_of`]), and where a
// handle is needed all the same, one that is there is taken, and one is made only while there is plenty of room
// ([`script_handle_of`]).

/// `(where to, the body's number in the physics, a point)`: how fast that body moves at that point of the world.
type SpeedAt = extern "system" fn(*mut trainer::Vec4A, u32, *const trainer::Vec4A);
const SPEED_AT_START: PrologueKey<34> = PrologueKey::new("speed_at", 0xddb0_5f38_fab3_13e3);
/// In a body: its number in the physics, 0 while it is not in there.
const BODY_NUMBER: u64 = 0x10;
/// Of the title's handles, the part a session leaves alone: no more are made once so many quarters are taken.
const HANDLES_LEFT_QUARTERS: u32 = 1;

/// How many handles the title has made, and how many it has room for, if it can be read.
fn handles_taken(base: u64, rvas: &RvaTable) -> Option<(u32, u32)> {
    let at = Some(rvas.leonida_rva("script_handles")).filter(|rva| *rva != 0)?;
    let pool = trainer::safe_read::<u64>((base + at) as usize).filter(|pool| *pool > 0x10000)?;
    let word = |off: u64| trainer::safe_read::<u32>((pool + off) as usize);
    Some((word(rvas.pool_active_count)?, word(rvas.pool_max_count)?))
}

/// Whether one more may be made.
fn room_for_a_handle(base: u64, rvas: &RvaTable) -> bool {
    static SAID: AtomicBool = AtomicBool::new(false);
    let Some((taken, room)) = handles_taken(base, rvas) else { return true };
    let is = taken < room / 4 * (4 - HANDLES_LEFT_QUARTERS);
    if !is && !SAID.swap(true, Ordering::Relaxed) {
        tracing::warn!("online: {taken} of the title's {room} script handles are taken: no more are asked for");
    }
    is
}

/// The handle of an entity. `None`: it has none, and there is little room for more.
fn script_handle_of(base: u64, rvas: &RvaTable, entity: u64) -> Option<trainer::ScriptHandle> {
    if entity < 0x10000 || rvas.fn_get_script_handle_for_entity == 0 {
        return None;
    }
    // SAFETY: the title's own look-up `(entity, handle, how)`. How: 0 takes the one there is; 2 makes one if there is none.
    let get: extern "system" fn(u64, *mut trainer::ScriptHandle, u32) =
        unsafe { std::mem::transmute((base + rvas.fn_get_script_handle_for_entity) as usize) };
    let mut handle = trainer::ScriptHandle::default();
    get(entity, &mut handle, 0);
    if !handle.is_valid() && room_for_a_handle(base, rvas) {
        get(entity, &mut handle, 2);
    }
    handle.is_valid().then_some(handle)
}

/// The handle an entity has already, to read something by: none is made for that.
fn script_handle_there(base: u64, rvas: &RvaTable, entity: u64) -> Option<trainer::ScriptHandle> {
    if entity < 0x10000 || rvas.fn_get_script_handle_for_entity == 0 {
        return None;
    }
    // SAFETY: as in `script_handle_of`.
    let get: extern "system" fn(u64, *mut trainer::ScriptHandle, u32) =
        unsafe { std::mem::transmute((base + rvas.fn_get_script_handle_for_entity) as usize) };
    let mut handle = trainer::ScriptHandle::default();
    get(entity, &mut handle, 0);
    handle.is_valid().then_some(handle)
}

#[cfg(not(test))]
fn speed_at(base: u64, rvas: &RvaTable) -> Option<SpeedAt> {
    static FOUND: OnceLock<Option<SpeedAt>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let at = (base + Some(rvas.leonida_rva(SPEED_AT_START.name)).filter(|rva| *rva != 0)?) as usize;
        if !trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| SPEED_AT_START.matches(&code)) {
            tracing::warn!("online: speed_at: other code there; speeds are read another way");
            return None;
        }
        // SAFETY: the title's own function, its first bytes just compared.
        Some(unsafe { std::mem::transmute::<usize, SpeedAt>(at) })
    })
}

/// That of the tests' own title, whose code has no key.
#[cfg(test)]
fn speed_at(base: u64, rvas: &RvaTable) -> Option<SpeedAt> {
    let rva = Some(rvas.leonida_rva(SPEED_AT_START.name)).filter(|rva| *rva != 0)?;
    // SAFETY: a function of the tests.
    Some(unsafe { std::mem::transmute::<usize, SpeedAt>((base + rva) as usize) })
}

/// How fast an entity moves, in metres a second, as the title's own call finds it, without a handle. Somebody in a vehicle
/// goes as fast as it does. `None`: it cannot be told this way.
fn speed_of(base: u64, rvas: &RvaTable, entity: u64) -> Option<[f32; 3]> {
    let speed_at = speed_at(base, rvas)?;
    if rvas.entity_ph_inst == 0 || rvas.fn_get_phys_sync_comp == 0 {
        return None;
    }
    const SOMEBODY: u8 = 3;
    let kind = trainer::safe_read::<u8>((entity + 0x30) as usize)?;
    let entity = Some(entity).filter(|_| kind != SOMEBODY).or_else(|| read_ped_vehicle_ptr(base, rvas, entity)).unwrap_or(entity);
    let number = trainer::safe_read::<u32>((entity + rvas.ped_entity_id) as usize).filter(|n| *n != 0)?;
    // SAFETY: the title's own look-up, by the number of an entity: it reads its tables, and has null for one with none.
    let moves: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_phys_sync_comp) as usize) };
    let body = trainer::safe_read::<u64>((entity + rvas.entity_ph_inst) as usize)?;
    let its_number = Some(body)
        .filter(|body| *body > 0x10000 && moves(number) > 0x10000)
        .and_then(|body| trainer::safe_read::<u32>((body + BODY_NUMBER) as usize))
        .unwrap_or(0);
    if its_number == 0 {
        // (Nothing of it is in the physics: it stands.)
        return Some([0.0; 3]);
    }
    let at = trainer::unpack_sector_pos(trainer::safe_read::<[u32; 4]>((entity + rvas.ped_pos_packed) as usize)?);
    let mut goes = trainer::Vec4A([0.0; 4]);
    // (It looks itself whether that number is still a body's.)
    speed_at(&mut goes, its_number, &trainer::Vec4A([at[0], at[1], at[2], 0.0]));
    let goes = [goes.0[0], goes.0[1], goes.0[2]];
    goes.iter().all(|v| v.is_finite() && v.abs() < 500.0).then_some(goes)
}

#[cfg(test)]
mod leonida_handles_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    /// Seven hundred cars and room for four hundred handles: the title of the tests ends the game when it is asked for one
    /// more, as the real one does.
    #[test]
    fn a_busy_street_is_read_without_a_handle() {
        let t = title();
        t.player([0.0, 100.0, 20.0]);
        let cars: Vec<u64> = (0..699).map(|i| t.make(Kind::Vehicle, [i as f32, 130.0, 20.0])).collect();
        cars.iter().for_each(|car| fake_title::set_speed_of(*car, [3.0, 4.0, 0.0]));
        assert!(cars.iter().all(|car| read_entity_velocity_direct(BASE, &t.table, *car) == Some([3.0, 4.0, 0.0])));
        for car in &cars {
            let _ = read_veh_damage_snapshot(BASE, &t.table, *car, true);
        }
        assert_eq!(handles_taken(BASE, &t.table), Some((0, 400)));
        // One needs a handle for each: they are made for as long as there is plenty of room.
        let with = cars.iter().filter(|car| get_entity_script_handle(BASE, &t.table, **car).is_some()).count();
        assert_eq!((with, handles_taken(BASE, &t.table)), (300, Some((300, 400))));
        assert!(get_entity_script_handle(BASE, &t.table, cars[5]).is_some(), "one that is there is taken");
        // What becomes of them all is looked at, and nobody is asked for one more.
        let line = census(BASE, &t.table, [0.0, 100.0, 20.0]);
        assert!(line.contains("699 cars and bikes driven or moving"), "{line}");
        assert_eq!(handles_taken(BASE, &t.table), Some((300, 400)));
        // A car goes, and its handle with it.
        fake_title::remove(cars[0]);
        assert!(get_entity_script_handle(BASE, &t.table, cars[600]).is_some());
    }

    /// One the title is only making has no body yet, or one that is not in the physics: it stands.
    #[test]
    fn an_entity_without_a_body_stands() {
        let t = title();
        let car = t.make(Kind::Vehicle, [10.0, 100.0, 20.0]);
        fake_title::set_instance(car, 0);
        assert_eq!(read_entity_velocity_direct(BASE, &t.table, car), Some([0.0; 3]));
        // Somebody in a car goes as fast as it.
        let driver = t.make(Kind::Ped, [10.0, 100.0, 20.0]);
        fake_title::set_speed_of(car, [0.0, 20.0, 0.0]);
        t.sit(driver, car, 0);
        assert_eq!(read_entity_velocity_direct(BASE, &t.table, driver), Some([0.0, 20.0, 0.0]));
    }

    /// The places in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_call_where_the_table_says_too() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(SPEED_AT_START.name));
        assert!(code.is_some_and(|code| SPEED_AT_START.matches(&code)));
        // It is handed what is at 0x30 of an entity, 0x38 and 0x9C, and the title's own call reads the same.
        assert_eq!((table.entity_ph_inst, table.ped_entity_id, table.ped_pos_packed), (0x38, 0x9C, 0x70));
    }
}
