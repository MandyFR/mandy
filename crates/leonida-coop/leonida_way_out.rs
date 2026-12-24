// Who is taken out of a vehicle, and when: included into `hook.rs`. Written for Leonida.
//
// The title takes a character out of the vehicle they sit in by a call that marks a part of theirs without a look whether
// it is there, and goes on with a way out that has begun by the vehicle it began at, there or not. A character that is not
// whole yet - a driver just made, seated before the title was done with them - has not that part, and the game ended as
// their car was taken away. `leonida_seats.rs` looks for it before somebody is seated; this does before they get out.
//
// So nobody is taken out who cannot be ([`can_be_taken_out`], for every place that does it), and what somebody like that sits
// in is left alone, they with it, until the title is done with them: it is asked for again at the updates after.

/// In the part of a character with their seat: how far their way out is (-1: they are on none), and the vehicle it is out of,
/// as the title names one: its place in the table and how often that place was given.
const WAY_OUT: u64 = 0x910;
const WAY_OUT_OF: u64 = 0x928;
const NO_WAY_OUT: i32 = -1;
/// What of a mark in the title's tables says how often the place was given.
const GIVEN: u32 = 0x07FE_0000;

/// The way out that has begun for a character, by the part with their seat.
fn way_out_of(seat: u64) -> Option<u32> {
    let step = trainer::safe_read::<i32>((seat + WAY_OUT) as usize)?;
    (step != NO_WAY_OUT).then(|| trainer::safe_read::<u32>((seat + WAY_OUT_OF) as usize)).flatten()
}

/// How the title names a vehicle that is in its table.
fn name_of_vehicle(base: u64, rvas: &RvaTable, veh: u64) -> Option<u32> {
    let pool = trainer::safe_read::<u64>((base + rvas.vehicle_pool) as usize).filter(|pool| *pool > 0x10000)?;
    let first = trainer::safe_read::<u64>((pool + rvas.pool_storage) as usize)?;
    let each = u64::from(trainer::safe_read::<u32>((pool + rvas.pool_elem_size) as usize)?).max(1);
    let marks = trainer::safe_read::<u64>((pool + rvas.pool_flags) as usize).filter(|marks| *marks > 0x10000)?;
    let place = veh.checked_sub(first)? / each;
    let mark = trainer::safe_read::<u32>((marks + 4 * place) as usize)?;
    Some(mark & GIVEN | u32::try_from(place).ok()?)
}

/// The part of a character with the vehicle they are in; `None` for who has none, and so is in none.
///
/// It is looked up by their number. The title's call that the engine asked it of (`0x1b61240`) does the same first, and
/// makes the part for who has none: each passer-by who was looked at got one, and to make it the title goes by another of
/// theirs (`0x4e59150`) without a look at whether it is there. One of the host's street had it no more, after the host had
/// died and was put back in the world, and the game ended as it was read how fast they go.
fn seat_part_of(base: u64, rvas: &RvaTable, ped: u64) -> Option<u64> {
    let number = entity_number(rvas, ped);
    if rvas.fn_get_ped_flags_comp == 0 || number == 0 {
        return None;
    }
    // SAFETY: the title's own look-up by number, that only reads its tables and answers 0 for none.
    let part: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_ped_flags_comp) as usize) };
    Some(part(number)).filter(|part| *part > 0x10000)
}

/// Whether the title can give a character a part they have not: it goes by this one of theirs then, without a look.
fn can_be_given_parts(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    rvas.fn_get_ped_player_comp == 0 || {
        // SAFETY: as above.
        let part: extern "system" fn(u32) -> u64 =
            unsafe { std::mem::transmute((base + rvas.fn_get_ped_player_comp) as usize) };
        part(entity_number(rvas, ped)) > 0x10000
    }
}

/// Whether the title can take this character out of the vehicle they are in, right now. No for one who is in none: it would
/// do nothing.
fn can_be_taken_out(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    if !trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped) || !ped_is_complete(base, rvas, ped) {
        return false;
    }
    let Some(veh) = read_ped_vehicle_ptr(base, rvas, ped) else { return false };
    if !is_at_rest(base, rvas, ped) || !is_at_rest(base, rvas, veh) {
        return false;
    }
    let on_the_way = seat_part_of(base, rvas, ped).and_then(way_out_of);
    trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh)
        && on_the_way.is_none_or(|of| name_of_vehicle(base, rvas, veh) == Some(of))
}

/// Whether somebody sits in this vehicle and nothing is on its way with them: neither are they being made, nor do they get
/// out of it, or into it.
fn sits_still(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> bool {
    read_ped_vehicle_ptr(base, rvas, ped) == Some(veh)
        && can_be_taken_out(base, rvas, ped)
        && seat_part_of(base, rvas, ped).and_then(way_out_of).is_none()
}

/// What is to be taken away and waits for the title, with its number: since when, when it is asked for next, whether it was
/// put off again at the last look, and whether the log has said that it takes long.
#[derive(Clone, Copy, Debug)]
struct WaitsToGo {
    ptr: u64,
    number: u32,
    since_ms: u64,
    next_ms: u64,
    again: bool,
    told: bool,
}

static WAITS: Mutex<Vec<WaitsToGo>> = Mutex::new(Vec::new());
static ANY_WAITS: AtomicBool = AtomicBool::new(false);
static NO_ROOM_SAID: AtomicBool = AtomicBool::new(false);
/// It is asked for again at each update for this long: less than what was asked away is remembered as going
/// (`leonida_remembered.rs`), for it is not to be taken for another player's vehicle meanwhile. After that one of this
/// game's own streets stays as it is. One that was made for the session has nobody else to take it away, on a host or once
/// the session is over: it is asked for now and then, for as long as it is there.
const ASKED_AGAIN_MS: u64 = GOING_FOR_MS - 2_000;
const ASKED_NOW_AND_THEN_MS: u64 = 1_000;
const WAITS_MOST: usize = 128;

fn waits() -> std::sync::MutexGuard<'static, Vec<WaitsToGo>> {
    WAITS.lock().unwrap_or_else(|e| e.into_inner())
}

/// This one is not taken away now, but at an update after this.
fn is_taken_later(ptr: u64, number: u32) {
    let mut all = waits();
    if let Some(w) = all.iter_mut().find(|w| (w.ptr, w.number) == (ptr, number)) {
        w.again = true;
    } else if all.len() < WAITS_MOST {
        let now_ms = hook_monotonic_ms();
        all.push(WaitsToGo { ptr, number, since_ms: now_ms, next_ms: now_ms, again: true, told: false });
    } else {
        // (Once, for as long as there is no room.)
        if !NO_ROOM_SAID.swap(true, Ordering::AcqRel) {
            tracing::warn!("online: number {number:#x} is left where it is, as are more after it: {WAITS_MOST} wait for the title already");
        }
        return;
    }
    ANY_WAITS.store(true, Ordering::Release);
}

/// At each update: those that wait are asked for again.
fn take_who_waited(base: u64, rvas: &RvaTable) {
    if ANY_WAITS.load(Ordering::Acquire) {
        take_who_waited_by(base, rvas, hook_monotonic_ms());
    }
}

fn take_who_waited_by(base: u64, rvas: &RvaTable, now_ms: u64) {
    let mut asked = Vec::new();
    let me = read_local_ped(base, rvas).unwrap_or(0);
    let in_it = read_current_vehicle(base, rvas).or_else(|| read_ped_vehicle_ptr(base, rvas, me));
    let is_thing = |ptr| trainer::is_entity_live_in_pool(base, rvas, rvas.object_pool, ptr);
    waits().retain_mut(|w| {
        // (One a player has got into since is theirs.)
        let there = still_stands(base, rvas, w.ptr, w.number) || is_thing(w.ptr) && entity_number(rvas, w.ptr) == w.number;
        if !there || crate::coop::is_veh_ptr_claimed_by_any_peer(w.ptr) {
            return false;
        }
        // (So is one of this world this player has got into, and one that others see them drive. In another that was made for
        // the session they only ride: it goes once they are out.)
        if in_it == Some(w.ptr) {
            w.since_ms = now_ms;
            let drives = crate::coop::is_active() && read_ped_seat_index_in_veh(base, rvas, w.ptr, me) == 0;
            return made_here(rvas, w.ptr) && !drives;
        }
        if now_ms.saturating_sub(w.since_ms) >= ASKED_AGAIN_MS {
            let ours = made_here(rvas, w.ptr);
            if !std::mem::replace(&mut w.told, true) {
                let then = if ours { "it is asked away now and then" } else { "it is left where it is" };
                tracing::warn!("online: the title was never done with who sits in {:#x}: {then}", w.ptr);
            }
            if !ours {
                return false;
            }
            if now_ms >= w.next_ms {
                w.next_ms = now_ms + ASKED_NOW_AND_THEN_MS;
            } else {
                return true;
            }
        }
        w.again = false;
        asked.push(w.ptr);
        true
    });
    if !asked.is_empty() {
        let mine = read_current_vehicle(base, rvas).unwrap_or(0);
        let (things, rest): (Vec<u64>, Vec<u64>) = asked.iter().partition(|ptr| is_thing(**ptr));
        despawn_any_entities(base, rvas, &rest, me, mine, &[]);
        things.into_iter().for_each(|thing| take_object_away(base, rvas, thing));
        // (Who was not put off again was asked of the title just now, or is not to go.)
        waits().retain(|w| w.again || !asked.contains(&w.ptr));
    }
    let left = waits().len();
    ANY_WAITS.store(left != 0, Ordering::Release);
    if left < WAITS_MOST {
        NO_ROOM_SAID.store(false, Ordering::Release);
    }
}

#[cfg(test)]
fn nobody_waits() {
    waits().clear();
    ANY_WAITS.store(false, Ordering::Release);
}

#[cfg(test)]
mod leonida_way_out_tests {
    use super::fake_title::{self, BASE, Did, Kind, Title, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    /// The player, a car 30 m ahead of them and who drives it.
    fn street() -> (Title, u64, u64, u64) {
        let t = title();
        nobody_waits();
        let (me, car) = (t.player(HERE), t.make(Kind::Vehicle, at(30.0)));
        let driver = t.make(Kind::Ped, at(30.0));
        t.sit(driver, car, 0);
        (t, me, car, driver)
    }

    /// (The tests' title fails where the real one ends the game.)
    #[test]
    fn a_car_whose_driver_is_still_being_made_waits_for_them() {
        let (t, me, car, driver) = street();
        fake_title::take_seating_part(driver);
        for goes in [vec![car], vec![car, driver], vec![driver]] {
            despawn_any_entities(BASE, &t.table, &goes, me, 0, &[]);
            take_who_waited(BASE, &t.table);
            assert_eq!(t.did(), [], "{goes:?}: nothing is asked of the title");
        }
        fake_title::give_seating_part(driver);
        take_who_waited(BASE, &t.table);
        assert_eq!(t.did(), [Did::Out(driver), Did::Deleted(car), Did::Deleted(driver)]);
        assert!(!ANY_WAITS.load(Ordering::SeqCst) && waits().is_empty());
        // The place of either may be another's by now: that one stays.
        let another = t.make(Kind::Vehicle, at(30.0));
        assert_eq!(another, car);
        take_who_waited(BASE, &t.table);
        assert!(t.did().is_empty() && t.live(another));
    }

    #[test]
    fn a_car_somebody_gets_out_of_waits_until_they_are() {
        let (t, me, car, driver) = street();
        fake_title::begins_to_get_out(driver, Some(car));
        despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
        assert_eq!(t.did(), []);
        // The next time they stand beside it.
        fake_title::is_out(driver);
        take_who_waited(BASE, &t.table);
        assert_eq!(t.did(), [Did::Deleted(car)]);
        assert!(t.live(driver));
    }

    /// As long at 30 updates a second as at 144; and nothing it was not put off for is asked again meanwhile.
    #[test]
    fn who_is_never_whole_is_left_where_they_are_in_the_end() {
        for every_ms in [7, 33] {
            let (t, me, car, driver) = street();
            fake_title::take_seating_part(driver);
            despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
            let began = waits()[0].since_ms;
            let waited = (0..5_000u64).map(|i| i * every_ms).take_while(|ms| {
                take_who_waited_by(BASE, &t.table, began + ms);
                ANY_WAITS.load(Ordering::SeqCst)
            });
            let waited = waited.last().unwrap();
            assert!((7_900..8_000).contains(&waited) && waited < GOING_FOR_MS, "{waited} ms");
            assert!(t.did().is_empty() && t.live(car) && waits().is_empty());
        }
    }

    /// Nobody else takes away what was made for the session: a host's streets are not emptied, nor are any after it.
    #[test]
    fn what_the_session_made_is_asked_away_until_it_goes() {
        let (t, me, car, driver) = street();
        note_made(&t.table, car);
        fake_title::take_seating_part(driver);
        despawn_any_entities(BASE, &t.table, &[car], me, 0, &[]);
        let began = waits()[0].since_ms;
        for ms in (0..60_000).step_by(16) {
            take_who_waited_by(BASE, &t.table, began + ms);
        }
        assert!(t.did().is_empty() && ANY_WAITS.load(Ordering::SeqCst) && leonida_needs_tick());
        fake_title::give_seating_part(driver);
        // Within a second.
        let gone = (0..200u64).position(|i| {
            take_who_waited_by(BASE, &t.table, began + 60_000 + 16 * i);
            !t.live(car)
        });
        assert!(gone.is_some_and(|i| i <= 64), "{gone:?}");
        assert!(waits().is_empty() && !ANY_WAITS.load(Ordering::SeqCst));
    }

    /// The host goes with the player in one of their cars, or at its door: it is not taken from under them, and goes once they
    /// are out, whether a session is on or not. One of this world is theirs.
    #[test]
    fn a_car_of_the_sessions_goes_once_the_player_is_out_of_it() {
        for at_the_door in [false, true] {
            let (t, me, car, driver) = street();
            fake_title::remove(driver);
            let own = t.make(Kind::Vehicle, at(60.0));
            note_made(&t.table, car);
            let mut now_ms = hook_monotonic_ms();
            let mut looks = |for_ms: u64| {
                for _ in 0..for_ms / 16 {
                    now_ms += 16;
                    take_who_waited_by(BASE, &t.table, now_ms);
                }
            };
            t.sit(me, car, 1);
            // (At the door the title names the car in the character's seat alone: they are sent out of it at once.)
            despawn_any_entities(BASE, &t.table, &[car], me, if at_the_door { 0 } else { car }, &[]);
            assert_eq!(t.did(), if at_the_door { vec![Did::Out(me)] } else { vec![] });
            if !at_the_door {
                looks(60_000);
                assert_eq!((t.did(), fake_title::sits_in(me)), (vec![], Some(car)), "for as long as they ride");
                fake_title::is_out(me);
            }
            looks(32);
            assert_eq!(t.did(), [Did::Deleted(car)], "at the door: {at_the_door}");
            assert!(waits().is_empty() && !ANY_WAITS.load(Ordering::SeqCst));
            // One of their own world they sit in.
            t.sit(me, own, 1);
            despawn_any_entities(BASE, &t.table, &[own], me, own, &[]);
            fake_title::is_out(me);
            looks(20_000);
            assert!(t.did().is_empty() && t.live(own));
        }
    }

    #[test]
    fn no_more_wait_than_there_is_room_for() {
        let (_t, _, car, _) = street();
        (0..200).for_each(|i| is_taken_later(car, 1_000_000 + i));
        assert_eq!(waits().len(), WAITS_MOST);
        nobody_waits();
    }

    /// The F4 menu's own way to take somebody away.
    #[test]
    fn who_is_still_being_made_is_not_taken_away_out_of_their_seat() {
        let (t, _, car, driver) = street();
        fake_title::take_seating_part(driver);
        assert!(destroy_ped_deferred_safe(BASE, &t.table, driver));
        assert_eq!((t.did(), fake_title::sits_in(driver)), (vec![], Some(car)));
        fake_title::give_seating_part(driver);
        take_who_waited(BASE, &t.table);
        assert_eq!(t.did(), [Did::Out(driver), Did::Deleted(driver)]);
        assert!(t.live(car));
    }

    /// Every place that takes somebody out goes through this one call.
    #[test]
    fn nobody_is_taken_out_who_cannot_be() {
        let (t, _, car, driver) = street();
        let stands = t.make(Kind::Ped, at(5.0));
        detach_ped_from_vehicle(BASE, &t.table, stands);
        fake_title::take_seating_part(driver);
        detach_ped_from_vehicle(BASE, &t.table, driver);
        fake_title::give_seating_part(driver);
        // On their way out of a vehicle that is not there any more, or not the one they are said to be in.
        fake_title::begins_to_get_out(driver, None);
        detach_ped_from_vehicle(BASE, &t.table, driver);
        assert_eq!(t.did(), []);
        // On their way out of the one they are in: it is ended at once, as the engine wants of its own player.
        fake_title::begins_to_get_out(driver, Some(car));
        detach_ped_from_vehicle(BASE, &t.table, driver);
        assert_eq!(t.did(), [Did::Out(driver)]);
        assert_eq!(read_ped_vehicle_ptr(BASE, &t.table, driver), None);
    }

    /// The engine's own pass over a guest's streets.
    #[test]
    fn a_guests_streets_are_emptied_around_a_driver_who_is_not_whole() {
        let (t, me, car, driver) = street();
        let (other, whole) = (t.make(Kind::Vehicle, at(40.0)), t.make(Kind::Ped, at(40.0)));
        t.sit(whole, other, 0);
        fake_title::take_seating_part(driver);
        for tick in (0..80).step_by(8) {
            take_own_streets_away(BASE, &t.table, tick, me, 0, 0, HERE, &[me], 0);
            take_who_waited(BASE, &t.table);
        }
        assert!(t.live(car) && t.live(driver) && !t.live(other) && !t.live(whole), "{:?}", t.did());
        fake_title::give_seating_part(driver);
        take_who_waited(BASE, &t.table);
        assert!(!t.live(car) && !t.live(driver));
    }

    /// To seat somebody, or have them cry out, the title makes them a part, by another of theirs that it does not look for:
    /// it is asked for nobody who has lost that one.
    #[test]
    fn the_title_makes_a_part_for_nobody_who_comes_apart() {
        static MADE: AtomicU32 = AtomicU32::new(0);
        extern "system" fn makes_one(_ped: u64) -> u64 {
            MADE.fetch_add(1, Ordering::SeqCst);
            0
        }
        extern "system" fn nothing(_: u64) {}
        let mut t = title();
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_ped_seat_warp_comp = of(makes_one as *const ());
        t.table.fn_warp_ped_into_vehicle = of(nothing as *const ());
        t.table.fn_get_ped_pain_comp = of(makes_one as *const ());
        t.table.fn_pain_params_init = of(nothing as *const ());
        t.table.fn_play_pain_direct = of(nothing as *const ());
        let [ped, car] = [Kind::Ped, Kind::Vehicle].map(|kind| t.make(kind, [100.0, 100.0, 20.0]));
        let asks = |what: &dyn Fn()| {
            MADE.store(0, Ordering::SeqCst);
            what();
            MADE.load(Ordering::SeqCst)
        };
        let seats = || _ = warp_any_ped_into_vehicle(BASE, &t.table, ped, car, 0);
        let cries = || _ = play_ped_pain_real(BASE, &t.table, ped, 4);
        assert_eq!((asks(&seats), asks(&cries)), (1, 1), "one who is whole");
        fake_title::take_parts(ped);
        assert_eq!((asks(&seats), asks(&cries)), (0, 0));
    }

    /// `LEONIDA_TITLE_EXE`: the title's own program, which is only read. Its call that makes the part looks it up first, by
    /// the very look-up that is asked here.
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_looks_the_part_up_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        let at = table.fn_get_ped_seat_warp_comp;
        let code = place_hook_tests::bytes_in_file::<0x16>(&file, at).expect("the call");
        assert_eq!(code[0x11], 0xE8);
        let way = i32::from_le_bytes(code[0x12..].try_into().unwrap());
        assert_eq!((at + 0x16).wrapping_add_signed(i64::from(way)), table.fn_get_ped_flags_comp);
    }
}
