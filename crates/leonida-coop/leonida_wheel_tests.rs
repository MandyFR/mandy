// Two friends and the wheel of one vehicle, between two engines (`leonida_duo_tests.rs`, in whose module this is).
// Written for Leonida.

/// Both of them for five seconds, each at the wheel while `sits` says so of them and of the time: when each was told that
/// it is the other's. Who is told gives it up, as the game has them do.
fn at_one_wheel(seed: u64, sits: impl Fn(usize, u64) -> bool) -> ([u32; 2], [Option<u64>; 2]) {
    at_one_wheel_with(seed, None, |_, _, _| false, sits)
}

/// The same, where `insists` stays at the wheel whatever they are told, as an earlier version does; and the packets that
/// `loses` says of whose they are, when they are sent and how long, never come.
fn at_one_wheel_with(
    seed: u64,
    insists: Option<usize>,
    loses: impl Fn(usize, u64, usize) -> bool + 'static,
    sits: impl Fn(usize, u64) -> bool,
) -> ([u32; 2], [Option<u64>; 2]) {
    let mut s = Session::new(1, seed);
    s.net = FRIENDS;
    let from = s.t;
    s.loses = Some(Box::new(move |i, t, long| t >= from && loses(i, t - from, long)));
    let told = [Cell::new(None), Cell::new(None)];
    s.run(
        5_000,
        |i, t| {
            let sits = sits(i, t - from) && (told[i].get().is_none() || insists == Some(i));
            Some(Me {
                in_vehicle: sits,
                wheel: sits,
                insists: insists == Some(i),
                seat: if sits { 0 } else { -1 },
                ..standing(i)
            })
        },
        |i, t, seen| {
            if let Some(whose) = seen.anothers
                && told[i].get().is_none()
            {
                assert_ne!(whose, 0);
                told[i].set(Some(t - from));
            }
        },
    );
    ([s.engines[0].id, s.engines[1].id], told.map(|t| t.get()))
}

#[test]
fn who_sits_at_a_wheel_keeps_it() {
    for first in [0, 1] {
        // The other's title has them sit down at it all the same, two seconds later.
        let (_, told) = at_one_wheel(43, |i, ms| i == first || ms > 2_000);
        assert_eq!(told[first], None);
        let after = told[1 - first].expect("it is given back") - 2_000;
        assert!(after < 500, "{after} ms");
    }
}

#[test]
fn who_claims_a_wheel_again_and_again_does_not_get_it() {
    for first in [0, 1] {
        let sits = |i, ms| i == first || ms > 2_000;
        let (_, told) = at_one_wheel_with(59, Some(1 - first), |_, _, _| false, sits);
        assert_eq!(told[first], None, "{told:?}");
    }
}

/// The one packet that says where a player is and that they drive is longer than this; a claim is not.
const LONG: usize = 150;

/// The order that left two drivers: the second has the first's claim and not yet the word that they sit there, sits down and
/// claims it over them; the first answers, and the second kept it against that. And the same with the first two answers
/// lost. One is to drive within a second, and it is the first.
#[test]
fn who_took_a_wheel_not_knowing_gives_it_back() {
    for first in [0usize, 1] {
        for answers_lost in [false, true] {
            let loses = move |i: usize, ms: u64, long: usize| {
                let seat = long > LONG && (900..1_300).contains(&ms);
                let answer = answers_lost && (1_150..1_450).contains(&ms);
                i == first && (seat || answer)
            };
            // (The claim is said at a second, and there within seventy milliseconds.)
            let sits = |i, ms| ms > if i == first { 1_000 } else { 1_120 };
            let (_, told) = at_one_wheel_with(71, None, loses, sits);
            assert_eq!(told[first], None, "answers lost: {answers_lost}, {told:?}");
            let after = told[1 - first].expect("one of the two gives way") - 1_120;
            assert!(after <= 1_000, "answers lost: {answers_lost}, {after} ms");
        }
    }
}

#[test]
fn of_two_who_sit_down_at_once_one_alone_drives() {
    // (Seventy milliseconds are about what a word takes: the second may have heard of the first or not.)
    for apart_ms in [0, 30, 70] {
        let (ids, told) = at_one_wheel(47, |i, ms| ms > 1_000 + apart_ms * i as u64);
        assert_eq!(told.iter().flatten().count(), 1, "{apart_ms} ms apart: {told:?}");
        let lower = usize::from(ids[1] < ids[0]);
        assert!(apart_ms > 0 || told[lower].is_some(), "{ids:?} {told:?}");
    }
}

/// A friend drives away in the vehicle, which is taken away here; the title gives its place to another, and this PC's player
/// gets into that one: nobody is told that theirs is the other's.
#[test]
fn a_car_where_a_friends_was_is_not_the_friends() {
    for away in [0, 1] {
        let mut s = Session::new(1, 61);
        s.net = FRIENDS;
        let from = s.t;
        let mut told = Vec::new();
        s.run(
            8_000,
            |i, t| {
                let ms = t - from;
                let sits = i == away || ms > 2_500;
                Some(Me {
                    in_vehicle: sits,
                    wheel: sits,
                    seat: if sits { 0 } else { -1 },
                    two_cars: if ms <= 2_000 { 0 } else { 1 + u8::from(i != away) },
                    ..standing(i)
                })
            },
            |i, t, seen| told.extend(seen.anothers.map(|_| (i, t - from))),
        );
        assert_eq!(told.first(), None, "{} times", told.len());
    }
}

/// The same when nobody said that the first one went: the title's own number tells the two apart.
#[test]
fn another_vehicle_in_the_same_place_is_told_by_its_number() {
    let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = leave_lobby();
    host_lobby_ephemeral("Wheel").expect("a session");
    leonida_numbers_are_at(0x9C);
    let mut car = [0u32; 0x100];
    let veh = &raw mut car as u64;
    let number = |n: u32| {
        // SAFETY: a word of the block above.
        unsafe { std::ptr::write_volatile((veh + 0x9C) as *mut u32, n) };
    };
    const THEIRS: u64 = 0x7777_0000_0001;
    number(0x0006_0011);
    bind_local_veh_net_id(THEIRS, veh);
    assert_eq!(claim_local_vehicle_ownership(veh, 1), THEIRS, "the very one: it is taken over");
    release_local_vehicle_ownership(veh);
    number(0x0046_0011);
    let mine = claim_local_vehicle_ownership(veh, 1);
    assert_ne!(mine, THEIRS);
    assert_eq!((resolve_veh_ptr_by_net_id(THEIRS), resolve_veh_ptr_by_net_id(mine)), (0, veh));
    // One that is taken away while the session is held elsewhere is forgotten all the same.
    {
        let _held = COOP_RUNTIME.lock().unwrap();
        leonida_vehicles_are_gone(&[veh]);
    }
    bind_local_veh_net_id(THEIRS, 0x5_1000);
    assert_eq!((resolve_veh_ptr_by_net_id(THEIRS), resolve_veh_ptr_by_net_id(mine)), (0x5_1000, 0));
    let _ = leave_lobby();
}

#[test]
fn an_empty_vehicle_is_anybodys() {
    let (_, told) = at_one_wheel(53, |i, ms| if i == 0 { ms < 2_000 } else { ms > 2_500 });
    assert_eq!(told, [None, None]);
}
