// What a guest sees of the host's streets stays there: included into `hook.rs`, after `leonida_pinned.rs`. Written for Leonida.
//
// The title keeps a street around its own player, and takes away what is far from them, or behind them. It knows nothing of a
// friend who stands two hundred metres on and looks at that very street: what it gives up there vanishes before their eyes, for
// they have what the host has. Of a full street that is some forty cars a minute within two hundred metres of the friend.
//
// The title never takes away an entity of the sort that stays (its judge of that has nothing more to ask then). So what is near
// a guest is of that sort for as long as it is near one, as whom they fight is already (`hold_for_the_guests`), and is what it was
// before once it is not. With a vehicle goes whoever sits in it: the title takes a driver away whatever becomes of their car,
// which would stand there with nobody in it.

/// This near to a guest a vehicle is held, and somebody on foot; and until it is this much farther. (Of people it was 70 m, as
/// far as a guest's game showed any in a full street: it shows them farther than that since `leonida_walkers.rs`.)
const SEEN_FROM_M: [f32; 2] = [200.0, 100.0];
const SEEN_ON: f32 = 1.25;
/// So many of each at the most, the nearest first: the title makes others for those it does not count any more, and has room
/// for some hundreds.
const SEEN_MOST: [usize; 2] = [70, 60];
/// And no farther from the host than this. The title has cars that stand and cars that drive on their wheels there all by
/// itself: in a real street that was written down they stood as high at 400 m from the player as beside them. What it does with
/// the ground beyond is not known, and a car without ground falls. A guest shares the host's street until 235 m from them.
const GROUND_WITHIN_M: [f32; 2] = [250.0, 120.0];
const GROUND_ON: f32 = 1.1;
/// One that goes down faster than this, in metres a second, is the title's again at once: it has no ground.
const NO_GROUND_M_S: f32 = 12.0;
/// The streets are looked through for them this often.
const SEEN_EVERY_MS: u64 = 250;
const SEATS_HELD: i32 = 6;
/// All of it is done on the title's thread, and a look is to take it less than half a millisecond. So nothing is read of the
/// title that the engine knows (`leonida_eye.rs`); no more than so many are held anew at one look, the nearest first; and who sits
/// in a vehicle is asked when it is held, and then at each fourth look.
const SEEN_NEW_AT_ONCE: usize = 16;
const SEATS_IN_TURNS: u32 = 4;

/// One of the host's own: whether it is a vehicle, the entity, and the title's number.
type OneOfTheHosts = (bool, u64, u32);
/// And where it is.
type ThingAt = (OneOfTheHosts, [f32; 3]);

#[derive(Debug, Default)]
struct SeenByGuests {
    ms: u64,
    /// Those that are to be held.
    hold: Vec<OneOfTheHosts>,
    looks: u32,
    /// Who sat in each of the vehicles held when that was asked, by the vehicle's number.
    sits: std::collections::HashMap<u32, Vec<OneOfTheHosts>>,
    /// How high each of those that are near a guest was at the last look, by its number.
    heights: std::collections::HashMap<u32, f32>,
    fell: u32,
    farthest: f32,
    /// How long the looks took, how many there were, and the longest.
    took: (Duration, u32, Duration),
    /// All that were near a guest at that look, held or not: what is not there at the next was taken away before them.
    near: Vec<OneOfTheHosts>,
    said_ms: u64,
    went: [u32; 2],
    most: usize,
}

static SEEN_BY_GUESTS: Mutex<Option<SeenByGuests>> = Mutex::new(None);

/// `LEONIDA_ONLINE_HOLD_SEEN=0`: the host's title takes away what it will, whoever sees it.
fn what_is_seen_is_held() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_HOLD_SEEN")
}

/// What there is around the host and where, as the title's thread read it at this picture.
fn the_hosts_things() -> Vec<ThingAt> {
    let eye = EYE.lock().unwrap_or_else(|e| e.into_inner());
    let kept = eye.iter().flat_map(|eye| &eye.kept);
    kept.map(|(number, k)| ((k.sort != SeenSort::Person, k.entity, *number), k.at)).collect()
}

/// Of `all`, who and what is to be held for the guests at `guests`, for they see it and the host is not too far from it, `seen`
/// being how it was until now, `passed_ms` ago; and all that is near one of them.
fn seen_by(
    base: u64,
    rvas: &RvaTable,
    host: [f32; 3],
    (guests, all): (&[[f32; 3]], &[ThingAt]),
    seen: &mut SeenByGuests,
    passed_ms: u64,
) -> (Vec<OneOfTheHosts>, Vec<OneOfTheHosts>) {
    let heights = std::mem::take(&mut seen.heights);
    let had: std::collections::HashSet<OneOfTheHosts> = seen.hold.iter().copied().collect();
    let falls_m = NO_GROUND_M_S * passed_ms as f32 / 1_000.0;
    let mut near_one: Vec<(f32, OneOfTheHosts)> = Vec::new();
    for &(one, at) in all {
        let away = guests.iter().map(|g| on_the_map(*g, at)).fold(f32::INFINITY, f32::min);
        let (i, held) = (usize::from(!one.0), had.contains(&one));
        let on = |farther: f32| if held { farther } else { 1.0 };
        let from_host = on_the_map(at, host);
        let is_near = away < SEEN_FROM_M[i] * on(SEEN_ON) && from_host < GROUND_WITHIN_M[i] * on(GROUND_ON);
        if !is_near || near(at, host, HELD_FROM_M) {
            continue;
        }
        let falls = heights.get(&one.2).is_some_and(|was| was - at[2] > falls_m);
        seen.fell += u32::from(held && falls);
        seen.heights.insert(one.2, at[2]);
        if !falls {
            seen.farthest = seen.farthest.max(from_host);
            near_one.push((away, one));
        }
    }
    near_one.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.2.cmp(&b.1.2)));
    seen.looks = seen.looks.wrapping_add(1);
    let mut was_sat = std::mem::take(&mut seen.sits);
    let (mut hold, mut new) = (Vec::new(), 0);
    for (i, most) in SEEN_MOST.into_iter().enumerate() {
        // (What stays by itself, a mission's or a player's, takes nobody's place.)
        let stays = |one: &OneOfTheHosts| !had.contains(one) && u32::from(read_entity_pop_type(one.1, rvas)) >= VEH_POP_TYPE_PERMANENT;
        // (Nor what the title took away since it was read. That is asked of those alone that are to be held.)
        let is_to_be = |one: &OneOfTheHosts| usize::from(!one.0) == i && is_in_its_table(base, rvas, *one) && !stays(one);
        for (_, one) in near_one.iter().filter(|(_, one)| is_to_be(one)).take(most) {
            if !had.contains(one) {
                new += 1;
                if new > SEEN_NEW_AT_ONCE {
                    continue;
                }
            }
            hold.push(*one);
            if !one.0 {
                continue;
            }
            let sat = was_sat.remove(&one.2).filter(|_| one.2 % SEATS_IN_TURNS != seen.looks % SEATS_IN_TURNS);
            let sits = sat.unwrap_or_else(|| who_sits_in(base, rvas, *one));
            hold.extend(&sits);
            seen.sits.insert(one.2, sits);
        }
    }
    hold.sort_unstable();
    hold.dedup();
    (hold, near_one.into_iter().map(|(_, one)| one).collect())
}

fn who_sits_in(base: u64, rvas: &RvaTable, veh: OneOfTheHosts) -> Vec<OneOfTheHosts> {
    if !vehicle_is_all_there(base, rvas, veh.1, veh.2) {
        return Vec::new();
    }
    let sits = (0..SEATS_HELD).filter_map(|seat| read_veh_seat_ped_safe(base, rvas, veh.1, seat));
    sits.map(|ped| (false, ped, entity_number(rvas, ped))).collect()
}

/// As a host, at each update: those to hold because a guest sees them, and whether that was looked for just now, as it is now
/// and then.
fn held_for_they_are_seen(base: u64, rvas: &RvaTable, host: [f32; 3], now_ms: u64) -> (Vec<OneOfTheHosts>, bool) {
    let mut seen = SEEN_BY_GUESTS.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_default();
    if now_ms.saturating_sub(seen.ms) < SEEN_EVERY_MS && seen.ms != 0 {
        return (seen.hold.clone(), false);
    }
    // (The session is held by another thread: as they were.)
    let Some(guests) = crate::coop::leonida_far_guests() else { return (seen.hold.clone(), false) };
    let guests: Vec<[f32; 3]> = guests.iter().map(|g| g.at).collect();
    let passed_ms = now_ms.saturating_sub(seen.ms);
    let all = if guests.is_empty() { Vec::new() } else { the_hosts_things() };
    let (hold, near_one) = seen_by(base, rvas, host, (&guests, &all), seen, passed_ms);
    note_what_went(base, rvas, seen, &near_one, now_ms);
    if !guests.is_empty() {
        look_for_ground(base, rvas, host, &all, now_ms);
    }
    seen.most = seen.most.max(hold.len());
    (seen.ms, seen.near) = (now_ms.max(1), near_one);
    seen.hold = if what_is_seen_is_held() { hold } else { Vec::new() };
    (seen.hold.clone(), true)
}

/// A look, and the holding by it, took so long.
fn note_a_look_took(took: Duration) {
    if let Some(seen) = SEEN_BY_GUESTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        seen.took = (seen.took.0 + took, seen.took.1 + 1, seen.took.2.max(took));
    }
}

/// Whether the title still has it: it leaves the number and the place of what is gone where they were, until another gets them.
fn is_in_its_table(base: u64, rvas: &RvaTable, one: OneOfTheHosts) -> bool {
    let pool = if one.0 { rvas.vehicle_pool } else { rvas.ped_pool };
    entity_number(rvas, one.1) == one.2 && trainer::is_entity_live_in_pool(base, rvas, pool, one.1)
}

/// What was near a guest at the last look, is not at this (`near_one`), and is not there any more was taken away before their
/// eyes: counted, and said.
fn note_what_went(base: u64, rvas: &RvaTable, seen: &mut SeenByGuests, near_one: &[OneOfTheHosts], now_ms: u64) {
    let is: std::collections::HashSet<&OneOfTheHosts> = near_one.iter().collect();
    for one in seen.near.iter().filter(|one| !is.contains(one)) {
        if !is_in_its_table(base, rvas, *one) {
            seen.went[usize::from(!one.0)] += 1;
        }
    }
    if now_ms.saturating_sub(seen.said_ms) >= 10_000 {
        let [cars, people] = std::mem::take(&mut seen.went);
        let most = std::mem::take(&mut seen.most);
        let (fell, farthest) = (std::mem::take(&mut seen.fell), std::mem::take(&mut seen.farthest));
        let (took, looks, worst) = std::mem::take(&mut seen.took);
        if seen.said_ms != 0 && most + (cars + people) as usize > 0 {
            tracing::info!(
                target: "leonida_coop::meter",
                "online, what the guests see of these streets: {most} held for them at most in the last 10 s{}, up to {farthest:.0} m from the host, {fell} \
                 let go for they fell; the title took {cars} vehicles away within {:.0} m of one of them all the same, and {people} people within {:.0} m; \
                 each of the {looks} looks took {:.2} ms, {:.2} at the worst",
                if what_is_seen_is_held() { "" } else { " if they were (LEONIDA_ONLINE_HOLD_SEEN=0)" },
                SEEN_FROM_M[0],
                SEEN_FROM_M[1],
                took.as_secs_f32() * 1_000.0 / looks.max(1) as f32,
                worst.as_secs_f32() * 1_000.0,
            );
        }
        seen.said_ms = now_ms.max(1);
    }
}

/// The session is over.
fn forget_what_is_seen() {
    *SEEN_BY_GUESTS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod leonida_seen_by_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    extern "system" fn set_kind(ped: u64, kind: u32) {
        fake_title::set_kind(ped, kind);
    }

    /// As the title's thread has read them.
    fn read(all: impl IntoIterator<Item = u64>) -> Vec<ThingAt> {
        all.into_iter().map(|car| ((true, car, fake_title::number(car)), fake_title::place(car))).collect()
    }

    /// Sixty cars with somebody at the wheel drive up and down a street of 240 m, the host stands at its one end, and a guest
    /// near the other. The title goes by its rule: what is farther than 120 m from its player goes, unless it is of the sort that
    /// stays; and a driver goes whatever their car is. How many went before the guest's eyes, how many cars stood there without
    /// their driver, and of what sort all are after the guest left.
    fn a_minute(holds: bool) -> (usize, usize, Vec<u8>) {
        let mut t = title();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.fn_veh_set_pop_type = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        let guest = [HERE[0] + 200.0, HERE[1], HERE[2]];
        let ambient = |one: u64| (fake_title::set_kind(one, 5), fake_title::set_model(one, 11), one).2;
        let mut cars: Vec<(u64, u64, f32)> = (0..60)
            .map(|i| {
                let car = ambient(t.make(Kind::Vehicle, [HERE[0] + 4.0 * i as f32, HERE[1] + (i % 2) as f32 * 4.0, HERE[2]]));
                let driver = ambient(t.make(Kind::Ped, HERE));
                t.sit(driver, car, 0);
                (car, driver, if i % 2 == 0 { 9.0 } else { -9.0 })
            })
            .collect();
        let (mut went, mut empty, mut seen) = (0, 0, SeenByGuests::default());
        for ms in (0..60_000u64).step_by(250) {
            for (car, _, goes) in &mut cars {
                let at = fake_title::place(*car);
                if !(0.0..=240.0).contains(&(at[0] - HERE[0])) {
                    *goes = -*goes;
                }
                fake_title::set_place(*car, [at[0] + *goes * 0.25, at[1], at[2]]);
            }
            cars.iter().filter(|c| t.live(c.1)).for_each(|c| fake_title::set_place(c.1, fake_title::place(c.0)));
            let all = read(cars.iter().map(|c| c.0));
            let guests: &[[f32; 3]] = if ms < 55_000 { &[guest] } else { &[] };
            seen.hold = if holds { seen_by(BASE, &t.table, HERE, (guests, &all), &mut seen, 250).0 } else { Vec::new() };
            hold_these(BASE, &t.table, HERE, &[], &seen.hold);
            // (All of a street is not held at the first look: so many at each.)
            if ms < 1_500 {
                continue;
            }
            // The title's turn.
            cars.retain(|(car, driver, _)| {
                let at = fake_title::place(*car);
                let far = on_the_map(at, HERE) > 120.0;
                let goes = |one: u64| far && !matches!(read_entity_pop_type(one, &t.table), 6 | 7);
                let seen = ms < 55_000 && on_the_map(at, guest) < 150.0;
                if goes(*car) {
                    went += usize::from(seen);
                    fake_title::remove(*driver);
                    fake_title::remove(*car);
                    return false;
                }
                if goes(*driver) {
                    empty += usize::from(seen);
                    fake_title::remove(*driver);
                }
                true
            });
        }
        let sorts = cars.iter().flat_map(|c| [c.0, c.1]).filter(|one| t.live(*one)).map(|one| read_entity_pop_type(one, &t.table)).collect();
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        (went, empty, sorts)
    }

    /// A guest drives two kilometres away from the host at 30 m/s along a street with a car every ten metres, and back. The
    /// title has ground within 320 m of its player: farther, one of the sort that stays falls; any other goes. How many fell,
    /// how many were held at most, how many while the guest was more than 600 m away, and of what sort all are at the end.
    fn a_drive_away_and_back() -> (usize, usize, usize, Vec<u8>) {
        let mut t = title();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.fn_veh_set_pop_type = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        let cars: Vec<u64> = (0..210).map(|i| t.make(Kind::Vehicle, [HERE[0] + 10.0 * i as f32, HERE[1], HERE[2]])).collect();
        cars.iter().for_each(|car| (fake_title::set_kind(*car, 5), fake_title::set_model(*car, 11)).0);
        let all = read(cars.iter().copied());
        let (mut fell, mut most, mut far, mut seen) = (std::collections::BTreeSet::new(), 0, 0, SeenByGuests::default());
        for ms in (0..140_000u64).step_by(250) {
            let s = ms as f32 / 1_000.0;
            let apart = 30.0 * if s < 70.0 { s } else { 140.0 - s };
            seen.hold = seen_by(BASE, &t.table, HERE, (&[[HERE[0] + apart, HERE[1] + 4.0, HERE[2]]], &all), &mut seen, 250).0;
            hold_these(BASE, &t.table, HERE, &[], &seen.hold);
            most = most.max(seen.hold.len());
            far = far.max(if apart > 600.0 { seen.hold.len() } else { 0 });
            for car in &cars {
                let at = fake_title::place(*car);
                if on_the_map(at, HERE) > 320.0 && read_entity_pop_type(*car, &t.table) == 6 {
                    fell.insert(*car);
                }
            }
        }
        hold_these(BASE, &t.table, HERE, &[], &[]);
        let sorts = cars.iter().map(|car| read_entity_pop_type(*car, &t.table)).collect();
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        (fell.len(), most, far, sorts)
    }

    #[test]
    fn a_guest_who_drives_away_holds_nothing_where_the_host_has_no_ground() {
        let (fell, most, far, sorts) = a_drive_away_and_back();
        assert_eq!((fell, far), (0, 0), "held without ground, and held for a guest who is far off");
        assert!((15..=30).contains(&most), "{most}");
        assert!(sorts.iter().all(|sort| *sort == 5), "{sorts:?}");
    }

    /// The host's list keeps what the title took away, with its number: a hundred cars that are gone stand nearer to the guest
    /// than ten that are there. Those ten are held, and what goes is counted once and not at each look.
    #[test]
    fn what_is_gone_takes_nobodys_place_and_is_counted_once() {
        let mut t = title();
        t.table.fn_veh_set_pop_type = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        let car = |x: f32| {
            let car = t.make(Kind::Vehicle, [HERE[0] + x, HERE[1], HERE[2]]);
            fake_title::set_kind(car, 5);
            fake_title::set_model(car, 11);
            (true, car, fake_title::number(car))
        };
        let gone: Vec<_> = (0..100).map(|i| car(120.0 + 0.2 * i as f32)).collect();
        let there: Vec<_> = (0..10).map(|i| car(200.0 + i as f32)).collect();
        // (As they were read before: for some looks it is not known of what is gone.)
        let all = read(gone.iter().chain(&there).map(|one| one.1));
        let mut seen = SeenByGuests::default();
        let guest = [HERE[0] + 125.0, HERE[1], HERE[2]];
        for look in 0..8 {
            let all = if look < 4 { &all[..] } else { &all[100..] };
            if look == 3 {
                assert_eq!(seen.hold.len(), 10, "though the others are read still");
            }
            let (hold, near_one) = seen_by(BASE, &t.table, HERE, (&[guest], all), &mut seen, 250);
            note_what_went(BASE, &t.table, &mut seen, &near_one, 1_000);
            (seen.hold, seen.near) = (hold, near_one);
            if look == 0 {
                gone.iter().for_each(|one| fake_title::remove(one.1));
            }
        }
        assert_eq!(seen.hold.len(), 10);
        assert!(there.iter().all(|one| seen.hold.contains(one)));
        assert_eq!(seen.went, [100, 0]);
    }

    /// Eight hundred things around the host and three guests: at most sixteen are held anew at a look, the nearest first, and all
    /// that are to be are after some looks; who gets into a car that is held is held within four.
    #[test]
    fn a_whole_street_is_held_little_by_little() {
        let mut t = title();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.fn_veh_set_pop_type = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        let ambient = |one: u64| (fake_title::set_kind(one, 5), fake_title::set_model(one, 11), one).2;
        // (Every third is one the title keeps by itself: it takes nobody's place.)
        let cars: Vec<u64> = (0..300).map(|i| ambient(t.make(Kind::Vehicle, [HERE[0] + 50.0 + 0.6 * i as f32, HERE[1], HERE[2]]))).collect();
        cars.iter().step_by(3).for_each(|car| fake_title::set_kind(*car, 6));
        let all = read(cars.iter().copied());
        let guests = [[HERE[0] + 60.0, HERE[1], HERE[2]], [HERE[0] + 3_000.0, HERE[1], HERE[2]], [HERE[0], HERE[1] - 2_000.0, HERE[2]]];
        let mut seen = SeenByGuests::default();
        let look = |seen: &mut SeenByGuests| {
            seen.hold = seen_by(BASE, &t.table, HERE, (&guests, &all), seen, 250).0;
            hold_these(BASE, &t.table, HERE, &[], &seen.hold);
            HELD_FOR_GUESTS.lock().unwrap().len()
        };
        let held: Vec<usize> = (0..7).map(|_| look(&mut seen)).collect();
        assert_eq!(held, [16, 32, 48, 64, 70, 70, 70]);
        let first = HELD_FOR_GUESTS.lock().unwrap()[0].0;
        let driver = ambient(t.make(Kind::Ped, fake_title::place(first)));
        t.sit(driver, first, 0);
        assert!((0..4).any(|_| (look(&mut seen), read_entity_pop_type(driver, &t.table)).1 == 6));
        hold_these(BASE, &t.table, HERE, &[], &[]);
        assert_eq!((HELD_FOR_GUESTS.lock().unwrap().len(), read_entity_pop_type(driver, &t.table)), (0, 5));
        let kept = cars.iter().filter(|car| read_entity_pop_type(**car, &t.table) == 6).count();
        assert_eq!(kept, 100, "those the title kept are what they were");
    }

    /// Not a test: what a look takes with nine hundred things around, in the tests' build.
    #[test]
    #[ignore = "a measure"]
    fn how_long_a_look_takes() {
        let mut t = title();
        t.table.fn_veh_set_pop_type = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        let cars: Vec<u64> = (0..690).map(|i| t.make(Kind::Vehicle, [HERE[0] + 50.0 + 0.8 * i as f32, HERE[1], HERE[2]])).collect();
        cars.iter().for_each(|car| (fake_title::set_kind(*car, 5), fake_title::set_model(*car, 11)).0);
        let all = read(cars);
        let guests = [60.0, 120.0, 200.0].map(|x| [HERE[0] + x, HERE[1], HERE[2]]);
        let mut seen = SeenByGuests::default();
        let mut took: Vec<f32> = (0..200)
            .map(|_| {
                let began = Instant::now();
                let (hold, near_one) = seen_by(BASE, &t.table, HERE, (&guests, &all), &mut seen, 250);
                note_what_went(BASE, &t.table, &mut seen, &near_one, 1_000);
                (seen.hold, seen.near) = (hold, near_one);
                hold_these(BASE, &t.table, HERE, &[], &seen.hold);
                began.elapsed().as_secs_f32() * 1_000.0
            })
            .collect();
        let first = took[0];
        took.sort_by(f32::total_cmp);
        println!("{first:.3} ms the first, {:.3} in the middle, {:.3} at the worst", took[100], took[199]);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
    }

    /// Whom a guest sees on foot at the end of what their game shows of people is held; one farther off is not, nor who is too
    /// far from the host.
    #[test]
    fn who_walks_as_far_as_a_guest_sees_people_is_held() {
        let mut t = title();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        let guest = [HERE[0] + 30.0, HERE[1], HERE[2]];
        let people = [90.0, 110.0, -80.0, 125.0].map(|x: f32| {
            let one = t.make(Kind::Ped, [guest[0] + x, HERE[1], HERE[2]]);
            fake_title::set_kind(one, 5);
            fake_title::set_model(one, 14);
            one
        });
        let mut seen = SeenByGuests::default();
        let all: Vec<ThingAt> = people.iter().map(|one| ((false, *one, fake_title::number(*one)), fake_title::place(*one))).collect();
        let (hold, _) = seen_by(BASE, &t.table, HERE, (&[guest], &all), &mut seen, 250);
        // (The first is 120 m from the host: no farther is the ground sure to be there for somebody on foot.)
        let is = people.map(|one| hold.iter().any(|held| held.1 == one));
        assert_eq!(is, [false, false, true, false]);
        fake_title::set_place(people[0], [guest[0] + 85.0, HERE[1], HERE[2]]);
        let all = [((false, people[0], fake_title::number(people[0])), fake_title::place(people[0]))];
        assert_eq!(seen_by(BASE, &t.table, HERE, (&[guest], &all), &mut seen, 250).0.len(), 1);
    }

    /// One that has no ground all the same, though it is near the host, is the title's again at once.
    #[test]
    fn one_that_falls_is_let_go() {
        let mut t = title();
        t.table.fn_veh_set_pop_type = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
        let [stands, falls] = [100.0, 110.0].map(|x| t.make(Kind::Vehicle, [HERE[0] + x, HERE[1], HERE[2]]));
        [stands, falls].iter().for_each(|car| (fake_title::set_kind(*car, 5), fake_title::set_model(*car, 11)).0);
        let mut seen = SeenByGuests::default();
        let mut sorts = Vec::new();
        for i in 0..4u8 {
            let z = HERE[2] - f32::from(i.saturating_sub(1)) * 5.0;
            fake_title::set_place(falls, [HERE[0] + 110.0, HERE[1], z]);
            seen.hold = seen_by(BASE, &t.table, HERE, (&[[HERE[0] + 150.0, HERE[1], HERE[2]]], &read([stands, falls])), &mut seen, 250).0;
            hold_these(BASE, &t.table, HERE, &[], &seen.hold);
            sorts.push([stands, falls].map(|car| read_entity_pop_type(car, &t.table)));
        }
        assert_eq!(sorts, [[6, 6], [6, 6], [6, 5], [6, 5]]);
        assert_eq!(seen.fell, 1);
        *HELD_FOR_GUESTS.lock().unwrap() = Vec::new();
    }

    #[test]
    fn what_a_guest_sees_is_not_taken_away_before_them() {
        let (went, ..) = a_minute(false);
        assert!(went > 20, "the title's rule: {went}");
        let (went, empty, sorts) = a_minute(true);
        assert_eq!((went, empty), (0, 0), "before the guest's eyes, and cars without their driver");
        // The guest left: all is the title's again, and what is far from the host is gone.
        assert!(!sorts.is_empty() && sorts.iter().all(|sort| *sort == 5), "{sorts:?}");
    }
}
