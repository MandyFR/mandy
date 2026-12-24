// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: whether a character may be put into a
// seat now. Written for Leonida.
//
// Where a character and the vehicle are not in the same place (0xa0 in both), the title's seating marks a component of the
// character, and never asks whether there is one: a character made a moment ago may have none, and the title then wrote to
// 0x60 (an access violation in what `set_ped_into_vehicle_direct` calls). No number of updates to wait says when it comes:
// it was still missing a quarter of a second after the character was made. So it is looked up before, as the title does.

/// `(id of the entity)`: the component, 0 where it has none. It only reads the title's tables.
type SeatingComponentOf = extern "system" fn(u32) -> u64;
const SEATING_COMPONENT_OF_START: PrologueKey<15> = PrologueKey::new("seating_component_of", 0xc2c5_aa1f_8a0d_4b3f);

/// In an entity: its id, and the place it is in.
const ENTITY_ID: u64 = 0x9C;
const ENTITY_PLACE: u64 = 0xA0;

/// The seatings put off for that: in the same place as the vehicle, and in another.
static SEATINGS_PUT_OFF: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether the title can put `ped` into `veh` now, both live: its own condition, and no more, for a seating asked for once.
fn ped_can_be_seated(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> bool {
    in_one_place(ped, veh) || ped_is_complete(base, rvas, ped) || !seating_put_off(true)
}

/// The same for a seating that is tried again later: a character with no component waits in the vehicle's own place too, as
/// the title looks at the places only at the end of the seating.
fn driver_can_be_seated(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> bool {
    ped_is_complete(base, rvas, ped) || !seating_put_off(!in_one_place(ped, veh))
}

fn in_one_place(ped: u64, veh: u64) -> bool {
    let place = |entity: u64| trainer::safe_read::<u32>((entity + ENTITY_PLACE) as usize);
    place(ped) == place(veh)
}

/// Whether the title finds the component its seating marks. `true` where this title has not the look-up the table says.
fn ped_is_complete(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    let find = || {
        let at = (base + Some(rvas.leonida_rva("seating_component_of")).filter(|&rva| rva != 0)?) as usize;
        let known = cfg!(test) || trainer::safe_read::<[u8; 15]>(at).is_some_and(|code| SEATING_COMPONENT_OF_START.matches(&code));
        if !known {
            tracing::warn!("online: characters are seated without a look at whether they are complete: other code there");
            return None;
        }
        // SAFETY: the title's own look-up, its first bytes just compared; or a function of the tests.
        Some(unsafe { std::mem::transmute::<usize, SeatingComponentOf>(at) })
    };
    #[cfg(not(test))]
    let look_up = {
        static LOOK_UP: std::sync::OnceLock<Option<SeatingComponentOf>> = std::sync::OnceLock::new();
        *LOOK_UP.get_or_init(find)
    };
    #[cfg(test)]
    let look_up = find();
    // Called on the title's thread, as its seating does a moment later.
    look_up.is_none_or(|component_of| {
        trainer::safe_read::<u32>((ped + ENTITY_ID) as usize).is_some_and(|id| component_of(id) != 0)
    })
}

/// Counts a seating put off, and says so at the first, the second, the fourth...; always `true`.
fn seating_put_off(elsewhere: bool) -> bool {
    let n = SEATINGS_PUT_OFF[usize::from(elsewhere)].fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        let place = if elsewhere { "another place than" } else { "the same place as" };
        tracing::info!("online: {n} seatings put off so far, the character not complete and in {place} the vehicle");
    }
    true
}

#[cfg(test)]
mod leonida_seats_tests {
    use super::*;

    #[test]
    fn a_place_is_the_entitys_own_number() {
        let entity = |place: u32| {
            let mut e = [0u32; 64];
            e[ENTITY_PLACE as usize / 4] = place;
            e
        };
        let (a, b, c) = (entity(7), entity(7), entity(0x1_0007));
        let at = |e: &[u32; 64]| e.as_ptr() as u64;
        assert_eq!([in_one_place(at(&a), at(&b)), in_one_place(at(&a), at(&c))], [true, false]);
    }

    /// The place in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_look_up_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let rva = RvaTable::leonida_embedded().leonida_rva("seating_component_of");
        // The key is looked at first, and fits. That the bytes hold a call then only says that no hook can be placed
        // there, and none is: the function is called.
        assert_eq!(place_hook_tests::in_file(&file, rva, &SEATING_COMPONENT_OF_START), Err("one of them jumps, calls or returns".into()));
    }
}
