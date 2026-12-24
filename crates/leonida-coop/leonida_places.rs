// The places the title has for what a session makes in it: included into `hook.rs`. Written for Leonida.
//
// Before the title makes a vehicle or somebody it was asked for (`0x3b4b610`, `0x184a330`), it looks through some twenty
// tables of its own for those such a one takes a place in, and makes it only while each has ten places more than that. If not,
// the asking stays in its queue: it is neither refused nor called back. Its own streets hardly take any of the two smallest,
// of 150 places each: with 436 vehicles and 211 people it had 14 and 3 of them taken. What is asked for as a mission asks does.
// So a guest's game made some 145 of a host's vehicles and 142 of its people, and then nothing more: the parked cars came
// first and never went, what went by left, and nothing came after it. Forty seconds after a guest had come, of the twenty cars
// that went by within 50 m of them in ten seconds they saw one or none, and nobody was at a wheel.
//
// Here those places go to what is seen most. What goes and what is near has one for as long as there is any; what stands far
// off has those that are left, and gives them up again, moored boats first and then from the farthest in. Nothing is asked
// for that the title would leave in its queue, and some are left to it: its own missions take theirs from the same tables.
// (These are not the two tables of 700 vehicles and 600 people that `leonida_all.rs` looks after, nor that of what scripts
// hold: that one had 39 to 47 of 400 all that time.)

/// The tables a vehicle takes a place in, and those of somebody: by what each goes by in the table of addresses.
const PLACES_OF: [&[&str]; 2] = [
    &[
        "places_vehicles_a", "places_vehicles_b", "places_vehicles_c", "places_vehicles_d", "places_vehicles_e",
        "places_vehicles_f", "places_vehicles_g", "places_vehicles_h", "places_vehicles_i",
    ],
    &["places_people_a", "places_people_b"],
];
/// So many are left to the title, whatever waits: a mission of its own needs some, and it makes nothing that is asked for once
/// there are ten (`0x184a359`). Of the people who are on foot a few more, for who sits at a wheel comes before them.
const PLACES_LAST: i32 = 25;
const PLACES_LAST_ON_FOOT: i32 = PLACES_LAST + 4;
/// Under the first what stands far off gives up its place, until there are as many as the second.
const PLACES_SHORT: i32 = 33;
const PLACES_ENOUGH: i32 = 37;
/// Under the first nothing more is made that stands far off; from the second on it is again. (Well apart: none is to come and
/// go before the eyes of who stands there.)
const PLACES_FOR_THE_FAR: i32 = 40;
const PLACES_FOR_THE_FAR_AGAIN: i32 = 54;
/// What goes has its place up to here, in metres. Farther off it is a dot, and waits with what stands.
const GOES_WITHIN_M: f32 = 300.0;

/// What the camera looks at stays up to here, in metres, though something waits for its place.
const SEEN_STAYS_M: f32 = 120.0;

/// `LEONIDA_ONLINE_PLACES=0`: first come, first served, and the rest waits in the title's queue, as before.
fn places_are_shared_out() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_PLACES")
}

/// The fullest of the title's tables for vehicles or for people.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fullest {
    left: i32,
    taken: u32,
    room: u32,
    /// Which it is: the last letter of its name.
    letter: char,
}

/// `which`: 0 of vehicles, 1 of people. `None`: none of them can be read, and nothing is known.
fn fullest_table(base: u64, rvas: &RvaTable, which: usize) -> Option<Fullest> {
    let of = |name: &&str| {
        let (taken, room) = census_room(base, rvas, rvas.leonida_rva(name));
        let letter = name.chars().next_back()?;
        (room != 0).then_some(Fullest { left: room as i32 - taken as i32, taken, room, letter })
    };
    PLACES_OF[which].iter().filter_map(of).min_by_key(|table| table.left)
}

/// How many askings wait in the title's own queue, of vehicles or of people. (Whoever's.)
fn askings_of_the_title(base: u64, rvas: &RvaTable, which: usize) -> Option<u32> {
    let at = Some(rvas.leonida_rva(["askings_of_vehicles", "askings_of_people"][which])).filter(|rva| *rva != 0)?;
    let queue = trainer::safe_read::<u64>((base + at) as usize).filter(|queue| *queue > 0x10000)?;
    trainer::safe_read::<u32>((queue + 0x1C) as usize)
}

/// How many places are left for what is asked for from now on, read when it is to be asked for: the title's own take some
/// too. Those asked for and not made yet have theirs.
fn title_places_left(base: u64, rvas: &RvaTable, which: usize) -> i32 {
    let asked = match which {
        0 => COOP_VEH_INFLIGHT_MAP.lock().unwrap_or_else(|e| e.into_inner()).len(),
        _ => crate::creation::on_their_way(),
    };
    fullest_table(base, rvas, which).map_or(i32::MAX, |table| table.left - asked as i32)
}

/// What waits for a place, of vehicles and of people.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct NoPlace {
    /// What stands far off.
    far: [bool; 2],
    /// Everything but a mission's own and whom a player has to do with.
    any: [bool; 2],
}

/// Since the last line of the log, of vehicles and of people: at how many updates what stands far off waited, and everything;
/// and how many gave up their place.
static PLACES_SAID: [[AtomicU32; 3]; 2] = [const { [const { AtomicU32::new(0) }; 3] }; 2];
/// Of how many updates.
static PLACES_LOOKED_AT: AtomicU32 = AtomicU32::new(0);

/// At each update at which the host's are made.
fn who_waits_for_a_place(base: u64, rvas: &RvaTable) -> NoPlace {
    static FAR_WAITS: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
    if !places_are_shared_out() {
        return NoPlace::default();
    }
    PLACES_LOOKED_AT.fetch_add(1, Ordering::Relaxed);
    let mut waits = NoPlace::default();
    for which in 0..2 {
        let left = title_places_left(base, rvas, which);
        let did = FAR_WAITS[which].load(Ordering::Relaxed);
        waits.far[which] = left < PLACES_FOR_THE_FAR || did && left < PLACES_FOR_THE_FAR_AGAIN;
        waits.any[which] = left <= [PLACES_LAST, PLACES_LAST_ON_FOOT][which];
        FAR_WAITS[which].store(waits.far[which], Ordering::Relaxed);
        for (of, is) in PLACES_SAID[which].iter().zip([waits.far[which], waits.any[which]]) {
            of.fetch_add(u32::from(is), Ordering::Relaxed);
        }
    }
    waits
}

/// Whether it goes, or waits at a light.
fn goes_or_is_driven(slot: &CoopWorldSyncSlot) -> bool {
    !near(slot.last_vel, [0.0; 3], 0.3) || slot.is_veh && slot.veh_flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER != 0
}

/// Whether it has its place before all that stands far off: it is near, or it goes.
fn is_seen_first(slot: &CoopWorldSyncSlot, player: [f32; 3]) -> bool {
    let away = on_the_map(slot.target_pos, player);
    slot.is_mission || away <= TABLE_NEAR_M || slot.is_veh && away <= GOES_WITHIN_M && goes_or_is_driven(slot)
}

impl NoPlace {
    fn holds(&self, slot: &CoopWorldSyncSlot, player: [f32; 3]) -> bool {
        let which = usize::from(!slot.is_veh);
        !slot.is_mission && (self.any[which] || self.far[which] && !is_seen_first(slot, player))
    }
}

/// In which order those that are not here yet are made: a mission's and whom a player has to do with (`counts`), then what has
/// its place, then the rest; the nearest of each first.
fn made_before(slot: &CoopWorldSyncSlot, counts: bool, player: [f32; 3]) -> u8 {
    if slot.is_mission || counts {
        0
    } else {
        1 + u8::from(places_are_shared_out() && !is_seen_first(slot, player))
    }
}

/// How many that stand far off are to give up their place now.
fn places_to_give_up(base: u64, rvas: &RvaTable, which: usize) -> usize {
    if !places_are_shared_out() {
        return 0;
    }
    let left = title_places_left(base, rvas, which);
    if left < PLACES_SHORT { (PLACES_ENOUGH - left) as usize } else { 0 }
}

/// So many did.
fn gave_up_their_places(which: usize, n: usize) {
    PLACES_SAID[which][2].fetch_add(n as u32, Ordering::Relaxed);
}

/// Whether the title has a place for somebody of that rank, before it is asked: a player, whom one has to do with and who is
/// of a mission are asked for however few there are.
fn has_a_place_for(base: u64, rvas: &RvaTable, rank: crate::creation::Rank) -> bool {
    use crate::creation::Rank;
    let least = match rank {
        Rank::Player | Rank::Pinned => return true,
        Rank::Rider => PLACES_LAST,
        Rank::Passerby => PLACES_LAST_ON_FOOT,
    };
    !places_are_shared_out() || title_places_left(base, rvas, 1) > least
}

/// For the log, once a line: which table of each is the fullest, how often something waited for it, and what waits now.
fn say_places(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) -> String {
    let looked = PLACES_LOOKED_AT.swap(0, Ordering::Relaxed);
    let of = |which: usize| {
        let waits = || slots.iter().filter(|s| usize::from(!s.is_veh) == which && s.ent_ptr <= 0x10000);
        let first = waits().filter(|s| is_seen_first(s, player)).count();
        let table = fullest_table(base, rvas, which)
            .map_or_else(|| "none can be read".to_owned(), |t| format!("{} left of {} in the fullest ({})", t.left, t.room, t.letter));
        let asked = askings_of_the_title(base, rvas, which).map_or_else(|| "?".to_owned(), |n| n.to_string());
        let [far, any, gave_up] = [0, 1, 2].map(|i| PLACES_SAID[which][i].swap(0, Ordering::Relaxed));
        format!(
            "{table}, {asked} askings wait in its queue, too few for what stands far off at {far} of {looked} updates and for \
             anything at {any}, {gave_up} gave up theirs, {first} that go or are near are not made yet and {} others",
            waits().count() - first
        )
    };
    format!("the title's places for what is made: vehicles, {}; people, {}", of(0), of(1))
}

/// For the census: all of those tables.
fn all_places(base: u64, rvas: &RvaTable) -> String {
    let of = |name: &&str| {
        let (taken, room) = census_room(base, rvas, rvas.leonida_rva(name));
        format!("{} {taken}/{room}", name.chars().next_back().unwrap_or('?'))
    };
    let of = |which: usize| PLACES_OF[which].iter().map(of).collect::<Vec<_>>().join(" ");
    format!("places for vehicles {}, for people {}", of(0), of(1))
}

#[cfg(test)]
mod leonida_places_tests {
    use super::fake_title::{self, BASE, title};
    use super::*;

    const ME: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    fn slot(net_id: u32, away: f32, side: f32, goes: f32) -> CoopWorldSyncSlot {
        let slot = leonida_streets_tests::slot(net_id, [ME[0] + away, ME[1] + side, ME[2]]);
        CoopWorldSyncSlot { last_vel: [0.0, goes, 0.0], ..slot }
    }

    /// A guest's game for `updates`, as far as the host's cars are made and let go: what the engine asks for, what the title
    /// makes of it, and what gives up its place.
    fn goes_on(t: &fake_title::Title, slots: &mut [CoopWorldSyncSlot], ticks: std::ops::Range<u64>) {
        for tick in ticks {
            let holds = the_table(BASE, &t.table, slots, ME);
            let waits = |s: &CoopWorldSyncSlot| s.ent_ptr <= 0x10000 && !waits_for_room(s, holds, ME);
            let mut next: Vec<(u8, f32, usize)> = (slots.iter().enumerate().filter(|(_, s)| waits(s)))
                .map(|(i, s)| (made_before(s, false, ME), on_the_map(s.target_pos, ME), i))
                .collect();
            next.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let asks = |(_, _, i): &(u8, f32, usize)| {
                let key = coop_world_sync_spawn_key(slots[*i].net_id);
                request_coop_peer_vehicle_spawn(BASE, &t.table, key, 77, slots[*i].target_pos, 0.0, 0.0, 0.0, tick)
            };
            let _ = next.iter().filter(|one| asks(one)).take(2).count();
            fake_title::finishes_vehicles();
            for (key, veh) in COOP_SPAWNED_VEHS.lock().unwrap().drain(..) {
                match slots.iter_mut().find(|s| s.net_id == coop_spawn_key_id32(key) && s.ent_ptr == 0) {
                    Some(slot) => slot.ent_ptr = veh,
                    None => fake_title::remove(veh),
                }
            }
            if tick % 6 == 0 {
                let_go_of_the_far(BASE, &t.table, slots, &[], [0; 2], ME).into_iter().for_each(fake_title::remove);
            }
            let _ = fake_title::places_of_vehicles();
        }
    }

    /// Three hundred parked cars are told first, as they are to a guest who comes, and then twenty that go by, and twenty more
    /// once those are gone. How many of the first twenty and of the second are there, how many places are taken, and how many
    /// askings wait in the title's queue.
    fn a_street_goes_by(t: &fake_title::Title) -> ([usize; 2], u32, usize) {
        COOP_SPAWNED_VEHS.lock().unwrap().clear();
        COOP_VEH_INFLIGHT_MAP.lock().unwrap().clear();
        let mut slots: Vec<_> = (0..300).map(|i| slot(1 + i, 10.0 + 1.9 * i as f32, if i % 2 == 0 { 6.0 } else { -6.0 }, 0.0)).collect();
        goes_on(t, &mut slots, 1..400);
        let mut there = [0; 2];
        for (round, there) in there.iter_mut().enumerate() {
            let first = 1_000 * (round as u32 + 1);
            slots.extend((0..20).map(|i| slot(first + i, 20.0 + 12.0 * i as f32, 20.0, 12.0)));
            let from = 400 * (round as u64 + 1);
            goes_on(t, &mut slots, from..from + 400);
            *there = slots.iter().filter(|s| s.net_id >= first && s.ent_ptr != 0).count();
            slots.retain(|s| {
                let (goes, veh) = (s.net_id >= 1_000, s.ent_ptr);
                if goes && veh != 0 {
                    fake_title::remove(veh);
                }
                !goes
            });
        }
        let near_ones = slots.iter().filter(|s| on_the_map(s.target_pos, ME) < TABLE_NEAR_M);
        assert!(near_ones.clone().count() > 20 && near_ones.clone().all(|s| s.ent_ptr != 0), "what is near is there");
        (there, fake_title::places_of_vehicles().0, fake_title::vehicles_asked_for())
    }

    /// The street of a guest who has been there for a while: the parked cars came first and had all the places the title has,
    /// and of what went by nothing was made.
    #[test]
    fn what_goes_by_has_a_place_though_the_parked_cars_came_first() {
        let mut t = title();
        t.makes_vehicles();
        t.has_places(150, 150);
        let (there, taken, asked) = a_street_goes_by(&t);
        assert_eq!((there, asked), ([20; 2], 0), "and nothing waits in the title's queue");
        assert!((90..=125).contains(&taken), "{taken} of 150: some are left to the title");
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_PLACES"));
        let mut t = {
            drop(t);
            title()
        };
        t.makes_vehicles();
        t.has_places(150, 150);
        let (there, taken, asked) = a_street_goes_by(&t);
        SAY_NO.with_borrow_mut(Vec::clear);
        assert!(there[1] == 0 && taken == 140 && asked > 100, "before: {there:?} there, {taken} taken, {asked} asked for");
    }

    /// Nothing far off comes and goes: once it had to wait there have to be a good many places more.
    #[test]
    fn what_stands_far_off_waits_until_there_are_many_places_again() {
        let mut t = title();
        t.has_places(150, 150);
        COOP_VEH_INFLIGHT_MAP.lock().unwrap().clear();
        let mut waits = |taken: u32| {
            fake_title::set_places(0, taken, 150);
            let waits = who_waits_for_a_place(BASE, &t.table);
            assert_eq!((waits.far[1], waits.any[1]), (false, false), "people have their own");
            let of = |away, goes| waits.holds(&slot(1, away, 0.0, goes), ME);
            [of(200.0, 0.0), of(400.0, 12.0), of(200.0, 12.0), of(50.0, 0.0)]
        };
        // (Whatever the test before left.)
        let _ = waits(0);
        assert_eq!(waits(100), [false; 4]);
        assert_eq!(waits(110), [false; 4]);
        assert_eq!(waits(111), [true, true, false, false]);
        assert_eq!(waits(97), [true, true, false, false]);
        assert_eq!(waits(96), [false; 4]);
        assert_eq!(waits(124), [true, true, false, false]);
        assert_eq!(waits(125), [true; 4]);
        // A mission's own waits for nothing, and comes before all others.
        let its_own = CoopWorldSyncSlot { is_mission: true, ..slot(1, 200.0, 0.0, 0.0) };
        assert!(!who_waits_for_a_place(BASE, &t.table).holds(&its_own, ME) && made_before(&its_own, false, ME) == 0);
        let order = [(50.0, 0.0), (200.0, 12.0), (200.0, 0.0), (400.0, 12.0)].map(|(away, goes)| made_before(&slot(1, away, 0.0, goes), false, ME));
        assert_eq!(order, [1, 1, 2, 2]);
        assert_eq!([116, 117, 118, 125].map(|taken| {
            fake_title::set_places(0, taken, 150);
            places_to_give_up(BASE, &t.table, 0)
        }), [0, 0, 5, 12]);
        // Where there is no such table nothing waits.
        t.table.leonida_set_rva("places_vehicles_a", 0);
        assert_eq!(who_waits_for_a_place(BASE, &t.table).far[0], false);
    }

    /// Of two that stand as far off, the one behind the player goes; the one they look at stays, though a place is wanted. Farther
    /// on it goes as well.
    #[test]
    fn nothing_goes_before_the_players_eyes_for_a_place() {
        let mut t = title();
        t.table.model_info_veh_type = 0x100;
        t.has_places(150, 150);
        t.player(ME);
        COOP_VEH_INFLIGHT_MAP.lock().unwrap().clear();
        // (The camera is where they are, and looks to where the first of each two stands.)
        let camera: &'static [[u32; 4]; 4] = Box::leak(Box::new([
            [0.0f32, -1.0, 0.0, 0.0].map(f32::to_bits),
            [1.0f32, 0.0, 0.0, 0.0].map(f32::to_bits),
            [0.0f32, 0.0, 1.0, 0.0].map(f32::to_bits),
            trainer::pack_sector_pos(ME),
        ]));
        t.table.cam_mat_base = camera.as_ptr() as u64 - BASE;
        let there = |net_id: u32, away: f32| {
            let slot = slot(net_id, away, 0.0, 0.0);
            let veh = t.make(fake_title::Kind::Vehicle, slot.target_pos);
            fake_title::set_model(veh, 11);
            CoopWorldSyncSlot { ent_ptr: veh, ..slot }
        };
        let mut slots = [there(1, 100.0), there(2, -100.0), there(3, 180.0), there(4, -180.0)];
        fake_title::set_places(0, 125, 150);
        let _ = let_go_of_the_far(BASE, &t.table, &mut slots, &[], [0; 2], ME);
        assert_eq!(slots.map(|s| s.ent_ptr != 0), [true, false, false, false]);
    }

    /// Who sits at a wheel has a place after the passers-by have none any more, and a player has one always.
    #[test]
    fn the_last_places_are_for_who_sits_at_a_wheel() {
        use crate::creation::Rank;
        let mut t = title();
        t.has_places(150, 150);
        crate::creation::clear();
        let has = |taken: u32| {
            fake_title::set_places(1, taken, 150);
            [Rank::Player, Rank::Pinned, Rank::Rider, Rank::Passerby].map(|rank| has_a_place_for(BASE, &t.table, rank))
        };
        assert_eq!([has(120), has(121), has(124), has(125), has(150)], [
            [true; 4],
            [true, true, true, false],
            [true, true, true, false],
            [true, true, false, false],
            [true, true, false, false],
        ]);
    }
}
