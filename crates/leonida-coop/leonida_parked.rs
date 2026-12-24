// The guest's own parked cars while their streets are the host's: included into `hook.rs`. Written for Leonida.
//
// The title has a place for each parked car, and puts one there again when it was taken away: the guest's own stood beside
// the host's, or a car of the host's was made inside one, which burned. The title can be told that nothing is parked
// within so far of a point, as its missions do; it then puts none there, in what it has loaded and in what it loads later.
// So that is said for the streets the guest shares, and unsaid once they are their own again.
//
// It has room for a few dozen such orders, those of its missions among them, and says nothing when there is none left: one
// is used here, none when few are left, and it is looked at whether ours is still there.
//
// And wherever a vehicle of somebody else's is about to be made here, the guest's own that stands there is out of the way
// first ([`empty_the_place`]).

/// How far around the player their own streets are empty while the host's are there: as far as the host's things are sent
/// to them, and a little further, so that there is nothing empty in between.
const OWN_STREETS_M: f32 = crate::coop::WORLD_SYNC_RADIUS_M + 20.0;
/// The same for what is parked. (The title deals with 750 places at once; a mile of the city has more.)
const NOTHING_PARKED_M: f32 = OWN_STREETS_M + PARKED_FOLLOWS_M;
/// The point is the player's again once they are this far from it.
const PARKED_FOLLOWS_M: f32 = 40.0;
/// For a guest who has a list of their own: how far beyond it ([`own_reach`]) nothing parks, how far the point may be from
/// them, and by how much it may be wrong before it is said anew.
const NAMED_BEYOND_M: f32 = 10.0;
const NAMED_FOLLOWS_M: f32 = 20.0;
const NAMED_OFF_M: f32 = 12.0;
/// Orders left to the title's own.
const ORDERS_LEFT: u32 = 8;
/// How many of the guest's own cars and people are taken away at one look.
const OWN_CARS_AT_ONCE: usize = 10;
const OWN_PEOPLE_AT_ONCE: usize = 12;

/// `(a point, how far, whether cars park there)`: the order's number, 0 when there was no room for it.
type ParkedWithin = extern "system" fn(*const trainer::Vec4A, f32, u8) -> u32;
const PARKED_WITHIN_START: PrologueKey<34> = PrologueKey::new("parked_within", 0xe90c_a5bc_29cb_c2e3);

/// In one of the title's orders: what kind it is (2: around a point), the point, and how far.
const ORDER_SIZE: u64 = 0x60;
const ORDER_KIND: u64 = 0;
const ORDER_POINT: u64 = 0x40;
const ORDER_FAR: u64 = 0x50;
const AROUND_A_POINT: u32 = 2;

/// The order that stands: as it was given, for it is known by its very numbers.
static NOTHING_PARKED: Mutex<Option<([f32; 3], f32)>> = Mutex::new(None);

/// `LEONIDA_ONLINE_PARKED=1`: the guest's own parked cars are taken away one by one, within 100 m, as before.
fn parked_cars_stay() -> bool {
    static STAY: OnceLock<bool> = OnceLock::new();
    *STAY.get_or_init(|| switched("LEONIDA_ONLINE_PARKED", "1"))
}

/// How far around them a guest's own vehicles and people are looked at to go ([`own_goes_from`]), and how many of each go
/// at a look.
fn own_streets_cleared() -> ([f32; 2], usize, usize) {
    if parked_cars_stay() {
        return ([crate::coop::WORLD_SYNC_RADIUS_M; 2], 6, 8);
    }
    let far = |sort| if crate::coop::leonida_named_by_the_host() { own_reach(sort, true) } else { OWN_STREETS_M };
    let vehicles = far(SeenSort::Aircraft).max(far(SeenSort::Boat)).max(far(SeenSort::Car));
    ([vehicles, far(SeenSort::Person)], OWN_CARS_AT_ONCE, OWN_PEOPLE_AT_ONCE)
}

#[cfg(not(test))]
fn parked_within(base: u64, rvas: &RvaTable) -> Option<ParkedWithin> {
    static FOUND: OnceLock<Option<ParkedWithin>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let at = (base + Some(rvas.leonida_rva(PARKED_WITHIN_START.name)).filter(|rva| *rva != 0)?) as usize;
        if !trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| PARKED_WITHIN_START.matches(&code)) {
            tracing::warn!("online: parked_within: other code there; parked cars are taken away one by one");
            return None;
        }
        // SAFETY: the title's own function, its first bytes just compared.
        Some(unsafe { std::mem::transmute::<usize, ParkedWithin>(at) })
    })
}

/// That of the tests' own title, whose code has no key.
#[cfg(test)]
fn parked_within(base: u64, rvas: &RvaTable) -> Option<ParkedWithin> {
    let rva = Some(rvas.leonida_rva(PARKED_WITHIN_START.name)).filter(|rva| *rva != 0)?;
    // SAFETY: a function of the tests.
    Some(unsafe { std::mem::transmute::<usize, ParkedWithin>((base + rva) as usize) })
}

/// Whether the title has the order for this very point.
fn order_stands(base: u64, rvas: &RvaTable, (point, far): ([f32; 3], f32)) -> bool {
    let (all, taken) = (rvas.leonida_rva("parked_orders"), orders(base, rvas).0);
    let is = |at: u64| -> Option<bool> {
        let kind = trainer::safe_read::<u32>((at + ORDER_KIND) as usize)?;
        let its = trainer::safe_read::<[f32; 3]>((at + ORDER_POINT) as usize)?;
        let its_far = trainer::safe_read::<f32>((at + ORDER_FAR) as usize)?;
        Some((kind, its, its_far) == (AROUND_A_POINT, point, far))
    };
    all != 0 && (0..u64::from(taken.min(256))).any(|i| is(base + all + i * ORDER_SIZE).unwrap_or(false))
}

/// How many orders the title has, and how many it has room for.
fn orders(base: u64, rvas: &RvaTable) -> (u32, u32) {
    let word = |name: &str| {
        let rva = rvas.leonida_rva(name);
        if rva == 0 { 0 } else { trainer::safe_read::<u32>((base + rva) as usize).unwrap_or(0) }
    };
    (word("parked_orders_taken"), word("parked_orders_room"))
}

/// Now and then, while the streets are the host's.
fn keep_parked_cars_out(base: u64, rvas: &RvaTable, player: [f32; 3]) {
    let named = crate::coop::leonida_named_by_the_host();
    if named {
        follow_the_reach();
    }
    let (point, far) = match crate::coop::leonida_told_all().filter(|_| named) {
        Some(all) => nothing_parks_where(player, all, own_reach(SeenSort::Car, false)),
        None if named => (player, own_reach(SeenSort::Car, false) + NAMED_BEYOND_M),
        None => (player, NOTHING_PARKED_M),
    };
    if !parked_cars_stay() {
        nothing_parked_around(base, rvas, point, far);
    }
}

/// Has the title park nothing within `far` of `player`, or about there. Whether that stands.
fn nothing_parked_around(base: u64, rvas: &RvaTable, player: [f32; 3], far: f32) -> bool {
    let Some(parked_within) = parked_within(base, rvas) else { return false };
    let mut ours = NOTHING_PARKED.lock().unwrap_or_else(|e| e.into_inner());
    let named = crate::coop::leonida_named_by_the_host();
    // (A circle around the host is that much wider than what is the host's: `leonida_all.rs`.)
    let around_the_host = named && crate::coop::leonida_told_all().is_some_and(|(_, stands)| stands > 0.0 && far > stands);
    let (follows, off) = match named {
        _ if around_the_host => (CIRCLE_FOLLOWS_M - 5.0, 0.0),
        true => (NAMED_FOLLOWS_M, NAMED_OFF_M),
        false => (PARKED_FOLLOWS_M, 0.0),
    };
    if let Some((point, its_far)) = *ours {
        let stands = order_stands(base, rvas, (point, its_far));
        let is_there = if around_the_host { on_the_map(point, player) <= follows } else { near(point, player, follows) };
        if stands && (its_far - far).abs() <= off && is_there {
            return true;
        }
        // First what is given back, then the new one: giving one back lets cars park in all of it, whatever else is said.
        if stands {
            parked_within(&trainer::Vec4A([point[0], point[1], point[2], 0.0]), its_far, 1);
        }
        *ours = None;
    }
    let (taken, room) = orders(base, rvas);
    if taken + ORDERS_LEFT > room || !player.iter().all(|v| v.is_finite()) {
        return false;
    }
    if parked_within(&trainer::Vec4A([player[0], player[1], player[2], 0.0]), far, 0) == 0 {
        return false;
    }
    *ours = Some((player, far));
    true
}

/// The streets are the guest's own again, or the session is over: cars park there as ever.
fn cars_park_again(base: u64, rvas: &RvaTable) {
    let Some((point, far)) = NOTHING_PARKED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    if let Some(parked_within) = parked_within(base, rvas)
        && order_stands(base, rvas, (point, far))
    {
        parked_within(&trainer::Vec4A([point[0], point[1], point[2], 0.0]), far, 1);
    }
}

// ---- The place of one about to be made ----

/// Half the length and width of the place a vehicle is made in, in metres, with some room.
const PLACE_HALF_M: [f32; 2] = [2.4, 5.6];
const PLACE_HEIGHT_M: f32 = 3.0;

/// Whether something in the middle of `other` is in the place of a vehicle at `place` that looks along `heading`.
fn is_in_the_place(place: [f32; 3], heading: f32, other: [f32; 3]) -> bool {
    let (right, ahead, _) = build_basis_from_yaw_pitch_roll(heading, 0.0, 0.0);
    let way: [f32; 3] = std::array::from_fn(|i| other[i] - place[i]);
    let along = |axis: [f32; 3]| (way[0] * axis[0] + way[1] * axis[1]).abs();
    along(right) < PLACE_HALF_M[0] && along(ahead) < PLACE_HALF_M[1] && way[2].abs() < PLACE_HEIGHT_M
}

/// Whether what stands of the guest's own where a vehicle is about to be made goes by [`empty_the_place`]. In their own streets
/// nothing of theirs does.
fn the_place_is_emptied() -> bool {
    !parked_cars_stay() && crate::coop::leonida_streets_are_the_hosts()
}

/// The title is about to make a vehicle of `model`, one of the host's streets or of another player's, at `place`: a car of the
/// guest's own that stands there is out of sight and runs into nothing at once, and goes. Not one that is somebody's.
///
/// So does whatever would be in the new one's body, however long it is itself: the middle of a bus is six metres from its end,
/// and the title is not asked to make room for the host's cars any more where this does ([`the_place_is_emptied`]).
fn empty_the_place(base: u64, rvas: &RvaTable, model: u64, place: [f32; 3], heading: f32) {
    if !the_place_is_emptied() {
        return;
    }
    let mine = read_current_vehicle(base, rvas).unwrap_or(0);
    let me = read_local_ped(base, rvas).unwrap_or(0);
    let (right, ahead, up) = build_basis_from_yaw_pitch_roll(heading, 0.0, 0.0);
    let its = Body::of(size_of_model(base, rvas, model), &Stand { axes: [right, ahead, up], at: place });
    // (As far as the middle of a bus that stands end to end with it.)
    let reach = its.half[0].hypot(its.half[1]) + 9.0;
    let around = trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, place, reach, &[mine], 48);
    for veh in around.into_iter().map(|a| a.1) {
        let own = !made_here(rvas, veh) && !is_mission_entity(base, rvas, veh) && !stays_with_the_guest(base, rvas, veh);
        let there = own
            && trainer::read_entity_basis_and_pos(veh, rvas).is_some_and(|(right, ahead, up, at)| {
                is_in_the_place(place, heading, at)
                    || its.meets(&Body::of(read_entity_model_bounds(veh), &Stand { axes: [right, ahead, up], at }))
            });
        if there {
            put_out_of_sight(base, rvas, veh);
            despawn_any_entities(base, rvas, &[veh], me, mine, &[]);
        }
    }
}

/// Those kept out of sight: they are in nobody's way.
fn those_out_of_sight() -> Vec<u64> {
    OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|h| h.0).collect()
}

// ---- To try it alone ----

/// `LEONIDA_ONLINE_TRY=parked`, in a session of one's own with nobody in it: after 20 s nothing is parked within 150 m
/// of the player any more and what stood there goes, for a minute; then cars park again. The log counts them every 5 s.
fn try_parked(base: u64, rvas: &RvaTable) {
    const FAR_M: f32 = 150.0;
    static ON: OnceLock<bool> = OnceLock::new();
    static BEGAN_MS: AtomicU64 = AtomicU64::new(0);
    static SAID_MS: AtomicU64 = AtomicU64::new(0);
    static WHERE: Mutex<Option<[f32; 3]>> = Mutex::new(None);
    if !*ON.get_or_init(|| switched("LEONIDA_ONLINE_TRY", "parked")) || !crate::coop::is_active() {
        return;
    }
    let Some((me, (_, _, _, at))) =
        read_local_ped(base, rvas).and_then(|me| Some((me, trainer::read_entity_basis_and_pos(me, rvas)?)))
    else {
        return;
    };
    let now_ms = hook_monotonic_ms().max(1);
    let began = match BEGAN_MS.load(Ordering::Relaxed) {
        0 => {
            BEGAN_MS.store(now_ms, Ordering::Relaxed);
            now_ms
        }
        began => began,
    };
    let s = (now_ms - began) / 1_000;
    if s >= 130 {
        return;
    }
    let mut place = WHERE.lock().unwrap_or_else(|e| e.into_inner());
    if s >= 20 && s < 80 && place.is_none() {
        let done = nothing_parked_around(base, rvas, at, FAR_M);
        let (taken, room) = orders(base, rvas);
        tracing::info!("online, the try: nothing parks within {FAR_M} m from now on: {done} ({taken} orders of {room})");
        *place = Some(at);
    }
    if s == 80 && NOTHING_PARKED.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        cars_park_again(base, rvas);
        tracing::info!("online, the try: cars park again");
    }
    let from = place.unwrap_or(at);
    let mine = read_current_vehicle(base, rvas).unwrap_or(0);
    let parked: Vec<u64> = trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, from, FAR_M - 5.0, &[mine], usize::MAX)
        .into_iter()
        .map(|a| a.1)
        .filter(|veh| {
            read_veh_driver_ped_safe(base, rvas, *veh).is_none()
                && read_entity_velocity_direct(base, rvas, *veh).is_none_or(|v| dist3m(v, [0.0; 3]) < 0.5)
                && !is_mission_entity(base, rvas, *veh)
                && !stays_with_the_guest(base, rvas, *veh)
        })
        .collect();
    if now_ms.saturating_sub(SAID_MS.load(Ordering::Relaxed)) >= 5_000 {
        SAID_MS.store(now_ms, Ordering::Relaxed);
        let state = match s {
            0..20 => "as ever",
            20..80 => "nothing is to park",
            _ => "they may again",
        };
        tracing::info!("online, the try: {s} s, {state}: {} parked within {} m", parked.len(), FAR_M - 5.0);
    }
    // What stood there goes, for the first ten seconds: whatever stands there later was put there again.
    if (20..30).contains(&s) {
        despawn_any_entities(base, rvas, &parked[..parked.len().min(OWN_CARS_AT_ONCE)], me, mine, &[]);
    }
}

#[cfg(test)]
mod leonida_parked_tests {
    use super::fake_title::{self, BASE, Did, Kind, is_there_for_all, orders_given, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    #[test]
    fn nothing_of_the_guests_own_parks_in_the_hosts_streets_and_all_does_after() {
        let t = title();
        *NOTHING_PARKED.lock().unwrap() = None;
        let me = t.player(HERE);
        let look = |place: [f32; 3], tick| take_own_streets_away(BASE, &t.table, tick, me, 0, 0, place, &[me], 0);
        look(HERE, 0);
        assert_eq!(orders_given(), [(HERE, NOTHING_PARKED_M)]);
        look(at(30.0), 8);
        assert_eq!(orders_given(), [(HERE, NOTHING_PARKED_M)], "once, not at every look");
        look(at(120.0), 16);
        assert_eq!(orders_given(), [(at(120.0), NOTHING_PARKED_M)], "it follows, and there is never a second one");
        // The title forgot it with the world it had: it is given again.
        fake_title::forget_orders();
        look(at(121.0), 24);
        assert_eq!(orders_given(), [(at(121.0), NOTHING_PARKED_M)]);
        show_own_streets(BASE, &t.table);
        assert_eq!(orders_given(), []);
        // No room but for the title's own.
        fake_title::room_for_orders(ORDERS_LEFT - 1);
        look(HERE, 32);
        assert_eq!(orders_given(), []);
    }

    /// A car of the host's, or a friend's, is about to be made where one of the guest's own is parked.
    #[test]
    fn the_place_is_empty_before_a_car_is_made_there() {
        let t = title();
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        let me = t.player(HERE);
        // (They look north: 4 m ahead is in the place, 3 m beside is the next one.)
        let north = |m: f32| [HERE[0] + 30.0, HERE[1] + m, HERE[2]];
        let [there, beside, made, mission] =
            [north(4.0), [HERE[0] + 33.0, HERE[1], HERE[2]], north(-3.0), north(2.0)].map(|p| t.make(Kind::Vehicle, p));
        note_made(&t.table, made);
        fake_title::set_kind(mission, 7);
        // A bus whose middle is 8 m behind has its end in the place; the tram that goes by there stays.
        let [bus, tram] = [north(-8.0), north(1.0)].map(|p| t.make(Kind::Vehicle, p));
        fake_title::set_size(bus, ([-1.3, -6.0, -1.5], [1.3, 6.0, 1.5]));
        fake_title::set_size(tram, ([-1.3, -6.0, -1.5], [1.3, 6.0, 1.5]));
        fake_title::set_rails(tram, 14);
        t.takes_its_time(true);
        empty_the_place(BASE, &t.table, 11, north(0.0), 0.0);
        let mut did = t.did();
        did.sort_by_key(|one| format!("{one:?}"));
        assert_eq!(did, [Did::Deleted(there), Did::Deleted(bus), Did::Froze(there), Did::Froze(bus)]);
        assert_eq!([there, beside, made, mission].map(is_there_for_all), [[false; 2], [true; 2], [true; 2], [true; 2]]);
        assert_eq!([bus, tram].map(is_there_for_all), [[false; 2], [true; 2]]);
        // The streets are the guest's own: nothing of theirs goes.
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        empty_the_place(BASE, &t.table, 11, [HERE[0] + 33.0, HERE[1], HERE[2]], 0.0);
        assert_eq!(t.did(), []);
        assert!(t.live(me));
    }

    /// The place in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_call_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let rva = RvaTable::leonida_embedded().leonida_rva(PARKED_WITHIN_START.name);
        let code = place_hook_tests::bytes_in_file::<34>(&file, rva);
        assert!(code.is_some_and(|code| PARKED_WITHIN_START.matches(&code)));
    }
}
