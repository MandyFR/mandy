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
// to the title, or out of sight where the title could not take it.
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
    /// Another is there by now, or none, or a wagon of which only the place in the tables is left: not to be touched.
    Gone,
    /// A wagon whose train is not all there: the title could not take it away.
    Loose,
}

/// Whether a vehicle goes on rails, by the title's own kinds.
fn goes_on_rails(rvas: &RvaTable, veh: u64) -> bool {
    rvas.veh_class_byte != 0
        && veh > 0x10000
        && trainer::safe_read::<u8>((veh + rvas.veh_class_byte) as usize).is_some_and(|kind| (12..=14).contains(&kind))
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
    if on_rails && !train_is_whole(base, rvas, parts, veh) {
        return Standing::Loose;
    }
    Standing::Whole
}

/// Whether each wagon of the train that `veh` is of has what the title's removal goes by, from the first to the last.
fn train_is_whole(base: u64, rvas: &RvaTable, parts: PartsOf, veh: u64) -> bool {
    // Without either look-up nothing is known of it.
    let (Some(of), Some(_)) = (parts.train, parts.vehicle) else { return false };
    let neighbour = |wagon: u64, which: u64| -> Option<u64> {
        if !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, wagon) {
            return None;
        }
        let part = Some(of(entity_number(rvas, wagon))).filter(|part| *part > 0x10000)?;
        trainer::safe_read::<u64>((part + which) as usize)
    };
    let end = |from: u64, which: u64| -> Option<u64> {
        let mut at = from;
        for _ in 0..WAGONS_MOST {
            match neighbour(at, which)? {
                0 => return Some(at),
                next => at = next,
            }
        }
        None
    };
    end(veh, WAGON_BEFORE).and_then(|first| end(first, NEXT_WAGON)).is_some()
}

/// The vehicles the title was asked for lately, with their numbers: for a title whose mark cannot be read.
static ASKED_AWAY: Mutex<Vec<(u64, u32, u64)>> = Mutex::new(Vec::new());
const ASKED_FOR_MS: u64 = 10_000;

fn asked_lately(veh: u64, number: u32, now_ms: u64) -> bool {
    let mut asked = ASKED_AWAY.lock().unwrap_or_else(|e| e.into_inner());
    asked.retain(|a| now_ms.saturating_sub(a.2) < ASKED_FOR_MS);
    asked.iter().any(|a| (a.0, a.1) == (veh, number))
}

/// The one gate before the title is asked to take a vehicle away: whether it may be, right now. True is for one call, made
/// at once: the vehicle counts as asked for from then on. `number`: the title's number of it when it was seen.
fn may_be_taken(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> bool {
    let now_ms = hook_monotonic_ms();
    match standing(base, rvas, veh, number) {
        Standing::Gone | Standing::Going => false,
        Standing::Loose => {
            leave_loose_wagon(base, rvas, veh, number);
            false
        }
        Standing::Whole if asked_lately(veh, number, now_ms) => false,
        Standing::Whole => {
            ASKED_AWAY.lock().unwrap_or_else(|e| e.into_inner()).push((veh, number, now_ms));
            true
        }
    }
}

/// Of `ptrs`, which are to be taken away, those that can be, with the number each has: every character and thing, and the
/// vehicles the gate would let through. Nobody is sent out of the others, and nothing else is done with them.
fn that_can_go(base: u64, rvas: &RvaTable, ptrs: &[u64]) -> Vec<(u64, u32)> {
    let numbered = ptrs.iter().map(|&ptr| (ptr, entity_number(rvas, ptr)));
    numbered
        .filter(|&(ptr, number)| {
            if !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, ptr) {
                return true;
            }
            let is = standing(base, rvas, ptr, number);
            if is == Standing::Loose {
                leave_loose_wagon(base, rvas, ptr, number);
            }
            is == Standing::Whole && !asked_lately(ptr, number, hook_monotonic_ms())
        })
        .collect()
}

/// The wagons left where they are, so that each is put out of sight, and in the log, once.
static LOOSE: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// A wagon the title could not take away stays, out of sight and with nothing to run into.
fn leave_loose_wagon(base: u64, rvas: &RvaTable, veh: u64, number: u32) {
    let mut loose = LOOSE.lock().unwrap_or_else(|e| e.into_inner());
    if loose.contains(&(veh, number)) {
        return;
    }
    loose.retain(|l| entity_number(rvas, l.0) == l.1);
    loose.push((veh, number));
    drop(loose);
    let kind = trainer::safe_read::<u8>((veh + rvas.veh_class_byte) as usize).unwrap_or(0);
    tracing::warn!("online: a wagon stays, out of sight: its train is not all there (kind {kind}, {veh:#x}, number {number:#x})");
    if read_current_vehicle(base, rvas) != Some(veh) && has_a_body(rvas, veh) {
        set_in_sight(base, rvas, veh, false);
    }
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
        let did = t.did();
        assert!(!did.iter().any(|d| matches!(d, Did::Deleted(_))), "{did:?}");
        let frozen = |veh| did.iter().filter(|d| **d == Did::Froze(veh)).count();
        assert_eq!([alone, train[0]].map(frozen), [1, 1], "once each");
        // Its place in memory is another vehicle's later: that one goes.
        fake_title::remove(alone);
        let car = t.make(Kind::Vehicle, at(10.0));
        assert_eq!(car, alone);
        despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
        assert_eq!(t.deleted(), [car]);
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
