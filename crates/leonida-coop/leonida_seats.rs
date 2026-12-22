// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: whether a character may be put into a
// seat now. Written for Leonida.
//
// Where a character and the vehicle are not in the same place (0xa0 in both), the title's seating marks a component of the
// character, and never asks whether there is one: a character made a moment ago may have none, and the title then wrote to
// 0x60 (an access violation in what `set_ped_into_vehicle_direct` calls). No number of updates to wait says when it comes:
// it was still missing a quarter of a second after the character was made. So it is looked up before, as the title does.

/// `(id of the entity)`: the component, 0 where it has none. It only reads the title's tables.
type SeatingComponentOf = extern "system" fn(u32) -> u64;

/// In an entity: its id, and the place it is in.
const ENTITY_ID: u64 = 0x9C;
const ENTITY_PLACE: u64 = 0xA0;

/// The seatings put off for that, in the same place as the vehicle and in another.
static SEATINGS_PUT_OFF: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether the title can put `ped` into `veh` now, both live. `true` where the table does not say how to tell.
fn ped_can_be_seated(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> bool {
    let rva = rvas.leonida_rva("seating_component_of");
    if rva == 0 {
        return true;
    }
    // SAFETY: the title's own look-up, on the title's thread, as its seating does it a moment later.
    let component_of: SeatingComponentOf = unsafe { std::mem::transmute((base + rva) as usize) };
    let there = trainer::safe_read::<u32>((ped + ENTITY_ID) as usize).is_some_and(|id| component_of(id) != 0);
    if !there {
        let place = |entity: u64| trainer::safe_read::<u32>((entity + ENTITY_PLACE) as usize);
        let elsewhere = place(ped) != place(veh);
        let n = SEATINGS_PUT_OFF[usize::from(elsewhere)].fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            let place = if elsewhere { "another place than" } else { "the same place as" };
            tracing::info!("online: {n} seatings put off so far, the character not complete and in {place} the vehicle");
        }
    }
    there
}

#[cfg(test)]
mod leonida_seats_tests {
    use super::*;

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
        let key = PrologueKey::<15>::new("seating_component_of", 0xc2c5_aa1f_8a0d_4b3f);
        // The key is looked at first, and fits. That the bytes hold a call then only says that no hook can be placed
        // there, and none is: the function is called.
        assert_eq!(place_hook_tests::in_file(&file, rva, &key), Err("one of them jumps, calls or returns".into()));
    }
}
