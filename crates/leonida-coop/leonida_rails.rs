// The guest's own trains and trams while their streets are the host's: included into `hook.rs`. Written for Leonida.
//
// They are each game's own, and go on by their timetable (`leonida_removal.rs`). But the host has none of them at that
// place, and one that went through a car of the host's street harmed it in the guest's game alone, or pushed it off. So
// they are not seen meanwhile, and run into nothing, with who rides in them. They are not held: what goes on rails is put
// where its timetable has it, and nothing else moves it. The train the player is in, or stands on, stays as it is, all of
// it. One that is out of the way already comes back only if they sit in it: it runs into nobody, so nobody stands on it, and
// it goes through whoever is on the rails.

/// This near the side of a wagon, and this high over its floor, the player counts as on it, in metres.
const ON_A_WAGON_M: f32 = 1.5;
const OVER_A_WAGON_M: f32 = 3.0;
/// The same from the middle of one whose size is not known.
const NEAR_A_WAGON_M: f32 = 8.0;

/// The wagons and riders not seen now, with the title's number of each.
static TRAINS_UNSEEN: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

fn trains_unseen() -> std::sync::MutexGuard<'static, Vec<(u64, u32)>> {
    TRAINS_UNSEEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_OWN_TRAINS=1` leaves them in sight.
fn own_trains_stay() -> bool {
    static STAY: OnceLock<bool> = OnceLock::new();
    *STAY.get_or_init(|| switched("LEONIDA_ONLINE_OWN_TRAINS", "1"))
}

/// Who rides in them is looked for this often, and whenever another wagon goes out of sight.
const RIDERS_EVERY_MS: u64 = 1_000;

/// Seen and in the way, or neither; it goes on by itself all the same. False: nothing was changed, for the title is still
/// making it or done with it ([`can_go_out_of_sight`]), or has no handle left to have it unseen by.
fn set_there(base: u64, rvas: &RvaTable, entity: u64, there: bool) -> bool {
    if !can_go_out_of_sight(base, rvas, entity) || get_entity_script_handle(base, rvas, entity).is_none() {
        return false;
    }
    apply_entity_collision_native(base, rvas, entity, there);
    apply_entity_visible_native(base, rvas, entity, there);
    true
}

fn is_on_wagon(rvas: &RvaTable, wagon: u64, player: [f32; 3]) -> bool {
    let Some((right, ahead, up, at)) = trainer::read_entity_basis_and_pos(wagon, rvas) else { return false };
    let (low, high) = read_entity_model_bounds(wagon);
    if high[1] - low[1] < 2.0 {
        return near(at, player, NEAR_A_WAGON_M);
    }
    let way: [f32; 3] = std::array::from_fn(|i| player[i] - at[i]);
    let along = |axis: [f32; 3]| (0..3).map(|i| way[i] * axis[i]).sum::<f32>();
    let side = |i: usize, v: f32| v >= low[i] - ON_A_WAGON_M && v <= high[i] + ON_A_WAGON_M;
    let height = along(up);
    side(0, along(right)) && side(1, along(ahead)) && height >= low[2] - 1.0 && height <= high[2] + OVER_A_WAGON_M
}

/// Now and then, while the streets are the host's. `mine`: the vehicle the player is in.
fn hide_own_trains(base: u64, rvas: &RvaTable, player: [f32; 3], mine: u64) {
    if own_trains_stay() || rvas.veh_class_byte == 0 {
        return;
    }
    let all = trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, player, 20_000.0, &[], usize::MAX);
    // (What stands for a train another player is in is the session's.)
    let wagons: Vec<u64> =
        all.into_iter().map(|a| a.1).filter(|w| goes_on_rails(rvas, *w) && !made_here(rvas, *w)).collect();
    let known = |entity: u64| (entity, entity_number(rvas, entity));
    let mut unseen = trains_unseen();
    let mut theirs: Vec<u64> = Vec::new();
    for wagon in wagons.iter().filter(|w| **w == mine || is_on_wagon(rvas, **w, player)) {
        let train = wagons_of(base, rvas, PartsOf::of(base, rvas), *wagon).unwrap_or_else(|| vec![*wagon]);
        if train.contains(&mine) || !train.iter().any(|w| unseen.contains(&known(*w))) {
            theirs.extend(train);
        }
    }
    let mut comes = Vec::new();
    unseen.retain(|u| {
        let there = still_stands(base, rvas, u.0, u.1);
        // (One the title is done with, or still at, is looked at again the next time.)
        let whole = || can_go_out_of_sight(base, rvas, u.0);
        if there && (theirs.contains(&u.0) || rides_in(base, rvas, u.0).is_some_and(|w| theirs.contains(&w))) && whole() {
            comes.push(u.0);
            return false;
        }
        there
    });
    let mut another = false;
    for wagon in wagons.into_iter().filter(|w| !theirs.contains(w)) {
        let is = known(wagon);
        if !unseen.contains(&is) && set_there(base, rvas, wagon, false) {
            unseen.push(is);
            another = true;
        }
    }
    static RIDERS_MS: AtomicU64 = AtomicU64::new(0);
    let now_ms = hook_monotonic_ms();
    let due = another || now_ms.saturating_sub(RIDERS_MS.load(Ordering::Relaxed)) >= RIDERS_EVERY_MS;
    if due && !unseen.is_empty() {
        RIDERS_MS.store(now_ms, Ordering::Relaxed);
        let around = trainer::find_nearby_entities_in_pool(base, rvas, rvas.ped_pool, player, 20_000.0, &[], usize::MAX);
        for rider in around.into_iter().map(|a| a.1) {
            let rides = rides_in(base, rvas, rider).is_some_and(|w| unseen.iter().any(|u| u.0 == w));
            if rides
                && !made_here(rvas, rider)
                && !unseen.contains(&known(rider))
                && set_there(base, rvas, rider, false)
            {
                unseen.push(known(rider));
            }
        }
    }
    drop(unseen);
    for one in comes {
        set_there(base, rvas, one, true);
    }
}

fn rides_in(base: u64, rvas: &RvaTable, entity: u64) -> Option<u64> {
    if !trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, entity) {
        return None;
    }
    read_ped_vehicle_ptr(base, rvas, entity)
}

/// The streets are the guest's own again, or the session is over.
fn show_own_trains(base: u64, rvas: &RvaTable) {
    let unseen = std::mem::take(&mut *trains_unseen());
    let still: Vec<_> = unseen
        .into_iter()
        .filter(|(one, number)| still_stands(base, rvas, *one, *number) && !set_there(base, rvas, *one, true))
        .collect();
    stays_unseen(!still.is_empty());
    trains_unseen().extend(still);
}

/// Something could not be shown again yet: the title was at it, or a wagon before it was not whole.
static SHOWN_LATER: AtomicBool = AtomicBool::new(false);

fn stays_unseen(some: bool) {
    SHOWN_LATER.fetch_or(some, Ordering::AcqRel);
}

/// At each update, in a session or after it: what could not be shown again is, as soon as it can be. Not while the streets
/// are the host's once more: it is out of sight for them then.
fn show_who_is_left(base: u64, rvas: &RvaTable) {
    if SHOWN_LATER.load(Ordering::Acquire) && !crate::coop::leonida_streets_are_the_hosts() {
        SHOWN_LATER.store(false, Ordering::Release);
        show_own_trains(base, rvas);
        show_what_was_hidden(base, rvas);
    }
}

#[cfg(test)]
mod leonida_rails_tests {
    use super::fake_title::{self, BASE, Did, Kind, is_there_for_all, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    fn look(t: &fake_title::Title, me: u64, at: [f32; 3], mine: u64, tick: u64) {
        take_own_streets_away(BASE, &t.table, tick, me, mine, 0, at, &[me], 0);
    }

    /// A tram of the guest's own that goes through the host's street, with somebody in it.
    #[test]
    fn a_guests_own_tram_is_not_seen_and_runs_into_nothing_while_the_streets_are_the_hosts() {
        let t = title();
        trains_unseen().clear();
        let me = t.player(HERE);
        let tram = t.train(13, 4, |i| at(40.0 + 10.0 * i as f32));
        let rider = t.make(Kind::Ped, at(50.0));
        t.sit(rider, tram[1], 1);
        look(&t, me, HERE, 0, 0);
        for one in tram.iter().chain([&rider]) {
            assert_eq!(is_there_for_all(*one), [false; 2]);
        }
        let did = t.did();
        assert!(!did.iter().any(|d| matches!(d, Did::Froze(_) | Did::Deleted(_) | Did::Out(_))), "it goes on: {did:?}");
        // It goes through the player, who is on the rails: it does not appear on them.
        look(&t, me, at(60.0), 0, 8);
        assert!(tram.iter().chain([&rider]).all(|one| is_there_for_all(*one) == [false; 2]));
        // They sit in it: all of it is there for them.
        t.sit(me, tram[3], 0);
        look(&t, me, at(400.0), tram[3], 24);
        assert!(tram.iter().all(|one| is_there_for_all(*one) == [true; 2]));
        look(&t, me, HERE, 0, 32);
        // The streets are the guest's own again.
        show_own_streets(BASE, &t.table);
        assert!(tram.iter().chain([&rider]).all(|one| is_there_for_all(*one) == [true; 2]));
        assert!(trains_unseen().is_empty());
    }

    /// The streets become the host's while the player stands on a tram: that one stays, until they are off it.
    #[test]
    fn the_tram_the_player_stands_on_stays_until_they_are_off_it() {
        let t = title();
        trains_unseen().clear();
        let me = t.player(HERE);
        let tram = t.train(13, 4, |i| at(10.0 * i as f32));
        look(&t, me, HERE, 0, 0);
        assert!(tram.iter().all(|one| is_there_for_all(*one) == [true; 2]));
        look(&t, me, at(400.0), 0, 8);
        assert!(tram.iter().all(|one| is_there_for_all(*one) == [false; 2]));
    }

    /// The title has no handle left to have something unseen by: it stays as it is, and is not taken for out of sight.
    #[test]
    fn without_a_handle_nothing_is_half_hidden() {
        let t = title();
        trains_unseen().clear();
        OUT_OF_SIGHT.lock().unwrap().clear();
        let me = t.player(HERE);
        fake_title::take_handles(400);
        let tram = t.train(13, 2, |i| at(40.0 + 10.0 * i as f32));
        let car = t.make(Kind::Vehicle, at(20.0));
        look(&t, me, HERE, 0, 0);
        put_out_of_sight(BASE, &t.table, car);
        assert!(tram.iter().chain([&car]).all(|one| is_there_for_all(*one) == [true; 2]));
        assert!(trains_unseen().is_empty() && OUT_OF_SIGHT.lock().unwrap().is_empty());
        // There is room again.
        fake_title::take_handles(0);
        look(&t, me, HERE, 0, 8);
        assert_eq!(is_there_for_all(tram[0]), [false; 2]);
    }

    /// (The tests' title ends the test where the real one ends the game.)
    #[test]
    fn a_wagon_or_a_rider_that_is_not_whole_is_left_as_it_is() {
        let t = title();
        trains_unseen().clear();
        let me = t.player(HERE);
        let tram = t.train(13, 5, |i| at(40.0 + 10.0 * i as f32));
        let [rider, leaves] = [50.0, 51.0].map(|m| t.make(Kind::Ped, at(m)));
        t.sit(rider, tram[0], 1);
        t.sit(leaves, tram[0], 2);
        // One has no part of a train yet: the title would follow the ones behind it to there. One the title is taking away.
        fake_title::take_train_part(tram[2]);
        fake_title::mark_going(tram[1]);
        fake_title::mark_going(leaves);
        look(&t, me, HERE, 0, 0);
        let seen = |t: &[u64]| t.iter().map(|one| is_there_for_all(*one)).collect::<Vec<_>>();
        assert_eq!(seen(&[tram[0], rider]), [[false; 2]; 2]);
        assert_eq!(seen(&[tram[1], tram[2], tram[3], tram[4], leaves]), [[true; 2]; 5]);
        // The next time the tram is whole, and it goes with who rides in it.
        fake_title::give_train_part(tram[2]);
        look(&t, me, HERE, 0, 8);
        assert_eq!(seen(&tram[2..]), [[false; 2]; 3]);
        // And the way back: what is not whole then stays as it is.
        fake_title::take_train_part(tram[2]);
        fake_title::mark_going(rider);
        show_own_streets(BASE, &t.table);
        assert_eq!(seen(&[tram[0], rider, tram[2], tram[4]]), [[true; 2], [false; 2], [false; 2], [false; 2]]);
        show_who_is_left(BASE, &t.table);
        assert_eq!(seen(&[tram[4]]), [[false; 2]]);
        assert!(leonida_needs_tick(), "the session may be over by now");
        // It is whole again: all of it comes back, in one look, and nothing is left to do.
        fake_title::give_train_part(tram[2]);
        show_who_is_left(BASE, &t.table);
        assert_eq!(seen(&tram[2..]), [[true; 2]; 3]);
        fake_title::remove(rider);
        show_who_is_left(BASE, &t.table);
        assert!(!SHOWN_LATER.load(Ordering::SeqCst) && trains_unseen().is_empty());
        assert!(t.did().iter().all(|d| !matches!(d, Did::Froze(_) | Did::Deleted(_))));
    }

    /// The engine makes one wagon for the train another player is in, unseen until it has its paint, and shows it again and
    /// again: it is of no train, and the title cannot have it unseen.
    #[test]
    fn a_wagon_of_no_train_is_never_asked_out_of_sight() {
        let t = title();
        t.player(HERE);
        let wagon = t.make(Kind::Vehicle, at(30.0));
        fake_title::set_rails(wagon, 12);
        made_unpainted(BASE, &t.table, wagon);
        ensure_warped_vehicle_ready(BASE, &t.table, wagon);
        put_out_of_sight(BASE, &t.table, wagon);
        assert_eq!(is_there_for_all(wagon), [true; 2]);
        fresh_cars().clear();
        OUT_OF_SIGHT.lock().unwrap().clear();
    }

    #[test]
    fn who_has_no_body_is_not_moved_and_what_leads_nowhere_is_not_hidden() {
        let t = title();
        OUT_OF_SIGHT.lock().unwrap().clear();
        t.player(HERE);
        let [somebody, car] = [Kind::Ped, Kind::Vehicle].map(|kind| t.make(kind, at(10.0)));
        for (body, has, hides) in [(0, false, true), (0x7FF0_0000_0000, false, false), (somebody, true, true)] {
            for one in [somebody, car] {
                fake_title::set_instance(one, body);
                assert_eq!(has_a_body(&t.table, one), has, "{body:#x}");
                assert_eq!(can_go_out_of_sight(BASE, &t.table, one), hides, "{body:#x}");
            }
        }
    }

    /// What stands here for the train another player is in is left as it is.
    #[test]
    fn a_wagon_made_for_a_friend_stays_in_sight() {
        let t = title();
        trains_unseen().clear();
        let me = t.player(HERE);
        let wagon = t.make(Kind::Vehicle, at(30.0));
        fake_title::set_rails(wagon, 12);
        note_made(&t.table, wagon);
        look(&t, me, HERE, 0, 0);
        assert_eq!(is_there_for_all(wagon), [true; 2]);
    }
}
