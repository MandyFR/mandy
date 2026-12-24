// Whether the title is done making a thing: included into `hook.rs`. Written for Leonida.
//
// The title has an entity in its tables before the entity has its parts. It is told which state it is to have, and a group
// of tasks brings it there a little later, which is what makes its parts; a character is then put in the world, as the last
// step. Whoever goes through the tables meanwhile finds one that looks like any other: a place, a model, a number.
//
// Asked to take such a one away, the title first has it stay in the state it has. That is none yet. The group finds it
// where it was to be, puts the character in the world, and there goes by the part it is drawn by, which was never made: the
// game ended there, a host's as a guest's, as passers-by were made again on the spot and asked away in the same moment. A
// vehicle left like that is read by others of the title's threads, that look for no more than its place in the table.
//
// So what is still being made is not there for us. That is asked in the one function that goes through the title's tables
// ([`trainer::find_nearby_entities_in_pool`]), for all who use it; and before anything is asked of the title for one that is
// known already, where one that changes from one state to another counts as well ([`is_at_rest`]).

/// How long something is let be as being made. The title takes an update or two. A character that has its state and is never
/// put in the world is one this knows nothing of: it counts as whole after that, as it did before. One without a state never
/// does, however long it is there: it has no parts, and to have it taken away is what ended the game.
const BEING_MADE_MOST_MS: u64 = 10_000;
/// One not looked at for this long is forgotten.
const FORGOTTEN_AFTER_MS: u64 = 2_000;

/// One seen as being made: the entity and its number; how far it was, and since when it is that far; and when it was looked
/// at last.
struct BeingMade {
    one: (u64, u32),
    far: Made,
    since_ms: u64,
    looked_ms: u64,
    told: bool,
}

static BEING_MADE: Mutex<Vec<BeingMade>> = Mutex::new(Vec::new());

/// How far the title is with an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Made {
    /// It has no state, and no parts.
    NoState,
    /// A character that has its state and was never put in the world.
    NotInTheWorld,
    Whole,
}

fn how_far(base: u64, rvas: &RvaTable, entity: u64) -> Made {
    let at = entity as usize;
    let (Some(is), Some(states)) = (updated_entity(at), States::of(at)) else { return Made::Whole };
    let never_put = || {
        let character = trainer::safe_read::<u8>(at + ENTITY_KIND) == Some(3);
        part_that_says(base, rvas, is.id, character)
            .and_then(|part| trainer::safe_read::<u8>(part + IN_THE_WORLD))
            .is_some_and(|marks| marks & DONE == 0)
    };
    match states.has {
        0 => Made::NoState,
        _ if never_put() => Made::NotInTheWorld,
        _ => Made::Whole,
    }
}

/// Whether the title is still making an entity that is in its tables.
pub(crate) fn leonida_is_being_made(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    // (Where the table does not know this title's entities, nobody is.)
    if rvas.leonida_rva("update_entity_now") == 0 {
        return false;
    }
    let made = how_far(base, rvas, entity);
    let one = (entity, entity_number(rvas, entity));
    made != Made::Whole && is_still_made(&mut BEING_MADE.lock().unwrap_or_else(|e| e.into_inner()), one, made, hook_monotonic_ms())
}

/// The same for the application, which has its own ways to take things away: no, before the engine knows the title.
pub fn leonida_is_being_made_here(entity: usize) -> bool {
    leonida_attached().is_some_and(|(base, rvas)| leonida_is_being_made(base, &rvas, entity as u64))
}

fn is_still_made(all: &mut Vec<BeingMade>, one: (u64, u32), far: Made, now_ms: u64) -> bool {
    all.retain(|a| now_ms.saturating_sub(a.looked_ms) < FORGOTTEN_AFTER_MS);
    let Some(a) = all.iter_mut().find(|a| a.one == one) else {
        all.push(BeingMade { one, far, since_ms: now_ms, looked_ms: now_ms, told: false });
        return true;
    };
    a.looked_ms = now_ms;
    if a.far != far {
        // One that waited long for its state has it at last: it is not in the world for that.
        (a.far, a.since_ms, a.told) = (far, now_ms, false);
    }
    let long = now_ms.saturating_sub(a.since_ms) >= BEING_MADE_MOST_MS;
    if long && !a.told {
        a.told = true;
        let what = match far {
            Made::NoState => "has no state of the title's: it is left where it is",
            _ => "was never put in the world by the title: it counts as whole",
        };
        tracing::warn!("online: after {BEING_MADE_MOST_MS} ms number {:#x} {what}", one.1);
    }
    far == Made::NoState || !long
}

/// Whether the title may be asked something of an entity that is there: it is made, and not on its way from one state to
/// another right now.
fn is_at_rest(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    rvas.leonida_rva("update_entity_now") == 0
        || !leonida_is_being_made(base, rvas, entity) && updated_entity(entity as usize).is_none_or(|e| e.has_its_state)
}

/// What is asked of the title for one that may be its own is kept for whoever looks at a game that ended
/// (`leonida_loader::last_steps`): what, the entity's number, and the states it has and is to have.
fn keep_what_was_asked(rvas: &RvaTable, what: &str, entity: u64) {
    let States { has, asked } = States::of(entity as usize).unwrap_or(States { has: 0, asked: 0 });
    let ours = if made_here(rvas, entity) { "the session's" } else { "the title's" };
    leonida_loader::last_steps::said(format_args!("online: {what}: {ours} {:#x}, state {has} of {asked}", entity_number(rvas, entity)));
}

#[cfg(test)]
mod leonida_whole_tests {
    use super::fake_title::{self, BASE, Did, Kind, Title, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    fn fresh() -> (Title, u64) {
        let t = title();
        nobody_waits();
        BEING_MADE.lock().unwrap().clear();
        ASKED.lock().unwrap().clear();
        OUT_OF_SIGHT.lock().unwrap().clear();
        let me = t.player(HERE);
        (t, me)
    }

    /// (The tests' title fails where the real one ends the game: it takes nobody away that has no state.)
    #[test]
    fn a_passer_by_the_title_is_making_is_not_asked_away() {
        let (t, me) = fresh();
        let [made, new, car] = [(Kind::Ped, 20.0), (Kind::Ped, 25.0), (Kind::Vehicle, 40.0)].map(|(kind, m)| t.make(kind, at(m)));
        let look = |tick| take_own_streets_away(BASE, &t.table, tick, me, 0, 0, HERE, &[me], 0);
        fake_title::has_state(new, 0, 12);
        fake_title::has_state(car, 0, 20);
        look(0);
        assert_eq!(t.did(), [Did::Deleted(made)]);
        // The next update both are whole: one by one the title takes them.
        fake_title::has_state(new, 12, 12);
        fake_title::has_state(car, 20, 20);
        look(8);
        assert_eq!(t.deleted(), [car, new]);
    }

    /// Whoever asks reads the two states the same way: the loops, what is followed, the tables, what is asked away.
    #[test]
    fn a_new_vehicle_is_new_for_all_who_look() {
        let (t, _) = fresh();
        let car = t.make(Kind::Vehicle, at(10.0));
        let seen = |has, asked| {
            fake_title::has_state(car, has, asked);
            BEING_MADE.lock().unwrap().clear();
            let states = States::of(car as usize).unwrap();
            assert_eq!((states.has, states.asked), (has, asked));
            (is_made_whole(car as usize, None), leonida_is_being_made(BASE, &t.table, car), is_at_rest(BASE, &t.table, car))
        };
        assert_eq!(seen(0, 20), (false, true, false), "new");
        assert_eq!(seen(20, 20), (true, false, true), "there");
        // (On the way out of its last state, not new: the other way round it would be the new one.)
        assert_eq!(seen(20, 0), (false, false, false), "there, and asked for none");
    }

    #[test]
    fn what_is_being_made_is_not_found_in_the_titles_tables() {
        let (t, _) = fresh();
        let [ped, car] = [Kind::Ped, Kind::Vehicle].map(|kind| t.make(kind, at(10.0)));
        let found = |entity| {
            [t.table.ped_pool, t.table.vehicle_pool].into_iter().any(|pool| {
                trainer::find_nearby_entities_in_pool(BASE, &t.table, pool, HERE, 50.0, &[], 99).iter().any(|f| f.1 == entity)
            })
        };
        for one in [ped, car] {
            // (Has, is to have): none yet; asked away in that moment; there; on its way to another, as one that was there long.
            let seen = [(0, 12), (0, 0), (12, 12), (12, 3)].map(|(has, asked)| {
                fake_title::has_state(one, has, asked);
                (found(one), is_at_rest(BASE, &t.table, one))
            });
            assert_eq!(seen, [(false, false), (false, false), (true, true), (true, false)]);
        }
        // A character with its state that is not in the world yet.
        fake_title::has_state(ped, 12, 12);
        for (marks, there) in [(0, false), (BEGUN, false), (BEGUN | DONE, true)] {
            fake_title::set_in_the_world(ped, marks);
            assert_eq!((found(ped), is_at_rest(BASE, &t.table, ped)), (there, there), "{marks}");
        }
    }

    /// One that is known already: a friend's old car, a driver that was refused, somebody of the menu's.
    #[test]
    fn what_is_known_waits_until_it_is_whole_whoever_asks() {
        let (t, me) = fresh();
        let [car, menus] = [40.0, 60.0].map(|m| t.make(Kind::Vehicle, at(m)));
        let [driver, stands, called] = [40.0, 10.0, 15.0].map(|m| t.make(Kind::Ped, at(m)));
        t.sit(driver, car, 0);
        let all = [car, driver, stands, menus, called];
        all.iter().for_each(|one| fake_title::has_state(*one, 0, 12));
        despawn_any_entities(BASE, &t.table, &all[..3], me, 0, &[]);
        assert!(destroy_vehicle_safe(BASE, &t.table, menus) && destroy_ped_deferred_safe(BASE, &t.table, called), "they go, later");
        detach_ped_from_vehicle(BASE, &t.table, driver);
        put_out_of_sight(BASE, &t.table, stands);
        assert!(!ped_can_be_seated(BASE, &t.table, called, menus));
        take_who_waited(BASE, &t.table);
        assert_eq!((t.did(), fake_title::is_there_for_all(stands)), (vec![], [true; 2]));
        all.iter().for_each(|one| fake_title::has_state(*one, 12, 12));
        assert!(ped_can_be_seated(BASE, &t.table, called, menus));
        take_who_waited(BASE, &t.table);
        let mut gone = t.deleted();
        gone.sort_unstable();
        let mut whole = all.to_vec();
        whole.sort_unstable();
        assert_eq!(gone, whole);
        assert!(!ANY_WAITS.load(Ordering::SeqCst));
    }

    /// Things a mission or the menu made, and the vehicles the menu's effects throw: they went past the gate.
    #[test]
    fn things_and_the_menus_vehicles_wait_as_well() {
        let (t, _) = fresh();
        ASKED_OUT.lock().unwrap().clear();
        let [thing, thrown, old, replaced, new] = [Kind::Object, Kind::Object, Kind::Vehicle, Kind::Vehicle, Kind::Vehicle]
            .map(|kind| t.make(kind, at(20.0)));
        [thing, thrown, old, replaced].iter().for_each(|one| fake_title::has_state(*one, 0, 12));
        assert!(!destroy_spooner_entity_by_kind_safe(BASE, &t.table, thing, 3));
        take_away(BASE, &t.table, thrown);
        *CHAOS_VEH_RING.lock().unwrap() = Default::default();
        let spec = |replace_old_veh| ChaosVehSpec {
            pos: at(20.0),
            right: [1.0, 0.0, 0.0],
            fwd: [0.0, 1.0, 0.0],
            paint_rgb: [0; 3],
            paint_preset: 0,
            replace_old_veh,
            is_police_swap: false,
        };
        apply_chaos_spawned_vehicle(BASE, &t.table, old, spec(0));
        apply_chaos_spawned_vehicle(BASE, &t.table, new, spec(replaced));
        take_who_waited(BASE, &t.table);
        assert_eq!(t.deleted(), [], "nothing that has no state goes");
        [thing, thrown, old, replaced].iter().for_each(|one| fake_title::has_state(*one, 12, 12));
        take_who_waited(BASE, &t.table);
        let mut gone = t.deleted();
        gone.sort_unstable();
        let mut whole = vec![thing, replaced];
        whole.sort_unstable();
        assert_eq!(gone, whole);
        // (The one in the air is asked for by its own look at each update.)
        take_away(BASE, &t.table, thrown);
        assert_eq!(t.deleted(), [thrown]);
        nobody_waits();
    }

    #[test]
    fn who_is_never_put_in_the_world_counts_as_whole_in_the_end() {
        let (mut all, never) = (Vec::new(), Made::NotInTheWorld);
        let made: Vec<bool> = (0..1_200u64).map(|i| is_still_made(&mut all, (0x5_0000, 7), never, 1_000 + 10 * i)).collect();
        assert_eq!(made.iter().filter(|m| **m).count(), 1_000);
        assert!(!made[1_199]);
        // Another at its address, and the same one after a while with nobody looking: from the beginning.
        assert!(is_still_made(&mut all, (0x5_0000, 8), never, 13_000) && is_still_made(&mut all, (0x5_0000, 7), never, 20_000));
        assert_eq!(all.len(), 1);
        // One that had no state for long, and has it at last, is not in the world for that.
        let mut all = Vec::new();
        assert!((0..2_000u64).all(|i| is_still_made(&mut all, (0x5_0000, 7), Made::NoState, 10 * i)));
        let made = (0..2_000u64).take_while(|i| is_still_made(&mut all, (0x5_0000, 7), never, 20_000 + 10 * i)).count();
        assert_eq!(made, 1_000);
    }

    /// However long it is there: the title would put it in the world without its parts. Its states are (0, 0) as well once
    /// somebody else has asked it away.
    #[test]
    fn what_has_no_state_is_never_taken_away() {
        let (t, me) = fresh();
        for (kind, asked) in [(Kind::Ped, 0), (Kind::Ped, 12), (Kind::Vehicle, 0), (Kind::Vehicle, 20)] {
            let one = t.make(kind, at(10.0));
            fake_title::has_state(one, 0, asked);
            assert!(leonida_is_being_made(BASE, &t.table, one));
            // Seen for much longer than anything takes.
            BEING_MADE.lock().unwrap().iter_mut().for_each(|a| a.since_ms = 0);
            assert!(leonida_is_being_made(BASE, &t.table, one) && !is_at_rest(BASE, &t.table, one), "{kind:?}, asked for {asked}");
            despawn_any_entities(BASE, &t.table, &[one], me, 0, &[]);
            let _ = destroy_vehicle_safe(BASE, &t.table, one);
            let _ = destroy_ped_deferred_safe(BASE, &t.table, one);
            (0..80).for_each(|tick| take_own_streets_away(BASE, &t.table, 8 * tick, me, 0, 0, HERE, &[me], 0));
            assert!(t.did().is_empty() && t.live(one));
            fake_title::remove(one);
        }
        nobody_waits();
    }
}
