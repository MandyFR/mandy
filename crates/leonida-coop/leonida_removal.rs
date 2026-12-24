// Taking a vehicle away: what is looked at before the title is asked, included into `hook.rs`. Written for Leonida.
//
// The title takes a vehicle away some updates after it was asked. Meanwhile the vehicle still has its place in the title's
// tables, its number and its position, and parts of it are gone already. And of a train the title takes all at once:
// whichever wagon it is asked for, it goes from the engine to the last one, by a part that each wagon has, and does not
// look whether that part is there. A tram of a guest's own, whose streets were the host's, was asked away a wagon at a
// time: the first had the whole tram taken away, and one of the rest, asked for at a later look, had that part no more.
//
// So there is one gate ([`may_be_taken`]) before the title's call, for whoever wants a vehicle gone: it is still the one
// that was seen, it is all there, nobody asked for it yet, and if it is a wagon so is its train. What does not pass is left
// to the title, or out of sight where the title could not take it. A wagon that is of no train at all, which is what
// another player's train is here, goes by the call the title itself makes for each wagon, once it has found them.
//
// The trains and trams of a guest's own game are not asked away at all, and a host does not send its own as traffic: they
// go on rails and by a timetable, each game's its own, and another game can only make single wagons of them.

/// The part of an entity by its number, 0 where it has none. They only read the title's tables.
type PartOf = extern "system" fn(u32) -> u64;

const VEHICLE_PART_START: PrologueKey<34> = PrologueKey::new("vehicle_component_of", 0xc1cf_edfd_a2f0_ce1e);
const TRAIN_PART_START: PrologueKey<34> = PrologueKey::new("train_component_of", 0xc82f_3f05_88f5_c3f7);

/// In a vehicle's part: the lowest bit of this is set when the title is asked to take the vehicle away, by whomever, and
/// the title then does nothing for whoever asks again.
const IS_GOING: u64 = 0x6A4;
/// In the part a wagon has: the next wagon and the one before.
const NEXT_WAGON: u64 = 0x20;
const WAGON_BEFORE: u64 = 0x28;
/// More wagons than any train has.
const WAGONS_MOST: usize = 64;

/// The title's look-ups of those two parts; none where this title has other code there than the table says.
#[derive(Clone, Copy, Default)]
struct PartsOf {
    vehicle: Option<PartOf>,
    train: Option<PartOf>,
}

impl PartsOf {
    #[cfg(not(test))]
    fn of(base: u64, rvas: &RvaTable) -> Self {
        static FOUND: std::sync::OnceLock<PartsOf> = std::sync::OnceLock::new();
        *FOUND.get_or_init(|| {
            let find = |key: &PrologueKey<34>| {
                let at = (base + Some(rvas.leonida_rva(key.name)).filter(|rva| *rva != 0)?) as usize;
                if !trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| key.matches(&code)) {
                    tracing::warn!("online: {}: other code there; trains are never asked away", key.name);
                    return None;
                }
                // SAFETY: the title's own look-up, its first bytes just compared.
                Some(unsafe { std::mem::transmute::<usize, PartOf>(at) })
            };
            Self { vehicle: find(&VEHICLE_PART_START), train: find(&TRAIN_PART_START) }
        })
    }

    /// Those of the tests' own title, whose code has no key.
    #[cfg(test)]
    fn of(base: u64, rvas: &RvaTable) -> Self {
        let find = |key: &PrologueKey<34>| {
            let rva = Some(rvas.leonida_rva(key.name)).filter(|rva| *rva != 0)?;
            // SAFETY: a function of the tests.
            Some(unsafe { std::mem::transmute::<usize, PartOf>((base + rva) as usize) })
        };
        Self { vehicle: find(&VEHICLE_PART_START), train: find(&TRAIN_PART_START) }
    }
}

/// How a vehicle is, for who wants it gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    /// All of it is there: the title may be asked.
    Whole,
    /// The title was asked for it already.
    Going,
    /// The title is not done making it, or has it change from one state to another (`leonida_whole.rs`): a little later.
    Making,
    /// Another is there by now, or none, or a wagon of which only the place in the tables is left: not to be touched.
    Gone,
    /// A wagon whose train is not all there: the title could not take it away.
    Loose,
    /// A wagon that is of no train: the title's removal of a vehicle would look for one ([`take_lone_wagon`]).
    Alone,
}

/// The title's kind of a vehicle.
fn vehicle_kind(rvas: &RvaTable, veh: u64) -> Option<u8> {
    let known = rvas.veh_class_byte != 0 && veh > 0x10000;
    known.then(|| trainer::safe_read::<u8>((veh + rvas.veh_class_byte) as usize)).flatten()
}

/// Whether a vehicle goes on rails.
fn goes_on_rails(rvas: &RvaTable, veh: u64) -> bool {
    vehicle_kind(rvas, veh).is_some_and(|kind| (12..=14).contains(&kind))
}

/// How vehicle `veh` is, which had the number `number` when it was seen.
fn standing(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> Standing {
    if number == 0
        || entity_number(rvas, veh) != number
        || !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh)
    {
        return Standing::Gone;
    }
    let (parts, on_rails) = (PartsOf::of(base, rvas), goes_on_rails(rvas, veh));
    match parts.vehicle.map(|part_of| part_of(number)) {
        Some(part) if part > 0x10000 => {
            if trainer::safe_read::<u32>((part + IS_GOING) as usize).is_none_or(|marks| marks & 1 != 0) {
                return Standing::Going;
            }
        }
        Some(_) if on_rails => return Standing::Gone,
        // (The title looks for null there itself, and takes such a vehicle away like another.)
        _ => {}
    }
    if !is_at_rest(base, rvas, veh) {
        return Standing::Making;
    }
    if on_rails && !train_is_whole(base, rvas, parts, veh) {
        let of_no_train = parts.vehicle.is_some() && parts.train.is_some_and(|part_of| part_of(number) <= 0x10000);
        return if of_no_train { Standing::Alone } else { Standing::Loose };
    }
    Standing::Whole
}

/// Whether each wagon of the train that `veh` is of has what the title's removal goes by, from the first to the last.
fn train_is_whole(base: u64, rvas: &RvaTable, parts: PartsOf, veh: u64) -> bool {
    wagons_of(base, rvas, parts, veh).is_some()
}

/// The wagons of the train that `veh` is of, from the first to the last, if each has what the title goes by.
fn wagons_of(base: u64, rvas: &RvaTable, parts: PartsOf, veh: u64) -> Option<Vec<u64>> {
    // Without either look-up nothing is known of it.
    parts.vehicle?;
    let first = *wagons_along(base, rvas, parts, veh, WAGON_BEFORE)?.last()?;
    wagons_along(base, rvas, parts, first, NEXT_WAGON)
}

/// `veh` and the wagons from it on, one way, if each has what the title goes by.
fn wagons_along(base: u64, rvas: &RvaTable, parts: PartsOf, veh: u64, which: u64) -> Option<Vec<u64>> {
    let of = parts.train?;
    let neighbour = |wagon: u64| -> Option<u64> {
        if !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, wagon) {
            return None;
        }
        let part = Some(of(entity_number(rvas, wagon))).filter(|part| *part > 0x10000)?;
        trainer::safe_read::<u64>((part + which) as usize)
    };
    let mut all = vec![veh];
    for _ in 0..WAGONS_MOST {
        match neighbour(*all.last()?)? {
            0 => return Some(all),
            next => all.push(next),
        }
    }
    None
}

/// Whether the title can have an entity seen or unseen, right now. With a wagon it goes on to the one before it, up to the
/// first, by the part each has, and does not look whether that is there: a wagon still being made, one half gone, or one
/// made for the train another player is in has none, and the game ended there.
fn sight_can_change(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, entity)
        || !goes_on_rails(rvas, entity)
        || wagons_along(base, rvas, PartsOf::of(base, rvas), entity, WAGON_BEFORE).is_some()
}

/// The vehicles the title was asked for, with their numbers, for as long as they stand there: of one whose mark cannot be
/// read the title queues every request, so a second one is never made.
static ASKED_AWAY: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

fn asked_already(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> bool {
    let mut asked = ASKED_AWAY.lock().unwrap_or_else(|e| e.into_inner());
    asked.retain(|a| {
        entity_number(rvas, a.0) == a.1 && trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, a.0)
    });
    asked.contains(&(veh, number))
}

/// The one gate before the title is asked to take a vehicle away: whether it may be, right now. True is for one call, made
/// at once: the vehicle counts as asked for from then on. `number`: the title's number of it when it was seen.
fn may_be_taken(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> bool {
    match standing(base, rvas, veh, number) {
        Standing::Gone | Standing::Going | Standing::Making => false,
        Standing::Loose => {
            leave_loose_wagon(base, rvas, veh, number);
            false
        }
        Standing::Whole | Standing::Alone if asked_already(base, rvas, veh, number) => false,
        Standing::Alone => {
            ASKED_AWAY.lock().unwrap_or_else(|e| e.into_inner()).push((veh, number));
            take_lone_wagon(base, rvas, veh);
            false
        }
        Standing::Whole => {
            ASKED_AWAY.lock().unwrap_or_else(|e| e.into_inner()).push((veh, number));
            true
        }
    }
}

/// Has the title take away a wagon that is of no train. Its removal of a train asks this of each wagon, and nothing in it
/// looks for a train: it marks the vehicle and puts it with those that go.
fn take_lone_wagon(base: u64, rvas: &RvaTable, veh: u64) {
    if rvas.fn_destroy_entity == 0 || read_current_vehicle(base, rvas) == Some(veh) {
        return;
    }
    tracing::info!("online: a wagon of no train goes");
    // SAFETY: the title's own call, on its thread, for a vehicle just found whole but for a train.
    let destroy: extern "system" fn(u64, u8) =
        unsafe { std::mem::transmute((base + rvas.fn_destroy_entity) as usize) };
    destroy(veh, 0);
}

/// Whether a character may be taken away, or a thing: still the one that was seen, and of a character that the title is
/// not taking it away already. The title follows a part of a character there that is gone by then.
fn can_go_as(base: u64, rvas: &RvaTable, ptr: u64, number: u32) -> bool {
    entity_number(rvas, ptr) == number
        && is_at_rest(base, rvas, ptr)
        && !(trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ptr)
            && is_ped_destroying_or_missing_ecs_comp(base, rvas, ptr))
}

/// Of `ptrs`, which are to be taken away, those that can be, each once, with the number it has: the vehicles the gate would
/// let through, and the characters and things. Nobody is sent out of the others, and nothing else is done with them.
fn that_can_go(base: u64, rvas: &RvaTable, ptrs: &[u64]) -> Vec<(u64, u32)> {
    let mut goes: Vec<(u64, u32)> = Vec::with_capacity(ptrs.len());
    for &ptr in ptrs {
        let number = entity_number(rvas, ptr);
        // (What the title is still making is asked for again later, `leonida_way_out.rs`.)
        if still_stands(base, rvas, ptr, number) && !is_at_rest(base, rvas, ptr) {
            is_taken_later(ptr, number);
            continue;
        }
        let can = if trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, ptr) {
            let is = standing(base, rvas, ptr, number);
            if is == Standing::Loose {
                leave_loose_wagon(base, rvas, ptr, number);
            }
            matches!(is, Standing::Whole | Standing::Alone) && !asked_already(base, rvas, ptr, number)
        } else {
            can_go_as(base, rvas, ptr, number)
        };
        if can && !goes.contains(&(ptr, number)) {
            goes.push((ptr, number));
        }
    }
    goes
}

/// A thing of the host's mission in a guest's game is known by its address, and the title gives that to another once the
/// thing is gone: it is the thing's only while it has the thing's number too.
impl GuestMissionObjectSlot {
    fn takes(&mut self, rvas: &RvaTable, entity: u64, made_here: bool) {
        (self.ent_ptr, self.number, self.owned_by_guest) = (entity, entity_number(rvas, entity), made_here);
    }

    fn has_its_own(&self, base: u64, rvas: &RvaTable) -> bool {
        base > 0x10000
            && self.ent_ptr > 0x10000
            && trainer::is_entity_live_in_pool(base, rvas, rvas.object_pool, self.ent_ptr)
            && entity_number(rvas, self.ent_ptr) == self.number
    }
}

/// The wagons left where they are, so that each is put out of sight, and in the log, once.
static LOOSE: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// A wagon the title could not take away stays, out of sight and with nothing to run into.
fn leave_loose_wagon(base: u64, rvas: &RvaTable, veh: u64, number: u32) {
    let mut loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
    // (One that cannot be out of sight now stays as it is, all of it, and is looked at again the next time it is to go.)
    if loose.contains(&(veh, number))
        || read_current_vehicle(base, rvas) == Some(veh)
        || !has_a_body(rvas, veh)
        || !can_go_out_of_sight(base, rvas, veh)
    {
        return;
    }
    loose.retain(|l| entity_number(rvas, l.0) == l.1);
    loose.push((veh, number));
    drop(loose);
    let kind = vehicle_kind(rvas, veh).unwrap_or(0);
    tracing::warn!("online: a wagon stays, out of sight: its train is not all there (kind {kind}, {veh:#x}, number {number:#x})");
    // One of this game's own is seen again with the rest of its streets.
    if !made_here(rvas, veh) {
        OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).push((veh, number));
    }
    set_in_sight(base, rvas, veh, false);
}

#[cfg(test)]
mod leonida_removal_tests {
    use super::fake_title::{self, BASE, Did, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    fn fresh() -> fake_title::Title {
        let t = title();
        ASKED.lock().unwrap().clear();
        OUT_OF_SIGHT.lock().unwrap().clear();
        t
    }

    fn numbered(t: &fake_title::Title, veh: u64) -> (u64, u32) {
        (veh, entity_number(&t.table, veh))
    }

    /// A tram of eight wagons and a title that takes what it is asked for away a few updates later. (The tests' title fails
    /// where the real one does.)
    #[test]
    fn a_tram_is_asked_for_once_and_whole() {
        let t = fresh();
        let me = t.player(HERE);
        t.takes_its_time(true);
        let tram = t.train(13, 8, |i| at(12.0 + 3.0 * i as f32));
        // By the first six of them, and by all at the next looks.
        despawn_any_entities(BASE, &t.table, &tram[..6], me, 0, &[]);
        let mut asked = t.deleted();
        asked.sort_unstable();
        let mut all = tram.clone();
        all.sort_unstable();
        assert_eq!(asked, all, "the first one takes all of them along");
        for _ in 0..3 {
            despawn_any_entities(BASE, &t.table, &tram, me, 0, &[]);
            assert_eq!(t.did(), [], "nothing more is done with any of them");
        }
        assert!(tram.iter().all(|w| standing(BASE, &t.table, *w, entity_number(&t.table, *w)) == Standing::Going));
        // Parts of it go first, and the rest is still in the title's tables.
        tram.iter().for_each(|w| fake_title::take_parts(*w));
        despawn_any_entities(BASE, &t.table, &tram, me, 0, &[]);
        assert_eq!(t.did(), []);
        assert!(!destroy_vehicle_safe(BASE, &t.table, tram[3]));
    }

    #[test]
    fn a_guests_own_tram_goes_on_and_the_cars_around_it_go() {
        let t = fresh();
        let me = t.player(HERE);
        t.takes_its_time(true);
        let tram = t.train(14, 8, |i| at(12.0 + 3.0 * i as f32));
        let car = t.make(Kind::Vehicle, at(-20.0));
        for tick in (0..400).step_by(8) {
            take_own_streets_away(BASE, &t.table, tick, me, 0, 0, HERE, &[me], 0);
        }
        let did = t.did();
        assert_eq!(did.iter().filter(|d| matches!(d, Did::Deleted(_))).collect::<Vec<_>>(), [&Did::Deleted(car)]);
        assert!(tram.iter().all(|w| t.live(*w) && !did.contains(&Did::Froze(*w))), "{did:?}");
    }

    #[test]
    fn a_wagon_whose_train_is_not_all_there_stays_out_of_sight() {
        let t = fresh();
        let me = t.player(HERE);
        // One the session made by itself, with no train's part; and one of a train whose last wagon has lost its own.
        let alone = t.make(Kind::Vehicle, at(10.0));
        fake_title::set_rails(alone, 12);
        let train = t.train(12, 3, |i| at(30.0 + 3.0 * i as f32));
        fake_title::take_train_part(train[2]);
        for _ in 0..3 {
            despawn_any_entities(BASE, &t.table, &[alone, train[0]], me, 0, &[]);
        }
        // (The one by itself goes, by the title's call for a wagon; it was never out of sight, with a place lost for good.)
        let did = t.did();
        assert_eq!(did.iter().filter(|d| matches!(d, Did::Deleted(_))).collect::<Vec<_>>(), [&Did::Deleted(alone)]);
        let frozen = |veh| did.iter().filter(|d| **d == Did::Froze(veh)).count();
        assert_eq!([alone, train[0]].map(frozen), [0, 1], "once");
        // Its place in memory is another vehicle's later: that one goes.
        let car = t.make(Kind::Vehicle, at(10.0));
        assert_eq!(car, alone);
        despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
        assert_eq!(t.deleted(), [car]);
    }

    /// One the title cannot have out of sight, for the wagon before it has no part of a train, is not half hidden: seen,
    /// held where it is and with nothing to run into. It is once that can be, and is seen again with the streets.
    #[test]
    fn a_wagon_that_cannot_be_unseen_is_left_whole_until_it_can() {
        let t = fresh();
        let me = t.player(HERE);
        let train = t.train(12, 3, |i| at(30.0 + 3.0 * i as f32));
        fake_title::take_train_part(train[0]);
        for _ in 0..3 {
            despawn_any_entities(BASE, &t.table, &[train[2]], me, 0, &[]);
            assert_eq!((fake_title::is_there_for_all(train[2]), t.did()), ([true; 2], vec![]));
        }
        assert!(LOOSE.lock().unwrap().is_empty());
        // Another wagon lacks it now: the one before is whole, the train is not.
        fake_title::give_train_part(train[0]);
        fake_title::take_train_part(train[2]);
        despawn_any_entities(BASE, &t.table, &[train[1]], me, 0, &[]);
        assert_eq!(fake_title::is_there_for_all(train[1]), [false; 2]);
        show_own_streets(BASE, &t.table);
        assert_eq!(fake_title::is_there_for_all(train[1]), [true; 2]);
        LOOSE.lock().unwrap().clear();
    }

    #[test]
    fn what_was_seen_is_what_is_asked_for() {
        let t = fresh();
        let car = numbered(&t, t.make(Kind::Vehicle, at(10.0)));
        assert_eq!(standing(BASE, &t.table, car.0, car.1), Standing::Whole);
        assert!(may_be_taken(BASE, &t.table, car.0, car.1));
        assert!(!may_be_taken(BASE, &t.table, car.0, car.1), "once");
        // Another has the address by now, or nobody.
        fake_title::renumber(car.0);
        assert!(!may_be_taken(BASE, &t.table, car.0, car.1));
        fake_title::remove(car.0);
        for (veh, number) in [car, numbered(&t, car.0), (0, 0), (0x5_0000, 7), (car.0 + 8, car.1)] {
            assert_eq!(standing(BASE, &t.table, veh, number), Standing::Gone, "{veh:#x}");
            assert!(!may_be_taken(BASE, &t.table, veh, number));
        }
    }

    /// The title is taking a car away by itself, with somebody in it: they are not sent out of it either.
    #[test]
    fn a_car_on_its_way_out_is_not_touched() {
        let t = fresh();
        let me = t.player(HERE);
        let [going, torn, whole] = [10.0, 20.0, 30.0].map(|m| t.make(Kind::Vehicle, at(m)));
        let driver = t.make(Kind::Ped, at(10.0));
        t.sit(driver, going, 0);
        fake_title::mark_going(going);
        fake_title::set_rails(torn, 13);
        fake_title::take_parts(torn);
        despawn_any_entities(BASE, &t.table, &[going, torn, whole], me, 0, &[]);
        assert_eq!(t.did(), [Did::Deleted(whole)]);
        assert!(!destroy_vehicle_safe(BASE, &t.table, going) && !destroy_vehicle_safe(BASE, &t.table, torn));
        assert_eq!(t.did(), []);
    }

    /// A friend leaves: their character is on its way out already, with a part of it gone or not, and each player's vehicle
    /// is named twice. The title is asked for each thing once, and for nobody it has begun with.
    #[test]
    fn a_character_on_their_way_out_is_not_asked_for_again() {
        let t = fresh();
        let me = t.player(HERE);
        let [going, torn, whole, sits] = [10.0, 20.0, 30.0, 40.0].map(|m| t.make(Kind::Ped, at(m)));
        let car = t.make(Kind::Vehicle, at(40.0));
        t.sit(sits, car, 1);
        fake_title::mark_going(going);
        fake_title::take_parts(torn);
        despawn_any_entities(BASE, &t.table, &[going, torn, whole, car, sits, car, whole], me, 0, &[]);
        assert_eq!(t.did(), [Did::Out(sits), Did::Deleted(whole), Did::Deleted(car), Did::Deleted(sits)]);
        // Somebody the title is taking away sits in a car that is to go: they are not sent out of it.
        let car = t.make(Kind::Vehicle, at(40.0));
        t.sit(going, car, 1);
        despawn_any_entities(BASE, &t.table, &[car, going], me, 0, &[]);
        assert_eq!(t.did(), [Did::Deleted(car)]);
        // A passenger the title takes along with the car: looked at again, right before their turn.
        let car = t.make(Kind::Vehicle, at(50.0));
        let along = t.make(Kind::Ped, at(50.0));
        t.takes_along(along);
        despawn_any_entities(BASE, &t.table, &[car, along], me, 0, &[]);
        assert_eq!(t.did(), [Did::Deleted(car)]);
    }

    /// Named twice in one list, and the title does not mark who it keeps for now.
    #[test]
    fn what_is_named_twice_is_asked_for_once() {
        let t = fresh();
        let me = t.player(HERE);
        let (somebody, thing) = (t.make(Kind::Ped, at(10.0)), t.make(Kind::Vehicle, at(20.0)));
        t.keeps_all(true);
        despawn_any_entities(BASE, &t.table, &[somebody, thing, somebody, thing, somebody], me, 0, &[]);
        assert_eq!(t.did(), [Did::Deleted(somebody), Did::Deleted(thing)]);
    }

    /// The host's mission is over, and the title has given the address of one of its things to a thing of the guest's own.
    #[test]
    fn a_missions_thing_is_known_by_its_number() {
        let t = fresh();
        let [things, own] = [10.0, 20.0].map(|m| t.make(Kind::Object, at(m)));
        let slot = |net_id| GuestMissionObjectSlot {
            net_id,
            model_hash64: 1,
            number: 0,
            ent_ptr: 0,
            str_tok: 0,
            last_flags: 0,
            last_seen_tick: 0,
            pending_spawn_tick: 0,
            pre_existing: Vec::new(),
            spawn_attempts: 0,
            owned_by_guest: false,
        };
        let mut both = vec![slot(1), slot(2)];
        both[0].takes(&t.table, things, true);
        both[1].takes(&t.table, own, true);
        fake_title::renumber(own);
        assert!(both[0].has_its_own(BASE, &t.table) && !both[1].has_its_own(BASE, &t.table));
        *COOP_GUEST_MISSION_OBJECTS.lock().unwrap() = both;
        clear_guest_mission_objects(BASE, &t.table);
        assert_eq!(t.did(), [Did::Deleted(things)]);
        assert!(t.live(own) && COOP_GUEST_MISSION_OBJECTS.lock().unwrap().is_empty());
    }

    /// A vehicle without the part that has the mark is asked for as before, and once: the title could be asked twice.
    #[test]
    fn a_car_whose_mark_cannot_be_read_is_asked_for_once() {
        let t = fresh();
        let me = t.player(HERE);
        let car = t.make(Kind::Vehicle, at(10.0));
        fake_title::take_parts(car);
        t.keeps_all(true);
        for _ in 0..3 {
            despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
        }
        assert_eq!(t.deleted(), [car]);
    }

    /// Where the look-ups are not what the table says: cars go as before, each once, and no wagon is asked for.
    #[test]
    fn without_the_titles_look_ups_no_train_is_asked_away() {
        let mut t = fresh();
        let me = t.player(HERE);
        let train = t.train(12, 2, |i| at(30.0 + 3.0 * i as f32));
        let car = t.make(Kind::Vehicle, at(10.0));
        t.table.leonida_set_rva("vehicle_component_of", 0);
        t.table.leonida_set_rva("train_component_of", 0);
        t.keeps_all(true);
        for _ in 0..3 {
            despawn_any_entities(BASE, &t.table, &[train[0], car, train[1]], me, 0, &[]);
        }
        assert_eq!(t.deleted(), [car]);
    }

    /// The functions in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_look_ups_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        for key in [&VEHICLE_PART_START, &TRAIN_PART_START] {
            let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(key.name));
            assert!(code.is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
        assert_eq!(table.veh_class_byte, 0xFA);
    }
}
