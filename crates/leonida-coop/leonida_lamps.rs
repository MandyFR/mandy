// The small things that are seen of a player: the indicators of their vehicle, the weapon on their back, and what stands
// open of the vehicle they left. Included into `hook.rs`; what is said of the first two is in `leonida_looks.rs`. Written
// for Leonida.

/// The lamps that flash on the vehicle of a reference, and the call that has them flash: the title's own natives, which
/// the application calls (`leonida_hle::online::Title`).
type LampsOf = fn([u64; 2]) -> Option<u8>;
type SetLamps = fn([u64; 2], u8);
static LAMPS: std::sync::OnceLock<(LampsOf, SetLamps)> = std::sync::OnceLock::new();

pub fn leonida_lamps(of: LampsOf, set: SetLamps) {
    let _ = LAMPS.set((of, set));
}

/// A lamp seen dark between two flashes is still on.
const FLASHES_MS: u64 = 900;

/// The lamps of the vehicle this PC's player drives: when each was last lit.
#[derive(Clone, Copy, Default)]
struct Lit {
    veh: u64,
    at_ms: [u64; 2],
}

impl Lit {
    fn look(&mut self, veh: u64, lamps: u8, now_ms: u64) -> u8 {
        if self.veh != veh {
            *self = Self { veh, at_ms: [0; 2] };
        }
        let mut on = 0;
        for (i, at) in self.at_ms.iter_mut().enumerate() {
            if lamps & (1 << i) != 0 {
                *at = now_ms;
            }
            if *at != 0 && now_ms.saturating_sub(*at) < FLASHES_MS {
                on |= 1 << i;
            }
        }
        on
    }
}

static LIT: Mutex<Lit> = Mutex::new(Lit { veh: 0, at_ms: [0; 2] });

/// What the others are to see: `drives`, the vehicle this player drives; `chosen`, their weapon, and `said`, the one in
/// their hand; `air`, how they are in the air.
fn say_own_looks(
    base: u64,
    rvas: &RvaTable,
    tick: u64,
    drives: Option<u64>,
    (chosen, said): (u32, u32),
    air: impl FnOnce() -> u8,
) {
    if tick % 3 != 0 {
        return;
    }
    let lamps = drives.and_then(|veh| {
        let handle = get_entity_script_handle(base, rvas, veh)?;
        let lamps = LAMPS.get()?.0(handle.0)?;
        Some(LIT.lock().unwrap_or_else(|e| e.into_inner()).look(veh, lamps, hook_monotonic_ms()))
    });
    let away = if chosen == said || is_bare_hands(base, rvas, chosen) { 0 } else { chosen };
    if drives.is_none() {
        crate::coop::leonida_say_foot(0);
    }
    crate::coop::leonida_say_looks(away, lamps.unwrap_or(0), air());
}

/// The lamps told to a copy: whose, which vehicle, and what.
static LAMPS_TOLD: Mutex<Vec<(u32, u64, u8)>> = Mutex::new(Vec::new());

/// The copy of a player's vehicle has its lamps.
fn show_lamps(base: u64, rvas: &RvaTable, peer_id: u32, veh: u64) {
    // (They are in one: the next they leave is left anew.)
    LEFT_DARK.lock().unwrap_or_else(|e| e.into_inner()).retain(|left| left.0 != peer_id);
    let (Some((_, set)), Some((_, lamps))) = (LAMPS.get(), crate::coop::leonida_looks_of(peer_id)) else {
        return;
    };
    let mut told = LAMPS_TOLD.lock().unwrap_or_else(|e| e.into_inner());
    let was = told.iter().position(|t| t.0 == peer_id);
    // (A vehicle just made has none on.)
    if was.map_or(lamps == 0, |i| told[i] == (peer_id, veh, lamps)) {
        return;
    }
    let Some(handle) = get_entity_script_handle(base, rvas, veh) else {
        return;
    };
    set(handle.0, lamps);
    was.map(|i| told.remove(i));
    if told.len() >= 32 {
        told.remove(0);
    }
    told.push((peer_id, veh, lamps));
}

/// The vehicles that were seen to since their player left them: whose, and which.
static LEFT_DARK: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());

/// The vehicle `veh` that player `peer_id`, whose character is `ped`, left behind: open for whoever wants it, when it is
/// time to see to that, and no more. The engine had it made ready to drive for as long as somebody was near, so that its
/// engine ran again and again; and its lamps, its siren and its horn stayed as they were told last, for good.
///
/// Once nobody sits in it all of that is off, once. One that another drives by then is theirs.
fn see_to_what_was_left(base: u64, rvas: &RvaTable, (peer_id, ped, veh): (u32, u64, u64), doors: u8, opens: bool, tick: u64) {
    if opens {
        opens_what_was_left(base, rvas, veh);
    }
    let left = (peer_id, veh);
    let mut dark = LEFT_DARK.lock().unwrap_or_else(|e| e.into_inner());
    if dark.contains(&left) {
        return;
    }
    let is_anothers = read_veh_driver_ped_safe(base, rvas, veh).is_some_and(|driver| driver != ped);
    if !is_anothers && read_veh_occupied_seats_mask(base, rvas, veh, &[]).0 != 0 {
        return;
    }
    dark.retain(|left| left.0 != peer_id);
    dark.push(left);
    drop(dark);
    if is_anothers {
        return;
    }
    let doors = crate::coop::pack_veh_flags_with_door_mask(0, doors);
    // (As if all of it was on: what was told last may not be what it shows.)
    if let Ok(mut told) = COOP_PEER_VEH_FLAGS.try_lock() {
        told.retain(|told| told.0 != peer_id);
        told.push((peer_id, veh, doors | !crate::coop::VEH_FLAG_DOORS_OPEN_MASK));
    }
    apply_remote_veh_controls_and_flags(base, rvas, peer_id, veh, 0.0, 0, doors, true, 0.0, false, tick);
    let mut told = LAMPS_TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, set)) = LAMPS.get()
        && let Some(lamps) = told.iter_mut().find(|told| (told.0, told.1) == left && told.2 != 0)
        && let Some(handle) = get_entity_script_handle(base, rvas, veh)
    {
        set(handle.0, 0);
        lamps.2 = 0;
    }
}

/// (Its engine is for whoever gets in: [`ensure_warped_vehicle_ready`] is for a vehicle somebody is to drive.)
fn opens_what_was_left(base: u64, rvas: &RvaTable, veh: u64) {
    let _ = bypass_vehicle_immobilizer_ex(base, rvas, veh, true, true);
    if rvas.fn_veh_set_lock_flag != 0
        && let Some(handle) = get_entity_script_handle(base, rvas, veh)
    {
        // SAFETY: the title's own function, as the engine calls it elsewhere, on its thread.
        let unlock: extern "system" fn(*const trainer::ScriptHandle, u32) =
            unsafe { std::mem::transmute((base + rvas.fn_veh_set_lock_flag) as usize) };
        unlock(&handle, u32::from(veh_lock_flag_arg(false)));
    }
}

/// The weapons given to a character for its back: whose, the character, the weapon.
const ON_ONE_BACK: usize = 8;
static ON_BACKS: Mutex<Vec<(u32, u64, u32)>> = Mutex::new(Vec::new());

/// A player who joins with a gun on their back had bare hands here until they took it: their character is given it, once,
/// and goes on holding what they hold.
fn carries_on_their_back(base: u64, rvas: &RvaTable, peer_id: u32, ped: u64, holds: u32) {
    let Some((away, _)) = crate::coop::leonida_looks_of(peer_id).filter(|l| l.0 != 0 && l.0 != holds) else {
        return;
    };
    let given = (peer_id, ped, away);
    let mut all = ON_BACKS.lock().unwrap_or_else(|e| e.into_inner());
    if all.contains(&given) {
        return;
    }
    all.retain(|g| g.0 != peer_id || g.1 == ped);
    // (Nobody has more on their back than that, whatever they say.)
    if all.iter().filter(|g| g.0 == peer_id).count() >= ON_ONE_BACK {
        return;
    }
    all.push(given);
    drop(all);
    if rvas.fn_get_weapon_info == 0 || has_ped_got_weapon_native(base, rvas, ped, away) {
        return;
    }
    // SAFETY: the title's own look-up of a weapon by its key: null for one it does not know.
    let info: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_weapon_info) as usize) };
    let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).unwrap_or(0);
    if info(away) <= 0x10000 || number == 0 {
        return;
    }
    let added = [rvas.fn_get_ped_inv_alt, rvas.fn_get_ped_inventory].into_iter().filter(|f| *f != 0).any(|f| {
        // SAFETY: the title's own look-up of a character's inventory, by its number.
        let inventory: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + f) as usize) };
        let inventory = inventory(number);
        inventory > 0x10000 && add_weapon_via_wep_inv(base, rvas, inventory, away) != 0
    });
    if added {
        let _ = sync_coop_peer_weapon(base, rvas, ped, holds);
    }
}

/// The doors, bonnet and boot that stand open of the vehicle this player left: told while they are within twenty metres of
/// it. From farther they stay as they were told last: nothing said was all of them shut, and the boot closed at the
/// friends' as its owner walked away.
fn doors_of_the_vehicle_left(base: u64, rvas: &RvaTable, veh: u64, from: [f32; 3]) -> Option<u8> {
    const SEEN_FROM_M: f32 = 20.0;
    if veh <= 0x10000 {
        return None;
    }
    let near = trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh)
        && trainer::read_entity_basis_and_pos(veh, rvas).is_some_and(|(_, _, _, at)| length(minus(at, from)) <= SEEN_FROM_M);
    if near { Some(read_vehicle_doors_open_mask(base, rvas, veh)) } else { crate::coop::local_veh_door_mask_override() }
}

#[cfg(test)]
mod leonida_lamps_tests {
    use super::fake_title::{self, Kind, title};
    use super::*;

    /// What runs of a vehicle, as the title was told it last.
    static RUNS: Mutex<Vec<(&str, i32)>> = Mutex::new(Vec::new());

    fn runs(what: &'static str, how: i32) {
        let mut all = RUNS.lock().unwrap();
        all.retain(|one| one.0 != what);
        all.push((what, how));
        all.sort();
    }

    extern "system" fn engine(_: *const trainer::ScriptHandle, on: u8) {
        runs("engine", i32::from(on));
    }

    extern "system" fn lights(_: u64, how: i32) {
        runs("lights", how);
    }

    extern "system" fn full_beam(_: u64, on: u8) {
        runs("full beam", i32::from(on));
    }

    extern "system" fn no_horn(_: u64, _: u32) {
        runs("horn", 0);
    }

    extern "system" fn siren(_: *const trainer::ScriptHandle, sound: i32, _: i32, _: i32) {
        runs("siren", sound);
    }

    extern "system" fn is_open(_: *const trainer::ScriptHandle, open: u32) {
        runs("open", open as i32);
    }

    extern "system" fn a_part(_: u32) -> u64 {
        static PART: [AtomicU32; 0x100] = [const { AtomicU32::new(0) }; 0x100];
        PART.as_ptr() as u64
    }

    #[test]
    fn a_vehicle_its_player_left_goes_dark_and_quiet_and_is_open() {
        let mut t = title();
        let of = |f: *const ()| f as u64 - fake_title::BASE;
        t.table.fn_get_veh_engine_comp = of(a_part as *const ());
        t.table.fn_veh_set_engine_bit_220 = of(engine as *const ());
        t.table.fn_veh_set_lights_direct = of(lights as *const ());
        t.table.fn_veh_set_fullbeam_direct = of(full_beam as *const ());
        t.table.fn_veh_stop_horn_direct = of(no_horn as *const ());
        t.table.fn_veh_set_emergency_siren_state = of(siren as *const ());
        t.table.fn_veh_set_lock_flag = of(is_open as *const ());
        LEFT_DARK.lock().unwrap().clear();
        let (car, theirs) = (t.make(Kind::Vehicle, [0.0; 3]), t.make(Kind::Ped, [0.0; 3]));
        let (friend, driver) = (t.make(Kind::Ped, [0.0; 3]), t.make(Kind::Ped, [0.0; 3]));
        t.seats(car, 4);
        t.sit(theirs, car, 0);
        t.sit(friend, car, 1);
        let on = [("engine", 1), ("full beam", 1), ("horn", 1), ("lights", 2), ("siren", 1)];
        let as_told = || *RUNS.lock().unwrap() = on.to_vec();
        let now = || RUNS.lock().unwrap().clone();
        let see = |opens| see_to_what_was_left(fake_title::BASE, &t.table, (9, theirs, car), 0, opens, 60);
        as_told();
        see(false);
        fake_title::is_out(theirs);
        see(false);
        assert_eq!(now(), on, "somebody sits in it");
        fake_title::is_out(friend);
        see(false);
        let off = [("engine", 0), ("full beam", 0), ("horn", 0), ("lights", 1), ("siren", 0)];
        assert_eq!(now(), off);
        // It is opened now and then for whoever is near, and nothing else happens to it.
        see(true);
        assert_eq!(now(), [&off[..4], &[("open", 1), ("siren", 0)]].concat());
        // Who gets in has it as they have it.
        as_told();
        see(false);
        assert_eq!(now(), on);
        // It is left again, and somebody else is at the wheel at once.
        LEFT_DARK.lock().unwrap().clear();
        t.sit(driver, car, 0);
        see(false);
        fake_title::is_out(driver);
        see(false);
        assert_eq!(now(), on, "it is theirs");
        RUNS.lock().unwrap().clear();
    }

    #[test]
    fn a_lamp_that_flashes_is_on_until_it_stays_dark() {
        let mut lit = Lit::default();
        assert_eq!(lit.look(7, 0, 1_000), 0);
        // Half a second lit, half a second dark: the left one.
        for ms in (1_000..6_000).step_by(100) {
            assert_eq!(lit.look(7, u8::from(ms / 500 % 2 == 0), ms), 1, "at {ms}");
        }
        assert_eq!(lit.look(7, 2, 6_100), 3);
        assert_eq!((lit.look(7, 0, 6_900), lit.look(7, 0, 7_100)), (2, 0));
        assert_eq!((lit.look(7, 3, 8_000), lit.look(8, 0, 8_036)), (3, 0), "another vehicle");
    }

    #[test]
    fn a_boot_left_open_stays_open_as_its_owner_walks_away() {
        use crate::coop::{DOOR_BIT_FL, set_local_veh_door_mask};
        let t = title();
        let car = t.make(Kind::Vehicle, [0.0; 3]);
        let seen = |veh, from: [f32; 3]| doors_of_the_vehicle_left(fake_title::BASE, &t.table, veh, from);
        set_local_veh_door_mask(Some(DOOR_BIT_FL));
        assert_eq!(seen(car, [25.0, 0.0, 0.0]), Some(DOOR_BIT_FL), "as it was told last");
        fake_title::remove(car);
        assert_eq!(seen(car, [0.0; 3]), Some(DOOR_BIT_FL), "the title took it away here");
        assert_eq!(seen(0, [0.0; 3]), None, "there is none");
        let car = t.make(Kind::Vehicle, [0.0; 3]);
        assert_eq!(seen(car, [10.0, 0.0, 0.0]), Some(0), "looked at from near by");
        set_local_veh_door_mask(None);
    }
}
