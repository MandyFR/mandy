// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: whether a character may be put into a
// seat now. Written for Leonida.
//
// Where a character and the vehicle are not in the same place (0xa0 in both), the title's seating marks a component of the
// character, and never asks whether there is one: a character made a moment ago may have none, and the title then wrote to
// 0x60 (an access violation in what `set_ped_into_vehicle_direct` calls). No number of updates to wait says when it comes:
// it was still missing a quarter of a second after the character was made. So it is looked up before, as the title does.

// The title says nothing when it does not seat somebody. Why it does not is read here before it is asked, by what its own
// seating looks at ([`why_not_seated`]). Of those the first is the one that left the host's cars empty: an animal has no part
// for a seat, and the engine, which knows an animal by the name of its model, has no names here. The gull on the wall was
// taken for a passer-by, and asked to drive.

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
    if !is_at_rest(base, rvas, veh) || !is_at_rest(base, rvas, ped) {
        return !seating_put_off(!in_one_place(ped, veh));
    }
    has_its_seats(base, rvas, veh)
        && (can_be_given_parts(base, rvas, ped) || !seating_put_off(!in_one_place(ped, veh)))
        && (in_one_place(ped, veh) || ped_is_complete(base, rvas, ped) || !seating_put_off(true))
}

/// Whether `veh`, which is live, has the two parts that the title's seating reads without a look at whether they are there:
/// its own, for the mark that it was put away, and that of its seats, when a passenger is given any that is free. One that is
/// being made, or taken apart, may have neither. `true` where the table has no look-up.
fn has_its_seats(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    let number = entity_number(rvas, veh);
    PartsOf::of(base, rvas).vehicle.is_none_or(|part_of| part_of(number) > 0x10000)
        && (rvas.fn_get_veh_seat_mgr == 0 || {
            // SAFETY: the title's own look-up by number, that only reads its tables.
            let seats_of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_veh_seat_mgr) as usize) };
            seats_of(number) > 0x10000
        })
}

/// Whether anybody can be put into the seat `seat` of `veh` as it is now: asked before somebody is made for it.
fn takes_somebody(base: u64, rvas: &RvaTable, veh: u64, seat: u8) -> bool {
    has_its_seats(base, rvas, veh)
        && !is_put_away(base, rvas, veh)
        && (seat == 0 || i32::from(seat) < read_veh_max_seats(base, rvas, veh))
}

fn is_put_away(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    let part = PartsOf::of(base, rvas).vehicle.map(|part_of| part_of(entity_number(rvas, veh))).filter(|part| *part > 0x10000);
    part.and_then(|part| trainer::safe_read::<u8>((part + VEHICLE_MARKS) as usize)).is_some_and(|marks| marks & PUT_AWAY != 0)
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

/// Why the title does not put somebody into a seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refused {
    /// It has no part for a seat and never will.
    Animal,
    /// It is not all there yet.
    NotWhole,
    /// It is still on its way out of another seat.
    LeavesAnother,
    /// Somebody sits there.
    Taken,
    /// So does somebody the title is taking away.
    TakenByOneWhoGoes,
    /// The title is taking the vehicle away, or it has no seats, or not all of its parts.
    VehicleGoes,
    /// It was asked, and gave the character no part to sit by: it has none left.
    NoPartToSit,
    /// Nor the vehicle the one it gives those that somebody sits in.
    NoPartForAnybody,
    /// They sit in another one.
    InAnother,
    /// None of these: that seat of the vehicle is not one it lets them have.
    TheTitle,
}

const REFUSALS: [(Refused, &str); 10] = [
    (Refused::Animal, "an animal"),
    (Refused::NotWhole, "not all there yet"),
    (Refused::LeavesAnother, "still leaving another seat"),
    (Refused::Taken, "the seat taken"),
    (Refused::TakenByOneWhoGoes, "the seat taken by one who goes"),
    (Refused::VehicleGoes, "the vehicle going"),
    (Refused::NoPartToSit, "with no part left for them to sit by"),
    (Refused::NoPartForAnybody, "with no part left for a vehicle somebody sits in"),
    (Refused::InAnother, "in another vehicle"),
    (Refused::TheTitle, "by the seat itself"),
];

/// How often each since the last line of the log.
static REFUSED: [AtomicU32; 10] = [const { AtomicU32::new(0) }; 10];

fn count_a_refusal(why: Refused) {
    REFUSED[why as usize].fetch_add(1, Ordering::Relaxed);
}

/// All since the last time, for the log; empty: none.
fn refusals_since() -> String {
    let all = REFUSALS.iter().map(|(why, what)| (REFUSED[*why as usize].swap(0, Ordering::Relaxed), what));
    all.filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect::<Vec<_>>().join(", ")
}

/// Whether `ped` is an animal: it has the title's part for those, which is what its own seating goes by.
fn is_an_animal(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    if rvas.fn_get_animal_tuning_comp == 0 {
        return false;
    }
    // SAFETY: the title's own look-up by number, that only reads its tables.
    let part_of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_animal_tuning_comp) as usize) };
    part_of(entity_number(rvas, ped)) > 0x10000
}

/// In a vehicle's part: its marks, of which one says that the title has put it away.
const VEHICLE_MARKS: u64 = 0x6A0;
const PUT_AWAY: u8 = 1 << 2;

/// What would keep the title from putting `ped` into the seat `seat` of `veh`, both live. Read, and nothing else.
fn why_not_seated(base: u64, rvas: &RvaTable, ped: u64, veh: u64, seat: i32) -> Option<Refused> {
    if is_an_animal(base, rvas, ped) {
        return Some(Refused::Animal);
    }
    if !ped_is_complete(base, rvas, ped) || is_ped_destroying_or_missing_ecs_comp(base, rvas, ped) {
        return Some(Refused::NotWhole);
    }
    // (Who never sat anywhere has no such part yet: the title makes it as it seats them.)
    if seat_part_of(base, rvas, ped).and_then(way_out_of).is_some() {
        return Some(Refused::LeavesAnother);
    }
    let number = entity_number(rvas, veh);
    if number == 0 || !has_its_seats(base, rvas, veh) || is_put_away(base, rvas, veh) {
        return Some(Refused::VehicleGoes);
    }
    if rvas.fn_get_veh_seat_mgr == 0 || rvas.fn_veh_get_ped_in_seat == 0 {
        return None;
    }
    // SAFETY: the title's own look-ups, as `read_veh_driver_ped_safe` calls them.
    let (seats_of, in_seat): (extern "system" fn(u32) -> u64, extern "system" fn(u64, i32) -> u64) = unsafe {
        (
            std::mem::transmute((base + rvas.fn_get_veh_seat_mgr) as usize),
            std::mem::transmute((base + rvas.fn_veh_get_ped_in_seat) as usize),
        )
    };
    let seats = seats_of(number);
    if seats <= 0x10000 {
        return Some(Refused::VehicleGoes);
    }
    let places = seats + if rvas.veh_seat_mgr_driver_seat_off != 0 { rvas.veh_seat_mgr_driver_seat_off } else { 0x40 };
    match in_seat(places, seat) {
        other if other <= 0x10000 || other == ped => None,
        other if trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, other) => Some(Refused::Taken),
        _ => Some(Refused::TakenByOneWhoGoes),
    }
}

/// The title was asked to put `ped` into `veh`, had nothing against it that [`why_not_seated`] knows of, and did not. By what its
/// own function does one after the other: it makes the character the part they sit by, the vehicle the one of those that
/// somebody sits in (`0x1628958`), and gives up where either is not made.
fn why_the_title_did_not(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> Refused {
    if rvas.fn_get_ped_flags_comp != 0 && seat_part_of(base, rvas, ped).is_none() {
        return Refused::NoPartToSit;
    }
    let part_of = rvas.leonida_rva("part_of_a_car_somebody_sits_in");
    if part_of != 0 {
        // SAFETY: the title's own look-up by number, that only reads its tables and answers 0 for none.
        let part_of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + part_of) as usize) };
        if part_of(entity_number(rvas, veh)) <= 0x10000 {
            return Refused::NoPartForAnybody;
        }
    }
    match read_ped_vehicle_ptr(base, rvas, ped) {
        Some(other) if other > 0x10000 && other != veh => Refused::InAnother,
        _ => Refused::TheTitle,
    }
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

// ---- Cars nobody can be put into ----
//
// Of some models the title never seats anybody at the wheel: read in the logs of two guests, four of them, some sixty
// refusals every ten seconds. Each car of those had one person made for it after the other, a place of the few there are
// (`leonida_places.rs`) for each, and was kept out of sight for two and a half seconds as it came, for a driver who never sat.

/// After so many different people who would not sit in cars of one model, with none who did, no more are made for them for a
/// while; then one is, and so on.
const REFUSES_AFTER: u32 = 3;
const REFUSES_FOR_MS: u64 = 60_000;

/// By model: how many were refused since somebody sat in one, and until when nobody is asked for.
static SEATS_NOBODY: Mutex<std::collections::BTreeMap<u64, (u32, u64)>> = Mutex::new(std::collections::BTreeMap::new());

/// `LEONIDA_ONLINE_NO_SEAT=0`: a driver is made again and again for any car, as before.
fn models_can_seat_nobody() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_NO_SEAT")
}

/// Somebody who was made for the wheel of a car of `model` goes again: the title did not seat them.
fn note_no_seat(model: u64, now_ms: u64) {
    if model == 0 || !models_can_seat_nobody() {
        return;
    }
    let mut all = SEATS_NOBODY.lock().unwrap_or_else(|e| e.into_inner());
    let one = all.entry(model).or_insert((0, 0));
    one.0 += 1;
    if one.0 >= REFUSES_AFTER {
        one.1 = now_ms + REFUSES_FOR_MS;
        if one.0 == REFUSES_AFTER {
            tracing::info!(target: "leonida_coop::meter", "online: the title seats nobody in cars of the model {model:#x}: they go without a driver, seen at once");
        }
    }
}

/// Somebody sits at the wheel of one.
fn note_seat_taken(model: u64) {
    SEATS_NOBODY.lock().unwrap_or_else(|e| e.into_inner()).remove(&model);
}

/// Whether nobody is to be made for the wheel of a car of `model` now.
fn seats_nobody(model: u64, now_ms: u64) -> bool {
    SEATS_NOBODY.lock().unwrap_or_else(|e| e.into_inner()).get(&model).is_some_and(|one| now_ms < one.1)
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
