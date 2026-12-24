// Whether something of the title's is made to the end and not on its way out: included into `hook.rs`. Written for Leonida.
//
// The title makes its characters and vehicles in steps, and takes them away in steps: for some updates one has its place in
// the tables, its number and its position, and a part of it is not there yet, or no more. Some of the title's own calls
// follow such a part without a look. The one that takes somebody out of a vehicle does (`leonida_way_out.rs`); so does the
// one that gives a vehicle one of its model's colours, `0x1a1fe50`, which goes by its model and by the part with its dirt;
// and the one that gives it a kit, `0x3d452c0`, by the vehicle's own part. The game ends there.
//
// The title says itself whether it is done making one (`leonida_whole.rs`): that comes first.
//
// So nothing is put on, taken off, painted, marked or held but what is all there. That is asked right before, in the same
// update, each time, and never remembered.

/// Whether the title is done with an entity: it has the state asked of it, and a character is in the world. (One that never
/// is counts as whole for others, who take it away after a while: nothing is put on it.)
fn title_is_done_with(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    is_at_rest(base, rvas, entity) && (rvas.leonida_rva("update_entity_now") == 0 || how_far(base, rvas, entity) == Made::Whole)
}

/// Whether vehicle `veh`, which had the number `number` when it was seen, is all there: it is in the table and in the state
/// asked of it, its model and its own part are there, nobody asked the title to take it away, and if it is a wagon so is its
/// train. ([`is_all_there`] is for who only looks: it says yes where this title has not the look-up of that part.)
fn vehicle_is_all_there(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> bool {
    PartsOf::of(base, rvas).vehicle.is_some()
        && is_all_there(base, rvas, veh, number)
        && title_is_done_with(base, rvas, veh)
        && read_entity_model_hash64(veh) != 0
}

/// Whether character `ped`, which had the number `number` when it was seen, is all there: it is in the table and in the state
/// asked of it, it has a body, a seat and its own part, it was put into the world, and the title is not taking it away.
fn person_is_all_there(base: u64, rvas: &RvaTable, ped: u64, number: u32) -> bool {
    number != 0
        && trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped)
        && entity_number(rvas, ped) == number
        && title_is_done_with(base, rvas, ped)
        && has_a_body(rvas, ped)
        && read_entity_model_hash64(ped) != 0
        && ped_is_complete(base, rvas, ped)
        && !is_ped_destroying_or_missing_ecs_comp(base, rvas, ped)
}

fn entity_is_all_there(base: u64, rvas: &RvaTable, entity: u64, number: u32, is_veh: bool) -> bool {
    if is_veh { vehicle_is_all_there(base, rvas, entity, number) } else { person_is_all_there(base, rvas, entity, number) }
}

#[cfg(test)]
mod leonida_all_there_tests {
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
        let to_come = |entity: u64, asked: u16| fake_title::has_state(entity, 4, asked);
        let [whole, bare, torn, going] = [0; 4].map(|_| make(Kind::Vehicle));
        assert!(car(whole) && !car((whole.0, whole.1 + 1)) && !car((whole.0, 0)) && !car((0, whole.1)));
        fake_title::set_model(bare.0, 0);
        fake_title::take_parts(torn.0);
        fake_title::mark_going(going.0);
        assert!([bare, torn, going].iter().all(|one| !car(*one)));
        to_come(whole.0, 6);
        assert!(!car(whole), "the title brings it to its state just now");
        fake_title::has_state(whole.0, 0, 0);
        assert!(!car(whole), "it has none at all");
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
        for (mark, is) in [(0, false), (BEGUN, false), (BEGUN | DONE, true)] {
            fake_title::set_in_the_world(seatless.0, mark);
            assert_eq!(person(seatless), is, "{mark}");
        }
        assert!(!vehicle_is_all_there(BASE, &t.table, seatless.0, seatless.1));
    }
}
