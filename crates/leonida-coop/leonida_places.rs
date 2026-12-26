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

/// The tables a vehicle takes a place in, and those of somebody: by what each goes by in the table of addresses. (The title
/// asks each of them for its places itself, whatever has them: `0x184a6bb` to `0x184a717`, and `0x8ac850`. But for `a` and `g`,
/// which only some vehicles take one in.)
const PLACES_OF: [&[&str]; 2] = [
    &[
        "places_vehicles_a", "places_vehicles_b", "places_vehicles_c", "places_vehicles_d", "places_vehicles_e",
        "places_vehicles_f", "places_vehicles_g", "places_vehicles_h", "places_vehicles_i", "places_vehicles_j",
    ],
    &["places_people_a", "places_people_b"],
];
/// The parts of a person of which the title has few, by which of a person's they are. Before it makes somebody it was asked for
/// it asks for the places of these too (`0x184a413`, `0x184a8d4` to `0x184ab6c`, `0x184ac2c` to `0x184b17d`), and they are what
/// fills: read in a running game, of three of them there are 150 (11, 26 and 32). Its own streets have more people than that,
/// for of those only the ones near the player have such parts; all that a session makes have them. With 4 of 150 taken in the
/// table that was looked at before, there were 151 people in a guest's game for ten minutes, a hundred askings waited in the
/// title's queue, and who was to sit at a wheel stood behind them.
const PARTS_OF_PEOPLE: [u64; 11] = [2, 10, 11, 12, 26, 32, 37, 43, 44, 64, 71];
/// In what keeps the title's room for what it makes: its sorts of things with their parts, and the tables of those parts.
const ROOM_SORTS: u64 = 0x40;
const ROOM_TABLES: u64 = 0xF98;
/// In the sorts: the parts of people, one after the other, and in each the number of its table.
const SORT_PEOPLE: u64 = 0xA0;
const PART_BYTES: u64 = 0x150;
const PART_TABLE: u64 = 0x134;
/// In the tables: the list of them, and in each where it is and how many places it has; and there how many are taken.
const TABLES_LIST: u64 = 0x10;
const TABLE_BYTES: u64 = 0x18;
const TABLE_ROOM: u64 = 0x10;
const TABLE_TAKEN: u64 = 0x10;

/// `LEONIDA_ONLINE_PEOPLE_PARTS=0`: they are not looked at, as before.
fn parts_of_people_count() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_PEOPLE_PARTS")
}

/// The table of part `which` of a person, as taken and room; both 0 where it cannot be read.
fn part_room(base: u64, rvas: &RvaTable, which: u64) -> (u32, u32) {
    let at = |from: u64, off: u64| trainer::safe_read::<u64>((from + off) as usize).filter(|to| *to > 0x10000);
    let read = || {
        let room = Some(rvas.leonida_rva("room_for_what_is_made")).filter(|rva| *rva != 0).and_then(|rva| at(base, rva))?;
        let people = at(at(room, ROOM_SORTS)?, SORT_PEOPLE)?;
        let number = trainer::safe_read::<i16>((people + which * PART_BYTES + PART_TABLE) as usize).filter(|n| (0..4_096).contains(n))?;
        let list = at(at(at(room, ROOM_TABLES)?, TABLES_LIST)?, 8)?;
        let table = list + number as u64 * TABLE_BYTES;
        let has = trainer::safe_read::<u32>((table + TABLE_ROOM) as usize)?;
        Some((trainer::safe_read::<u32>((at(table, 0)? + TABLE_TAKEN) as usize)?, has))
    };
    read().unwrap_or_default()
}

/// So many are left to the title, whatever waits: a mission of its own needs some, and it makes nothing that is asked for once
/// there are ten (`0x184a359`). With a few more than that passengers give theirs up, for who sits at a wheel and who is on
/// foot near the player come before them, and none is made of who is on foot farther off.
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

/// A table with fewer places than this is none of these, nor is one with more; nor one that has more taken than there are.
const TABLES_HAVE: std::ops::RangeInclusive<u32> = 64..=20_000;
/// What was given up has its place for some updates more, until the title has taken it away; after this long it stays.
const LEAVES_WITHIN_MS: u64 = 5_000;
/// What the camera looks at stays up to here, in metres, though something waits for its place.
const SEEN_STAYS_M: f32 = 120.0;

/// `LEONIDA_ONLINE_PLACES=0`: first come, first served, and the rest waits in the title's queue, as before. (Only the line of
/// the log is longer.)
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
    /// Or which part of a person it is of.
    part: Option<u64>,
}

/// `which`: 0 of vehicles, 1 of people. `None`: none of them can be read, and nothing is known.
fn fullest_table(base: u64, rvas: &RvaTable, which: usize) -> Option<Fullest> {
    static SAID: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
    let of = |(i, name): (usize, &&str)| {
        let (taken, room) = census_room(base, rvas, rvas.leonida_rva(name));
        let letter = name.chars().next_back()?;
        if room == 0 && taken == 0 {
            return None;
        }
        if !TABLES_HAVE.contains(&room) || taken > room {
            // (It would close the street for good: it is left out, and the log has it once.)
            if SAID[which].fetch_or(1 << i, Ordering::Relaxed) & 1 << i == 0 {
                let sort = ["vehicles", "people"][which];
                tracing::warn!("online: the title's table of places for {sort} ({letter}) makes no sense, {taken} of {room}: it is left out");
            }
            return None;
        }
        Some(Fullest { left: room as i32 - taken as i32, taken, room, letter, part: None })
    };
    let of_a_part = |part: &u64| {
        let (taken, room) = part_room(base, rvas, *part);
        let is = TABLES_HAVE.contains(&room) && taken <= room;
        is.then_some(Fullest { left: room as i32 - taken as i32, taken, room, letter: 'p', part: Some(*part) })
    };
    let parts = if which == 1 && parts_of_people_count() { &PARTS_OF_PEOPLE[..] } else { &[] };
    PLACES_OF[which].iter().enumerate().filter_map(of).chain(parts.iter().filter_map(of_a_part)).min_by_key(|table| table.left)
}

/// What was given up and is not gone yet, of vehicles and of people: it has its place still, and nothing more is to go for that.
static LEAVING: [Mutex<Vec<(u64, u32, u64)>>; 2] = [const { Mutex::new(Vec::new()) }; 2];

/// It is about to be taken away, and its place is as good as free.
fn gives_up_its_place(rvas: &RvaTable, which: usize, entity: u64) {
    if places_are_shared_out() {
        let one = (entity, entity_number(rvas, entity), hook_monotonic_ms());
        LEAVING[which].lock().unwrap_or_else(|e| e.into_inner()).push(one);
    }
}

fn how_many_leave(base: u64, rvas: &RvaTable, which: usize) -> usize {
    let now_ms = hook_monotonic_ms();
    let mut all = LEAVING[which].lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|&(entity, number, ms)| now_ms.saturating_sub(ms) < LEAVES_WITHIN_MS && still_stands(base, rvas, entity, number));
    all.len()
}

/// Whether a mission of this game's own has taken one that was made for the session: the title marks it so then (7), and we
/// never do. It is not given up.
fn a_mission_has_it(rvas: &RvaTable, entity: u64) -> bool {
    const A_MISSIONS: u32 = 7;
    u32::from(read_entity_pop_type(entity, rvas)) == A_MISSIONS
}

/// How many askings wait in the title's own queue, of vehicles or of people. (Whoever's.)
fn askings_of_the_title(base: u64, rvas: &RvaTable, which: usize) -> Option<u32> {
    let at = Some(rvas.leonida_rva(["askings_of_vehicles", "askings_of_people"][which])).filter(|rva| *rva != 0)?;
    let queue = trainer::safe_read::<u64>((base + at) as usize).filter(|queue| *queue > 0x10000)?;
    trainer::safe_read::<u32>((queue + 0x1C) as usize)
}

/// How many places are left for what is asked for from now on, read when it is to be asked for: the title's own take some
/// too. Those asked for and not made yet have theirs. Never with the queue of characters in hand, nor from what that calls:
/// they are counted there.
fn title_places_left(base: u64, rvas: &RvaTable, which: usize) -> i32 {
    let ours = match which {
        0 => askings_open().max(COOP_VEH_INFLIGHT_MAP.lock().unwrap_or_else(|e| e.into_inner()).len()),
        _ => crate::creation::on_their_way(),
    };
    // (Or what waits in its queue, if that is more: it is served in its order, before what is asked for now.)
    let asked = ours.max(askings_of_the_title(base, rvas, which).unwrap_or(0) as usize);
    fullest_table(base, rvas, which).map_or(i32::MAX, |table| table.left - asked as i32)
}

/// For whom there is room at this update, of the people who wait to be made: at its beginning, and before the next is asked for.
fn look_for_room_for_people(base: u64, rvas: &RvaTable) {
    use crate::creation::Room;
    let left = places_for_people(base, rvas);
    let any = left > PLACES_LAST;
    crate::creation::room_is(if places_are_shared_out() {
        Room { rider: any, near: any, passenger: left > PLACES_SHORT, passerby: left > PLACES_LAST_ON_FOOT, lately: true }
    } else {
        Room::ALL
    });
}

/// How many places there are for people, for who sits in the host's cars and who is on foot.
fn places_for_people(base: u64, rvas: &RvaTable) -> i32 {
    if places_are_shared_out() { title_places_left(base, rvas, 1) } else { i32::MAX }
}

/// Of the drivers and passengers there would be, as many as there are places for with so many `left` and so many `here`: the
/// passengers give theirs up for a driver, and before that no more of them come. While the title takes some away (`leave`)
/// their places are not free yet for who comes, and not missed any more: thirty got out where four places were wanted, and came
/// back.
fn riders_there_may_be(left: i32, leave: usize, (drivers, passengers): (usize, usize), here: (usize, usize)) -> (usize, usize) {
    if left == i32::MAX {
        return (drivers, passengers);
    }
    let over = |least: i32| (left - least).max(0) as usize;
    let missed = (PLACES_LAST_ON_FOOT - left.saturating_add(leave as i32)).max(0) as usize;
    (drivers.min(here.0 + here.1 + over(PLACES_LAST)), passengers.min((here.1 + over(PLACES_SHORT)).saturating_sub(missed)))
}

/// How many drivers and passengers are here or as good as here, besides those who sit: the title is making them, or they wait
/// for their seat. (Counted as neither they had the cars farthest off lose theirs for a moment.)
fn riders_on_their_way() -> (usize, usize) {
    if !places_are_shared_out() {
        return (0, 0);
    }
    let at_the_wheel = |key: u64| key >> 40 & 0xFF == 0;
    let waits = with_ws_seating(|q| (q.waiting_of(at_the_wheel), q.waiting_of(|key| !at_the_wheel(key)))).unwrap_or_default();
    let comes = crate::creation::riders_coming();
    (waits.0 + comes.0, waits.1 + comes.1)
}

/// Whether one who shoots at a player, or is after one, by the host's word: they stay however far off.
fn is_after_a_player(net_id: u32) -> bool {
    COOP_WS_HOSTILE_UNLOCKED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|one| one.0 == net_id)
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
        waits.any[which] = left <= PLACES_LAST;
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
    let near_m = if !slot.is_veh && walkers_by_view() { WALKER_NEAR_M } else { TABLE_NEAR_M };
    slot.is_mission || away <= near_m || slot.is_veh && away <= GOES_WITHIN_M && goes_or_is_driven(slot)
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
    let left = title_places_left(base, rvas, which).saturating_add(how_many_leave(base, rvas, which) as i32);
    if left < PLACES_SHORT { (PLACES_ENOUGH - left) as usize } else { 0 }
}

/// So many did.
fn gave_up_their_places(which: usize, n: usize) {
    PLACES_SAID[which][2].fetch_add(n as u32, Ordering::Relaxed);
}

/// For the log, once a line: which table of each is the fullest, how often something waited for it, and what waits now.
fn say_places(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) -> String {
    let looked = PLACES_LOOKED_AT.swap(0, Ordering::Relaxed);
    let of = |which: usize| {
        let waits = || slots.iter().filter(|s| usize::from(!s.is_veh) == which && s.ent_ptr <= 0x10000);
        let first = waits().filter(|s| is_seen_first(s, player)).count();
        let table = fullest_table(base, rvas, which)
            .map_or_else(|| "none can be read".to_owned(), |t| {
                let which = t.part.map_or_else(|| t.letter.to_string(), |part| format!("part {part} of a person"));
                format!("{} left of {} in the fullest ({which})", t.left, t.room)
            });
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
    let part = |which: &u64| {
        let (taken, room) = part_room(base, rvas, *which);
        format!("{which} {taken}/{room}")
    };
    let parts = PARTS_OF_PEOPLE.iter().map(part).collect::<Vec<_>>().join(" ");
    format!("places for vehicles {}, for people {}, for the parts of people {parts}", of(0), of(1))
}

#[cfg(test)]
pub(crate) mod leonida_places_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    pub(in crate::hook) const ME: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    fn slot(net_id: u32, away: f32, side: f32, goes: f32) -> CoopWorldSyncSlot {
        let slot = leonida_streets_tests::slot(net_id, [ME[0] + away, ME[1] + side, ME[2]]);
        CoopWorldSyncSlot { last_vel: [0.0, goes, 0.0], ..slot }
    }

    /// A guest's game: its session's own steps, one update after the other, on the title of the tests, that has 150 places for
    /// vehicles and as many for people and takes some updates to take one away.
    pub(in crate::hook) struct Guest {
        t: fake_title::Title,
        me: u64,
        pub(in crate::hook) slots: Vec<CoopWorldSyncSlot>,
        tick: u64,
        /// What was given up, and at which update the title is done with it; and how many there were.
        leaves: Vec<(u64, u64)>,
        pub(in crate::hook) gave_up: usize,
        /// How many who sat in a car were taken out of it.
        got_out: usize,
    }

    const TITLE_TAKES: u64 = 10;

    impl Guest {
        pub(in crate::hook) fn new(vehicles: bool) -> Self {
            let mut t = title();
            if vehicles {
                t.makes_vehicles();
            } else {
                t.makes_characters();
                t.seats_people(0);
            }
            t.has_places(150, 150);
            let me = t.player(ME);
            fake_title::set_model(me, 1);
            leonida_drivers_tests::forget_all();
            COOP_SPAWNED_VEHS.lock().unwrap().clear();
            COOP_VEH_INFLIGHT_MAP.lock().unwrap().clear();
            come_and_go().clear();
            LEAVING.iter().for_each(|all| all.lock().unwrap().clear());
            leonida_walkers_tests::begins_anew();
            Self { t, me, slots: Vec::new(), tick: 0, leaves: Vec::new(), gave_up: 0, got_out: 0 }
        }

        /// One of the host's cars that is here already, with somebody at its wheel there.
        fn driven(&mut self, net_id: u32, away: f32) {
            self.drives_at(net_id, [ME[0] + away, ME[1], ME[2]]);
        }

        pub(in crate::hook) fn drives_at(&mut self, net_id: u32, at: [f32; 3]) {
            let slot = CoopWorldSyncSlot { last_vel: [0.0, 12.0, 0.0], ..leonida_streets_tests::slot(net_id, at) };
            let ent_ptr = self.t.make(Kind::Vehicle, slot.target_pos);
            fake_title::set_model(ent_ptr, 0xCA2);
            self.t.seats(ent_ptr, 4);
            self.slots.push(CoopWorldSyncSlot { ent_ptr, veh_flags: crate::coop::WORLD_ENT_FLAG_HAS_DRIVER, ..slot });
        }

        /// The camera is where they are, and looks that way on the map.
        pub(in crate::hook) fn looks(&mut self, [x, y]: [f32; 2]) {
            let camera: &'static [[u32; 4]; 4] = Box::leak(Box::new([
                [y, -x, 0.0, 0.0].map(f32::to_bits),
                [x, y, 0.0, 0.0].map(f32::to_bits),
                [0.0f32, 0.0, 1.0, 0.0].map(f32::to_bits),
                trainer::pack_sector_pos(ME),
            ]));
            self.t.table.cam_mat_base = camera.as_ptr() as u64 - BASE;
        }

        pub(in crate::hook) fn has_a_driver(&self, veh: u64) -> bool {
            read_veh_seat_ped_safe(BASE, &self.t.table, veh, 0).is_some()
        }

        pub(in crate::hook) fn updates(&mut self, n: usize) {
            for _ in 0..n {
                self.tick += 1;
                leonida_walkers_tests::CLOCK.set(Some(33 * self.tick));
                crate::creation::begin_update();
                let over = self.leaves.iter().filter(|one| one.0 <= self.tick).map(|one| one.1).collect::<Vec<_>>();
                self.leaves.retain(|one| one.0 > self.tick);
                over.into_iter().for_each(fake_title::remove);
                let _ = (fake_title::places_taken(0), fake_title::places_taken(1));
                let now_ws = Instant::now();
                self.slots.iter_mut().for_each(|s| s.last_rx_instant = now_ws);
                let now = MakesNow {
                    pos: ME,
                    ped: self.me,
                    vehicle: 0,
                    last_veh: 0,
                    peer_vehicles: &[],
                    their_vehicles: &[],
                    protected_zones: &[],
                    claimed: &[],
                    tick: self.tick,
                    now_ws,
                };
                makes_the_hosts(BASE, &self.t.table, &mut self.slots, &now);
                let now = GuestNow {
                    player: ME,
                    ped: self.me,
                    vehicle: 0,
                    own_model: 1,
                    models: &[],
                    others: &[self.me],
                    tick: self.tick,
                    now_ms: 33 * self.tick,
                };
                let sat = drivers_here().len() + passengers().len();
                let mut gone = step_drivers(BASE, &self.t.table, &self.slots, &now);
                self.got_out += sat.saturating_sub(drivers_here().len() + passengers().len()).min(gone.len());
                step_direct_creation(BASE, &self.t.table);
                fake_title::finishes_vehicles();
                for (key, veh) in COOP_SPAWNED_VEHS.lock().unwrap().drain(..) {
                    match self.slots.iter_mut().find(|s| s.net_id == coop_spawn_key_id32(key) && s.ent_ptr == 0) {
                        Some(slot) => slot.ent_ptr = veh,
                        None => gone.push(veh),
                    }
                }
                if self.tick % 6 == 0 {
                    let far = let_go_of_the_far(BASE, &self.t.table, &mut self.slots, &[], [0; 2], ME);
                    self.gave_up += far.len();
                    gone.extend(far);
                }
                for one in gone {
                    fake_title::is_out(one);
                    self.leaves.push((self.tick + TITLE_TAKES, one));
                }
            }
        }

        fn here(&self, of: impl Fn(&CoopWorldSyncSlot) -> bool) -> usize {
            self.slots.iter().filter(|s| of(s) && s.ent_ptr != 0).count()
        }
    }

    impl Drop for Guest {
        fn drop(&mut self) {
            leonida_walkers_tests::CLOCK.set(None);
            leonida_drivers_tests::forget_all();
        }
    }

    /// Three hundred parked cars are told first, as they are to a guest who comes, and then twenty that go by, and twenty more
    /// once those are gone. How many of the first twenty and of the second are there, how many places are taken, how many
    /// askings wait in the title's queue, and how many cars gave up their place.
    fn a_street_goes_by() -> ([usize; 2], u32, usize, usize) {
        let mut g = Guest::new(true);
        g.slots = (0..300).map(|i| slot(1 + i, 10.0 + 1.9 * i as f32, if i % 2 == 0 { 6.0 } else { -6.0 }, 0.0)).collect();
        g.updates(400);
        let there = [1_000, 2_000].map(|first| {
            g.slots.extend((0..20).map(|i| slot(first + i, 20.0 + 12.0 * i as f32, 20.0, 12.0)));
            g.updates(400);
            let there = g.here(|s| s.net_id >= first);
            g.slots.retain(|s| {
                if s.net_id >= 1_000 && s.ent_ptr != 0 {
                    fake_title::remove(s.ent_ptr);
                }
                s.net_id < 1_000
            });
            there
        });
        let near = |s: &CoopWorldSyncSlot| on_the_map(s.target_pos, ME) < TABLE_NEAR_M;
        assert!(g.here(near) > 20 && g.here(near) == g.slots.iter().filter(|s| near(s)).count(), "what is near is there");
        (there, fake_title::places_taken(0).0, fake_title::vehicles_asked_for(), g.gave_up)
    }

    /// The street of a guest who has been there for a while: the parked cars came first and had all the places the title has,
    /// and of what went by nothing was made.
    #[test]
    fn what_goes_by_has_a_place_though_the_parked_cars_came_first() {
        let (there, taken, asked, gave_up) = a_street_goes_by();
        assert_eq!((there, asked), ([20; 2], 0), "and nothing waits in the title's queue");
        assert!((85..=125).contains(&taken), "{taken} of 150: some are left to the title");
        // (Twenty come where there are fifteen places for them, and the title takes its time.)
        assert!(gave_up <= 24, "{gave_up} went for them");
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_PLACES"));
        let (there, taken, asked, _) = a_street_goes_by();
        SAY_NO.with_borrow_mut(Vec::clear);
        assert!(there[1] == 0 && taken == 140 && asked > 100, "before: {there:?} there, {taken} taken, {asked} asked for");
    }

    /// Two hundred people walk about when the guest comes, and then forty cars go by with somebody at the wheel and three
    /// beside them. All forty are driven; who walks far off made room for it, and the passengers have what is left.
    #[test]
    fn who_walks_far_off_makes_room_for_who_sits_at_a_wheel() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        // (Without who is on foot farther off keeping their places from the far ones: `leonida_walkers.rs`.)
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_WALKERS"));
        let mut g = Guest::new(false);
        g.slots = (0..200).map(|i| CoopWorldSyncSlot { is_veh: false, model_hash: 0xF00D, ..slot(1 + i, 10.0 + 1.5 * i as f32, 5.0, 1.4) }).collect();
        g.updates(400);
        let on_foot = g.here(|s| !s.is_veh);
        assert!((105..=118).contains(&on_foot), "{on_foot}");
        for i in 0..40 {
            let net_id = 1_000 + i;
            g.driven(net_id, 20.0 + 6.0 * i as f32);
            say(net_id, (0..4).map(|seat| Rider { seat, model: 0xD21, outfit: 0 }).collect());
        }
        g.updates(600);
        let seat = |s: &CoopWorldSyncSlot, seat| read_veh_seat_ped_safe(BASE, &g.t.table, s.ent_ptr, seat).is_some();
        let at_a_wheel = g.slots.iter().filter(|s| s.is_veh && seat(s, 0)).count();
        let (taken, ride) = (fake_title::places_taken(1).0, passengers().len());
        assert_eq!(at_a_wheel, 40, "{ride} passengers, {} on foot, {taken} places taken", g.here(|s| !s.is_veh));
        assert!(taken <= 125, "{taken} of 150");
        assert_eq!(g.got_out, 0, "and nobody got out again");
        let near = |s: &CoopWorldSyncSlot| !s.is_veh && on_the_map(s.target_pos, ME) < TABLE_NEAR_M;
        assert_eq!(g.here(near), g.slots.iter().filter(|s| near(s)).count(), "nobody who is near went");
        SAY_NO.with_borrow_mut(Vec::clear);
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

    /// Thirty cars near by with three beside each driver, and then a mission of the guest's own takes twelve places. As many
    /// passengers give theirs up as are missed, and no more while the title takes those away; first who is farthest and not
    /// looked at. All drivers stay, and none of who got out comes back.
    #[test]
    fn as_many_passengers_give_up_their_place_as_are_missed() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        let mut g = Guest::new(false);
        g.slots = (0..20).map(|i| CoopWorldSyncSlot { is_veh: false, model_hash: 0xF00D, ..slot(1 + i, 10.0 + i as f32, 5.0, 0.0) }).collect();
        for i in 0..30 {
            let net_id = 1_000 + i;
            g.driven(net_id, 25.0 + 3.0 * i as f32);
            say(net_id, (0..4).map(|seat| Rider { seat, model: 0xD21, outfit: 0 }).collect());
        }
        g.updates(500);
        let driven = |g: &Guest| g.slots.iter().filter(|s| s.is_veh && read_veh_seat_ped_safe(BASE, &g.t.table, s.ent_ptr, 0).is_some()).count();
        let ride = passengers().len();
        assert!(driven(&g) == 30 && (60..=70).contains(&ride) && g.got_out == 0, "{} drive, {ride} ride, {} got out, {:?}", driven(&g), g.got_out, fake_title::places_taken(1));
        (0..12).for_each(|_| _ = fake_title::takes_a_place(1, g.t.make(Kind::Ped, ME)));
        g.updates(200);
        let left = 150 - fake_title::places_taken(1).0 as i32;
        let still = passengers().len();
        assert_eq!((driven(&g), g.got_out, still), (30, 8, ride - 8), "{left} places are left");
        assert!(left >= PLACES_LAST_ON_FOOT, "{left}");
        // Of who is near none did.
        let near = |veh: u64| g.slots.iter().any(|s| s.ent_ptr == veh && on_the_map(s.target_pos, ME) <= TABLE_NEAR_M);
        let near_cars = g.slots.iter().filter(|s| s.is_veh && near(s.ent_ptr)).count();
        assert_eq!(passengers().iter().filter(|p| near(p.1)).count(), 3 * near_cars);
    }

    /// While the title takes one away its place is taken still, and nothing more goes for it.
    #[test]
    fn what_is_on_its_way_out_is_not_missed_again() {
        let mut g = Guest::new(true);
        g.t.table.model_info_veh_type = 0x100;
        for i in 0..40 {
            let slot = slot(1 + i, 200.0 + 5.0 * i as f32, 0.0, 0.0);
            let ent_ptr = g.t.make(Kind::Vehicle, slot.target_pos);
            fake_title::set_model(ent_ptr, 11);
            g.slots.push(CoopWorldSyncSlot { ent_ptr, ..slot });
        }
        // (A mission of the guest's own has taken the farthest.)
        fake_title::set_kind(g.slots[39].ent_ptr, 7);
        fake_title::set_places(0, 122, 150);
        let mut looks = || let_go_of_the_far(BASE, &g.t.table, &mut g.slots, &[], [0; 2], ME);
        let gone = [looks(), looks(), looks()];
        assert_eq!(gone.each_ref().map(Vec::len), [6, 0, 0], "28 places are left, and then as good as 34");
        assert!(g.slots[39].ent_ptr != 0 && g.slots[38].ent_ptr == 0, "but not the mission's");
        gone.iter().flatten().for_each(|veh| fake_title::remove(*veh));
        assert_eq!(how_many_leave(BASE, &g.t.table, 0), 0);
        assert_eq!(places_to_give_up(BASE, &g.t.table, 0), 9, "gone, and as many are taken: by others");
    }

    /// What fills is a table of a part of theirs, and not the one that every asking takes a place in: two hundred people walk
    /// about when the guest comes, and then forty cars go by.
    #[test]
    fn who_sits_at_a_wheel_has_a_place_among_the_parts_of_people() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_WALKERS"));
        let run = || {
            let mut g = Guest::new(false);
            g.t.has_places(150, 600);
            g.t.has_part_places(PARTS_OF_PEOPLE[4], 150);
            g.slots = (0..200).map(|i| CoopWorldSyncSlot { is_veh: false, model_hash: 0xF00D, ..slot(1 + i, 10.0 + 1.5 * i as f32, 5.0, 1.4) }).collect();
            g.updates(400);
            for i in 0..40 {
                g.driven(1_000 + i, 20.0 + 6.0 * i as f32);
                say(1_000 + i, vec![Rider { seat: 0, model: 0xD21, outfit: 0 }]);
            }
            g.updates(600);
            let driven = |s: &&CoopWorldSyncSlot| s.is_veh && read_veh_seat_ped_safe(BASE, &g.t.table, s.ent_ptr, 0).is_some();
            let fullest = fullest_table(BASE, &g.t.table, 1).unwrap();
            (g.slots.iter().filter(driven).count(), fullest.part, fullest.room, fake_title::places_taken(1).0)
        };
        let (driven, part, room, taken) = run();
        assert_eq!((driven, part, room), (40, Some(26), 150));
        assert!(taken <= 125, "{taken} of 150");
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_PEOPLE_PARTS"));
        let (_, part, _, taken) = run();
        SAY_NO.with_borrow_mut(Vec::clear);
        assert!(part.is_none() && taken > 200, "before: it was asked for {taken}, of the 150 it can make");
    }

    /// A table that has more taken than there are, or too few places to be one of these, does not close the street.
    #[test]
    fn a_table_that_makes_no_sense_is_left_out() {
        let mut t = title();
        t.has_places(150, 150);
        t.table.leonida_set_rva("places_vehicles_b", t.table.leonida_rva("places_people_a"));
        let fullest = |a: (u32, u32), b: (u32, u32)| {
            fake_title::set_places(0, a.0, a.1);
            fake_title::set_places(1, b.0, b.1);
            fullest_table(BASE, &t.table, 0).map(|table| (table.letter, table.left))
        };
        assert_eq!(fullest((100, 150), (170, 180)), Some(('b', 10)));
        assert_eq!(fullest((100, 150), (181, 180)), Some(('a', 50)));
        assert_eq!(fullest((100, 150), (30, 32)), Some(('a', 50)));
        assert_eq!(fullest((100, 150), (5, 4_000_000_000)), Some(('a', 50)));
        assert_eq!(fullest((9, 0), (9, 0)), None);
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

    /// Somebody at a wheel and somebody on foot are made, by the application's way and by the engine's own: how many places the
    /// title has is not asked with the queue in hand, for those it was asked for are counted there. It hung at the first of
    /// them. (In a process of its own, that is ended if it does.)
    #[test]
    fn who_is_to_be_made_is_made_and_nothing_hangs() {
        let mut run = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", "--ignored", "hook::leonida_places_tests::alone_who_is_to_be_made_is_made"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("run");
        let until = Instant::now() + Duration::from_secs(20);
        while run.try_wait().expect("run").is_none() {
            if Instant::now() > until {
                run.kill().expect("end");
                panic!("it hangs");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = run.wait_with_output().expect("run");
        let (said, why) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    #[test]
    #[ignore = "run by the test above, alone in its process"]
    fn alone_who_is_to_be_made_is_made() {
        use crate::creation::{Order, Poll, Rank};
        let mut t = title();
        t.makes_characters();
        t.has_places(150, 150);
        t.player(ME);
        leonida_attach(BASE, t.table.clone());
        let order = |key: u64, rank| Order { key, model: 0xBEEF, place: ME, heading: 0.0, rank };
        let (sits, walks) = (order(1, Rank::Rider), order(2, Rank::Passerby));
        let asks = || [walks, sits].map(crate::creation::poll);
        assert_eq!(asks(), [Poll::Pending; 2]);
        for (id, one) in [(1, sits), (2, walks)] {
            crate::creation::begin_update();
            assert_eq!(leonida_creation_next(), Some(one));
            crate::creation::asked(one.key, id);
            crate::creation::made(id, t.make(fake_title::Kind::Ped, ME));
        }
        assert!(asks().iter().all(|one| matches!(one, Poll::Ready { direct: false, .. })));
        // The engine's own way.
        crate::creation::nobody_drains();
        assert_eq!(asks(), [Poll::Pending; 2]);
        for _ in 0..3 {
            crate::creation::begin_update();
            step_direct_creation(BASE, &t.table);
        }
        assert!(asks().iter().all(|one| matches!(one, Poll::Ready { direct: true, .. })));
        // With no place left nobody is asked for, by either; and nobody else waits behind them (`leonida_share.rs`).
        fake_title::set_places(1, 125, 150);
        assert_eq!(asks(), [Poll::Pending; 2]);
        for _ in 0..3 {
            crate::creation::begin_update();
            step_direct_creation(BASE, &t.table);
            assert_eq!((leonida_creation_next(), crate::creation::queued()), (None, false));
        }
    }

    /// Who sits at a wheel or is near has a place after the passengers and the others have none any more, and comes before
    /// them; a player has one always. Whom there is none for does not keep others waiting.
    #[test]
    fn the_last_places_are_for_who_sits_at_a_wheel() {
        use crate::creation::{Order, Rank};
        let mut t = title();
        t.has_places(150, 150);
        crate::creation::clear();
        let order = |key: u64, rank| Order { key, model: 0xBEEF, place: ME, heading: 0.0, rank };
        let all = [
            order(1, Rank::Passerby),
            order(2, Rank::Passenger),
            order(6, Rank::Near),
            order(3, Rank::Rider),
            order(4, Rank::Pinned),
            order(5, Rank::Player),
        ];
        let comes = |taken: u32| {
            crate::creation::clear();
            all.iter().for_each(|one| _ = crate::creation::poll(*one));
            fake_title::set_places(1, taken, 150);
            look_for_room_for_people(BASE, &t.table);
            let mut came: Vec<u64> = Vec::new();
            for _ in 0..9 {
                crate::creation::begin_update();
                all.iter().filter(|one| !came.contains(&one.key)).for_each(|one| _ = crate::creation::poll(*one));
                came.extend(crate::creation::next_async(|_| true).map(|one| one.key));
            }
            assert!(!crate::creation::queued(), "nobody waits behind who has no place");
            came
        };
        assert_eq!(comes(116), [5, 4, 3, 6, 2, 1]);
        assert_eq!([comes(117), comes(120)], [[5, 4, 3, 6, 1]; 2]);
        assert_eq!([comes(121), comes(124)], [[5, 4, 3, 6]; 2]);
        assert_eq!([comes(125), comes(150)], [[5, 4]; 2]);
        // A passer-by nobody asks for any more is not made.
        crate::creation::clear();
        let _ = crate::creation::poll(all[0]);
        fake_title::set_places(1, 0, 150);
        (0..70).for_each(|_| crate::creation::begin_update());
        look_for_room_for_people(BASE, &t.table);
        assert_eq!((crate::creation::next_async(|_| true), crate::creation::queued()), (None, false));
        crate::creation::clear();
        // Forty would drive and eighty ride; ten and twenty do.
        let may = |left| riders_there_may_be(left, 0, (40, 80), (10, 20));
        assert_eq!([i32::MAX, 100, 40, 33, 29, 27, 9].map(may), [(40, 80), (40, 80), (40, 27), (38, 20), (34, 20), (32, 18), (30, 0)]);
        // Two of them got out already, and the title is not done with them.
        assert_eq!([1, 2, 3].map(|leave| riders_there_may_be(27, leave, (40, 80), (10, 18))), [(30, 17), (30, 18), (30, 18)]);
    }
}
