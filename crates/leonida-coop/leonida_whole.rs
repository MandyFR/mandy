// Whether something of the title's is made to the end and not on its way out: included into `hook.rs`. Written for Leonida.
//
// The title makes its characters and vehicles in steps, and takes them away in steps: for some updates one has its place in
// the tables, its number and its position, and a part of it is not there yet, or no more. Some of the title's own calls
// follow such a part without a look. The one that takes somebody out of a vehicle does (`leonida_way_out.rs`); so does the
// one that gives a vehicle one of its model's colours, `0x1a1fe50`, which goes by its model and by the part with its dirt;
// and the one that gives it a kit, `0x3d452c0`, by the vehicle's own part. The game ends there.
//
// The title says itself whether it is done with one: each has the state asked of it beside the state it has, and is given its
// parts as it comes to it (`leonida_updates.rs`).
//
// So nothing is put on, taken off, painted, marked or held but what is all there. That is asked right before, in the same
// update, each time, and never remembered.

/// Whether vehicle `veh`, which had the number `number` when it was seen, is all there: it is in the table and in the state
/// asked of it, its model and its own part are there, nobody asked the title to take it away, and if it is a wagon so is its
/// train. ([`is_all_there`] is for who only looks: it says yes where this title has not the look-up of that part.)
fn vehicle_is_all_there(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> bool {
    PartsOf::of(base, rvas).vehicle.is_some()
        && is_all_there(base, rvas, veh, number)
        && is_made_whole(veh as usize, None)
        && read_entity_model_hash64(veh) != 0
}

/// Whether character `ped`, which had the number `number` when it was seen, is all there: it is in the table and in the state
/// asked of it, it has a body, a seat and its own part, nobody puts it into the world this moment, and the title is not
/// taking it away.
fn person_is_all_there(base: u64, rvas: &RvaTable, ped: u64, number: u32) -> bool {
    let part = || {
        // SAFETY: the title's own look-up by a number, which reads its tables.
        let of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_ped_player_comp) as usize) };
        Some(of(number) as usize).filter(|part| *part > 0x10000)
    };
    number != 0
        && trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped)
        && entity_number(rvas, ped) == number
        && is_made_whole(ped as usize, (rvas.fn_get_ped_player_comp != 0).then(part).flatten())
        && has_a_body(rvas, ped)
        && read_entity_model_hash64(ped) != 0
        && ped_is_complete(base, rvas, ped)
        && !is_ped_destroying_or_missing_ecs_comp(base, rvas, ped)
}

fn entity_is_all_there(base: u64, rvas: &RvaTable, entity: u64, number: u32, is_veh: bool) -> bool {
    if is_veh { vehicle_is_all_there(base, rvas, entity, number) } else { person_is_all_there(base, rvas, entity, number) }
}

#[cfg(test)]
mod leonida_whole_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    /// One the title is still making, one it takes away, and one whose number went to another: none of them is.
    #[test]
    fn what_is_being_made_or_goes_is_not_all_there() {
        let t = title();
        let make = |kind| {
            let one = t.make(kind, [10.0, 0.0, 0.0]);
            fake_title::set_model(one, 7);
            (one, fake_title::number(one))
        };
        let car = |(veh, number)| vehicle_is_all_there(BASE, &t.table, veh, number);
        let to_come = |entity: u64, asked: u16| {
            assert!(trainer::safe_write::<[u16; 2]>(entity as usize + UPDATED_STATES, [asked, 4]));
        };
        let [whole, bare, torn, going] = [0; 4].map(|_| make(Kind::Vehicle));
        assert!(car(whole) && !car((whole.0, whole.1 + 1)) && !car((whole.0, 0)) && !car((0, whole.1)));
        fake_title::set_model(bare.0, 0);
        fake_title::take_parts(torn.0);
        fake_title::mark_going(going.0);
        assert!([bare, torn, going].iter().all(|one| !car(*one)));
        to_come(whole.0, 6);
        assert!(!car(whole), "the title brings it to its state just now");
        to_come(whole.0, 4);
        assert!(car(whole));
        let person = |(ped, number)| person_is_all_there(BASE, &t.table, ped, number);
        let [whole, bare, seatless, torn, gone] = [0; 5].map(|_| make(Kind::Ped));
        assert!(person(whole) && !person((whole.0, whole.1 + 1)));
        fake_title::set_model(bare.0, 0);
        fake_title::take_seating_part(seatless.0);
        fake_title::take_parts(torn.0);
        fake_title::remove(gone.0);
        assert!([bare, seatless, torn, gone].iter().all(|one| !person(*one)));
        fake_title::give_seating_part(seatless.0);
        assert!(person(seatless), "it is, once the title is done");
        to_come(seatless.0, 6);
        assert!(!person(seatless));
        to_come(seatless.0, 4);
        let part = fake_title::part_of_person(seatless.0) as usize + IN_THE_WORLD;
        for (mark, is) in [(BEGUN, false), (BEGUN | DONE, true)] {
            assert!(trainer::safe_write::<u8>(part, mark) && person(seatless) == is);
        }
        assert!(!vehicle_is_all_there(BASE, &t.table, seatless.0, seatless.1));
    }
}
