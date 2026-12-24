// All that the host has around a guest: included into `hook.rs`. Written for Leonida.
//
// A guest was told of 120 cars and 60 people at the most, parked cars from 170 m and people from 150 m. A street of the
// real game has 35 cars that go, 250 parked, 120 boats and 220 people around its player, as far as 300 m and a few to
// 600 m: two who stood beside each other did not see the same street. Now a guest whose game says that it takes all
// (`RoomPacket::all`) has all of it: what goes first, then what is parked by how far it is, then the moored boats.
//
// The guest's own parked cars are out of the way where the host's are, and there only. The title parks cars around its own
// player, few beyond 300 m: beside the host a guest has the host's as far as there are any; further off, those within
// 300 m of the host, and past that their own ([`stands_within`]).
//
// The title has room for 700 vehicles and 600 people, what its missions make among them. So the guest's real table is read
// at each update ([`the_table`]): from 550 and 450 on nothing more is made that is far, and what is over goes, what is seen
// least first ([`let_go_of_the_far`]); under 520 and 420 it goes on.

/// `LEONIDA_ONLINE_ALL=0`, on either PC: as many and from as far as before.
pub(crate) fn leonida_all_is_told() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    leonida_stays_on(&ON, "LEONIDA_ONLINE_ALL")
}

/// The most of a host's vehicles and people for one guest that takes all. `LEONIDA_ONLINE_CARS` and
/// `LEONIDA_ONLINE_PEOPLE` say other numbers.
const VEHICLES_OF_ALL: usize = 540;
const PEOPLE_OF_ALL: usize = 440;

/// How far from the host what stands is told, with the two together, and with them as far apart as they share a street.
const STANDS_TOGETHER_M: f32 = 600.0;
const STANDS_APART_M: f32 = 300.0;

/// Around which point of the map, and how far, what stands is the host's for a guest at `eye`.
fn stands_within(host: [f32; 3], eye: [f32; 3]) -> ([i32; 2], u16) {
    let far = (STANDS_TOGETHER_M - 1.5 * on_the_map(host, eye)).max(STANDS_APART_M);
    ([host[0] as i32, host[1] as i32], (far / 10.0) as u16 * 10)
}

/// [`chosen_for`], for a guest that takes all and has room for so many vehicles and people.
fn all_for(
    things: &[SeenThing],
    eye: [f32; 3],
    (centre, stands): ([i32; 2], u16),
    had: impl Fn(&SeenThing) -> bool,
    (vehicles, people): (usize, usize),
    aircraft: usize,
) -> (Vec<usize>, [f32; 4]) {
    let centre = [centre[0] as f32, centre[1] as f32, 0.0];
    let mut sorts: [Vec<(u8, f32, usize)>; 3] = Default::default();
    for (i, t) in things.iter().enumerate() {
        let far = t.sort == SeenSort::Aircraft || t.sort == SeenSort::Boat && t.moves;
        let (away, had) = (on_the_map(t.at, eye), had(t));
        let (from, until) = seen_from(t.sort, t.moves, true);
        let stands_there = !far && !t.moves && t.sort != SeenSort::Person;
        if away > if had { until } else { from }
            || !far && (t.at[2] - eye[2]).abs() > HIGH_M
            || stands_there && on_the_map(t.at, centre) > f32::from(stands)
        {
            continue;
        }
        // (Aircraft before what sails; what goes, what is parked, what is moored.)
        let (which, first) = match t.sort {
            SeenSort::Person => (2, 0),
            SeenSort::Aircraft => (0, 0),
            SeenSort::Boat if t.moves => (0, 1),
            SeenSort::Car if t.moves => (1, 0),
            SeenSort::Car => (1, 1),
            SeenSort::Boat => (1, 2),
        };
        sorts[which].push((first, away - if had { HAD_NEARER_M } else { 0.0 }, i));
    }
    let (mut all, mut whole) = (Vec::new(), [f32::INFINITY; 4]);
    let vehicles = vehicles.saturating_sub(sorts[0].len().min(aircraft));
    for (mut of, most) in sorts.into_iter().zip([aircraft, vehicles, people]) {
        of.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        for (.., i) in of.split_off(of.len().min(most)) {
            let until = &mut whole[things[i].sort as usize];
            *until = until.min(on_the_map(things[i].at, eye));
        }
        all.extend(of.into_iter().map(|(.., i)| i));
    }
    (all, whole)
}

// ---- The host's line ----

/// What the host's line may take, in bytes a second for all guests: today's to begin with and never less.
const LINE_MOST: f32 = 250_000.0;
/// It gives more by this much a second while it is used and nothing is lost, and gives back this much at once.
const LINE_GROWS: f32 = 1.15;
const LINE_YIELDS: f32 = 0.6;
/// After it had to it does not grow for so long.
const LINE_RESTS_MS: u64 = 10_000;

/// What the session knows of the line: there and back in milliseconds, and how many of the guests' places came and were
/// lost since it began.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LineNow {
    pub(crate) rtt_ms: Option<u32>,
    pub(crate) came: u64,
    pub(crate) lost: u64,
}

#[derive(Debug)]
struct Line {
    most: f32,
    now: LineNow,
    was: LineNow,
    /// The shortest way there and back lately.
    best_ms: f32,
    rests_until_ms: u64,
}

impl Default for Line {
    fn default() -> Self {
        let none = LineNow::default();
        Self { most: LINE_BYTES, now: none, was: none, best_ms: 0.0, rests_until_ms: 0 }
    }
}

impl Line {
    /// Once a second: how much there may be from now on, with `a_second` bytes said in the last.
    fn follow(&mut self, a_second: f32, now_ms: u64) -> f32 {
        let (came, lost) = (self.now.came.saturating_sub(self.was.came), self.now.lost.saturating_sub(self.was.lost));
        self.was = self.now;
        // (Not known: it is as it was.)
        let Some(rtt) = self.now.rtt_ms.map(|ms| ms as f32) else { return self.most };
        self.best_ms = if self.best_ms == 0.0 { rtt } else { (self.best_ms * 1.01 + 0.1).min(rtt) };
        let is_full = lost >= 3 && lost * 25 > came || rtt > self.best_ms * 1.5 + 25.0;
        if is_full {
            self.most = (self.most * LINE_YIELDS).max(LINE_BYTES);
            self.rests_until_ms = now_ms + LINE_RESTS_MS;
        } else if a_second > self.most * 0.6 && now_ms >= self.rests_until_ms {
            self.most = (self.most * LINE_GROWS).min(LINE_MOST);
        }
        self.most
    }
}

// ---- A guest's table ----

/// Vehicles and people, the title's own and all of ours: from the first on nothing far is made any more, and under the
/// second it is again.
const TABLE_FULL: [u32; 2] = [550, 450];
const TABLE_AGAIN: [u32; 2] = [520, 420];
/// This near to the guest one of the host's is made all the same, and none goes that is this near to any player.
const TABLE_NEAR_M: f32 = 60.0;
/// So many go at a look.
const TABLE_GOES: usize = 6;

/// Whether nothing far is made, of vehicles and of people.
static TABLE_HOLDS: Mutex<[bool; 2]> = Mutex::new([false; 2]);

fn holds_back(did: bool, taken: u32, which: usize) -> bool {
    taken >= TABLE_FULL[which] || did && taken >= TABLE_AGAIN[which]
}

/// How many vehicles and people there are in the title's tables.
fn table_has(base: u64, rvas: &RvaTable) -> [u32; 2] {
    [rvas.vehicle_pool, rvas.ped_pool].map(|pool| census_room(base, rvas, pool).0)
}

/// What the title's scripts hold has a table of its own, of 400 places, and the title ends when that is full. Cars of ours
/// take none; people may. From the second on none of those is made, however near, and from the first on nothing at all; both
/// are again under [`HELD_AGAIN`].
const HELD_FULL: [u32; 2] = [340, 300];
const HELD_AGAIN: u32 = 270;

/// Whether nothing at all is made, of vehicles and of people, for what scripts hold.
static HELD_STOPS: Mutex<[bool; 2]> = Mutex::new([false; 2]);

fn held_stops(base: u64, rvas: &RvaTable) -> [bool; 2] {
    let held = held_by_scripts(base, rvas).unwrap_or(0);
    let mut stops = HELD_STOPS.lock().unwrap_or_else(|e| e.into_inner());
    let now: [bool; 2] = std::array::from_fn(|i| held >= HELD_FULL[i] || stops[i] && held >= HELD_AGAIN);
    if now != *stops {
        let what = match now {
            [false, false] => "the host's are made as before",
            [false, true] => "none of the host's people is made",
            _ => "nothing of the host's is made",
        };
        tracing::warn!("online: scripts hold {held} entities here, of 400 there is room for: {what} (again under {HELD_AGAIN})");
    }
    *stops = now;
    now
}

/// Whether people who are made here take places among what scripts hold, a place each: how many there were of both when it
/// began, and whether the log has it.
#[derive(Debug, Default)]
struct PeopleHeld {
    from: Option<(usize, u32)>,
    said: bool,
}

static PEOPLE_HELD: Mutex<PeopleHeld> = Mutex::new(PeopleHeld { from: None, said: false });
/// It takes so many more people to tell.
const PEOPLE_TO_TELL: usize = 20;

impl PeopleHeld {
    /// With `people` of the host's here and `held` held: how many of both came since, the first time that it shows.
    fn shows(&mut self, people: usize, held: u32) -> Option<(usize, u32)> {
        let Some((few, least)) = self.from.filter(|(few, _)| people >= *few) else {
            self.from = Some((people, held));
            return None;
        };
        let (more, places) = (people - few, held.saturating_sub(least));
        let shows = !self.said && more >= PEOPLE_TO_TELL && places as usize * 10 >= more * 7;
        self.said |= shows;
        shows.then_some((more, places))
    }
}

/// What is held back: what is far, for the title's tables, and all there is, for what scripts hold; of vehicles and people.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HeldBack {
    far: [bool; 2],
    all: [bool; 2],
}

/// Whether one that is to be made waits until there is room.
fn waits_for_room(slot: &CoopWorldSyncSlot, holds: HeldBack, player: [f32; 3]) -> bool {
    let which = usize::from(!slot.is_veh);
    holds.all[which] || !slot.is_mission && holds.far[which] && on_the_map(slot.target_pos, player) > TABLE_NEAR_M
}

/// Before the host's are made at an update: whether anything is held back now. The log has it when that begins and ends.
fn the_table(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) -> HeldBack {
    let all = held_stops(base, rvas);
    let people = slots.iter().filter(|s| !s.is_veh && s.ent_ptr > 0x10000).count();
    let shows = |held| PEOPLE_HELD.lock().unwrap_or_else(|e| e.into_inner()).shows(people, held);
    if let Some((more, places)) = held_by_scripts(base, rvas).and_then(shows) {
        tracing::warn!("online: with {more} more of the host's people here scripts hold {places} entities more: a place each");
    }
    let taken = table_has(base, rvas);
    let mut holds = TABLE_HOLDS.lock().unwrap_or_else(|e| e.into_inner());
    let now: [bool; 2] = std::array::from_fn(|i| holds_back(holds[i], taken[i], i));
    for (i, what) in ["vehicles", "people"].into_iter().enumerate().filter(|(i, _)| now[*i] != holds[*i]) {
        let waits = slots.iter().filter(|s| usize::from(!s.is_veh) == i && s.ent_ptr <= 0x10000 && waits_for_room(s, HeldBack { far: now, all }, player));
        let away: Vec<f32> = waits.map(|s| on_the_map(s.target_pos, player)).collect();
        let nearest = away.iter().copied().fold(f32::INFINITY, f32::min);
        if now[i] {
            tracing::info!(
                "online: this game has {} {what}: {} of the host's wait, the nearest {nearest:.0} m away, until there are fewer than {}",
                taken[i], away.len(), TABLE_AGAIN[i],
            );
        } else {
            tracing::info!("online: this game has {} {what} again: the host's are made as before", taken[i]);
        }
    }
    *holds = now;
    HeldBack { far: now, all }
}

/// In which order the host's go when there are too many: moored boats, then what is parked, and people who stand; each from
/// the farthest in, by a hundred metres, and there what the camera does not show first.
fn goes_first(is_boat: bool, away: f32, in_sight: bool) -> (u8, i32, bool, i32) {
    (u8::from(!(is_boat && away > 100.0)), -(away / 100.0) as i32, in_sight, -(away * 10.0) as i32)
}

/// Now and then: when this game has too many vehicles or people, those of the host's that are seen least are given up. Their
/// places in `slots` stay, to be made again when there is room. Never one that goes, that is near a player or used by one,
/// or that is of a mission. `mine`: this player's vehicle, and the last one.
fn let_go_of_the_far(
    base: u64,
    rvas: &RvaTable,
    slots: &mut [CoopWorldSyncSlot],
    players: &[[f32; 3]],
    mine: [u64; 2],
    player: [f32; 3],
) -> Vec<u64> {
    let taken = table_has(base, rvas);
    let camera = trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead));
    let in_sight = |at: [f32; 3]| {
        camera.is_some_and(|(eye, ahead)| {
            let way: [f32; 3] = std::array::from_fn(|i| at[i] - eye[i]);
            (0..3).map(|i| way[i] * ahead[i]).sum::<f32>() > 0.5 * dist3m(way, [0.0; 3])
        })
    };
    let mut gone = Vec::new();
    for which in 0..2 {
        let over = (taken[which].saturating_sub(TABLE_FULL[which]) as usize).min(TABLE_GOES);
        if over == 0 {
            continue;
        }
        let mut may: Vec<((u8, i32, bool, i32), usize)> = Vec::new();
        for (i, s) in slots.iter().enumerate().filter(|(_, s)| usize::from(!s.is_veh) == which && s.ent_ptr > 0x10000) {
            let stands = near(s.last_vel, [0.0; 3], 0.3) && s.veh_flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER == 0;
            let away = on_the_map(s.target_pos, player);
            let is_near = away <= TABLE_NEAR_M || players.iter().any(|p| near(*p, s.target_pos, TABLE_NEAR_M));
            if s.is_mission || !stands || is_near || mine.contains(&s.ent_ptr) {
                continue;
            }
            let used = if s.is_veh {
                read_veh_driver_ped_safe(base, rvas, s.ent_ptr).is_some() || is_somebodys(base, rvas, s.ent_ptr)
            } else {
                is_held(s.ent_ptr) || who_lies().iter().any(|f| f.ped == s.ent_ptr)
            };
            if !used {
                let boat = s.is_veh && matches!(read_vehicle_type(s.ent_ptr, rvas), Some(9..=11));
                may.push((goes_first(boat, away, in_sight(s.target_pos)), i));
            }
        }
        may.sort_unstable();
        for (_, i) in may.into_iter().take(over) {
            crate::meter::went(slots[i].is_veh, slots[i].net_id, crate::meter::Why::NoRoom);
            gone.push(std::mem::take(&mut slots[i].ent_ptr));
        }
    }
    gone
}

/// How many vehicles and people of a host's this game has room for besides its own: `here` of them are here already.
fn room_for_all(base: u64, rvas: &RvaTable, here: [usize; 2], part: f32) -> (usize, usize) {
    let taken = table_has(base, rvas);
    // (Each of the host's keeps a script's handle: never more than three quarters of those, with what the title has.)
    let handles = handles_taken(base, rvas).map_or(1_000, |(taken, room)| {
        (room as usize * 3 / 4).saturating_sub((taken as usize).saturating_sub(here[0] + here[1]))
    });
    let room = |i: usize| (TABLE_FULL[i] as usize).saturating_sub((taken[i] as usize).saturating_sub(here[i]));
    // (And as if each of the host's people took a place among what scripts hold.)
    let held = held_by_scripts(base, rvas).unwrap_or(0) as usize;
    let more = |i: usize| here[i] + (HELD_FULL[i] as usize).saturating_sub(held);
    let vehicles = room(0).min(VEHICLES_OF_ALL).min(if held < HELD_FULL[0] as usize { usize::MAX } else { here[0] });
    let people = room(1).min(PEOPLE_OF_ALL).min(more(1));
    let part = part.min(handles as f32 / (vehicles + people).max(1) as f32);
    ((vehicles as f32 * part) as usize, (people as f32 * part) as usize)
}

/// What of the host's world is here, by how far it is, and how full this game's tables are: a line every ten seconds.
fn say_what_is_shown(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) {
    static SAID_MS: AtomicU64 = AtomicU64::new(0);
    let now_ms = hook_monotonic_ms();
    if now_ms.saturating_sub(SAID_MS.load(Ordering::Relaxed)) < WORLD_SAID_MS || !crate::coop::leonida_named_by_the_host() {
        return;
    }
    SAID_MS.store(now_ms, Ordering::Relaxed);
    let mut rings = WORLD_SORTS.map(Sort::new);
    let mut waits = 0;
    for s in slots {
        if s.ent_ptr <= 0x10000 {
            waits += 1;
            continue;
        }
        let which = match (s.is_veh, near(s.last_vel, [0.0; 3], 0.3)) {
            (false, _) => 3,
            (true, _) if matches!(read_vehicle_type(s.ent_ptr, rvas), Some(1 | 5 | 6 | 9..=11)) => 2,
            (true, stands) => usize::from(stands),
        };
        rings[which].away_m.push(on_the_map(s.target_pos, player));
    }
    let [vehicles, people] = [rvas.vehicle_pool, rvas.ped_pool].map(|pool| census_room(base, rvas, pool));
    tracing::info!(
        "online, the host's world as it is here: {}; {waits} not made yet (0-50/50-100/100-150/150-300/300-600 m/beyond); \
         this game has {} of {} vehicles and {} of {} people in all",
        rings.map(|r| r.says()).join(", "), vehicles.0, vehicles.1, people.0, people.1,
    );
}

const WORLD_SAID_MS: u64 = 10_000;
const WORLD_SORTS: [&str; 4] = ["cars that go", "that stand", "aircraft and boats", "people"];

/// The same at the host's: what each guest was told.
fn say_what_is_told(views: &mut Views, guests: &[crate::coop::FarGuest], now_ms: u64) {
    if now_ms.saturating_sub(views.said_ms) < WORLD_SAID_MS {
        return;
    }
    views.said_ms = now_ms;
    for (view, guest) in views.of.iter().filter_map(|v| Some((v, guests.iter().find(|g| g.id == v.guest)?))) {
        let mut rings = WORLD_SORTS.map(Sort::new);
        for told in view.told.values() {
            let Some(word) = told.word else { continue };
            let which = match told.sort {
                SeenSort::Person => 3,
                SeenSort::Aircraft | SeenSort::Boat => 2,
                SeenSort::Car => usize::from(near(word.vel, [0.0; 3], 0.3)),
            };
            rings[which].away_m.push(on_the_map(word.pos, guest.at));
        }
        tracing::info!(
            "online, the world as player {:08x} is told of it: {} (0-50/50-100/100-150/150-300/300-600 m/beyond); at most \
             {:.0} kB a second for all",
            view.guest, rings.map(|r| r.says()).join(", "), views.line.most / 1_000.0,
        );
    }
}

/// Where nothing of the guest's own is to park: around which point, and how far. Where the host's list has all, around the
/// host as far as it says; where some of it was left out, around the guest as far as it was not.
fn nothing_parks_where(player: [f32; 3], (centre, stands): ([f32; 2], f32), told_until: f32) -> ([f32; 3], f32) {
    let centre = [centre[0], centre[1], player[2]];
    let apart = on_the_map(centre, player);
    if told_until >= stands + apart { (centre, stands) } else { (player, told_until.min((stands - apart).max(0.0))) }
}

#[cfg(test)]
mod leonida_all_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HOST: [f32; 3] = [1_000.0, 1_000.0, 20.0];
    const ROOM: (usize, usize) = (VEHICLES_OF_ALL, PEOPLE_OF_ALL);
    const RINGS: [(f32, f32); 6] =
        [(2.0, 50.0), (50.0, 100.0), (100.0, 150.0), (150.0, 300.0), (300.0, 600.0), (600.0, 1_500.0)];

    /// A street as it was counted in the real game on 23 December 2026: cars that go, parked ones, boats at their moorings
    /// and people, by ring.
    pub(super) const COUNTED: [(SeenSort, bool, [usize; 6]); 4] = [
        (SeenSort::Car, true, [8, 8, 3, 16, 0, 0]),
        (SeenSort::Car, false, [12, 53, 52, 116, 19, 0]),
        (SeenSort::Boat, false, [1, 16, 10, 60, 9, 27]),
        (SeenSort::Person, false, [59, 94, 53, 8, 1, 1]),
    ];

    fn street() -> Vec<SeenThing> {
        let mut dice = 77u64;
        let mut roll = move || {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut all = Vec::new();
        for (sort, moves, rings) in COUNTED {
            for ((from, to), n) in RINGS.into_iter().zip(rings) {
                for _ in 0..n {
                    let (away, turn) = (from + (to - from) * roll(), std::f32::consts::TAU * roll());
                    let at = [HOST[0] + away * turn.cos(), HOST[1] + away * turn.sin(), HOST[2]];
                    let number = all.len() as u32 + 1;
                    all.push(SeenThing { entity: 0x10_0000 + u64::from(number), number, sort, at, moves });
                }
            }
        }
        all
    }

    /// How many of each of [`COUNTED`] are among the chosen.
    fn of_each(things: &[SeenThing], chosen: &[usize]) -> [usize; 4] {
        COUNTED.map(|(sort, moves, _)| chosen.iter().filter(|i| (things[**i].sort, things[**i].moves) == (sort, moves)).count())
    }

    /// Beside the host a guest has every car, every boat within 600 m and everybody in the street.
    #[test]
    fn beside_the_host_a_guest_has_all_that_the_host_has() {
        let things = street();
        let (chosen, whole) = all_for(&things, HOST, stands_within(HOST, HOST), |_| false, ROOM, AIRCRAFT_MOST);
        assert_eq!(of_each(&things, &chosen), [35, 252, 96, 214]);
        assert_eq!(whole, [f32::INFINITY; 4], "nothing was left out");
        // As it was before.
        let most = Most { cars: CARS_MOST, people: PEOPLE_FOR_ONE, aircraft: AIRCRAFT_MOST };
        let (before, _) = chosen_for(&things, HOST, true, |_| false, most);
        assert!(before.len() < 210, "{:?}", of_each(&things, &before));
    }

    /// Two hundred and forty parked cars: sixty at a time, the nearest first, three times over and then rarely; and one that
    /// drives off is told at once.
    #[test]
    fn a_street_of_parked_cars_comes_a_few_at_a_time_and_is_said_once() {
        let t = title();
        t.player(HOST);
        let cars: Vec<u64> = (0..240).map(|i| t.make(Kind::Vehicle, [HOST[0] + 5.0 + 2.0 * i as f32, HOST[1], HOST[2]])).collect();
        cars.iter().for_each(|car| fake_title::set_model(*car, 11));
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 900, all: Some(ROOM) };
        let mut views = Views { load: 1.0, ..Views::default() };
        let mut said: Vec<(u64, Vec<u32>)> = Vec::new();
        for ms in (1_000..41_000).step_by(100) {
            if ms % 200 == 0 {
                views.look(BASE, &t.table, HOST, &not);
                views.choose(&guest, HOST, ms, &not);
            }
            if ms == 40_000 {
                fake_title::set_place(cars[200], [HOST[0] + 405.0, HOST[1] + 3.0, HOST[2]]);
            }
            let news = views.news(BASE, &t.table, &guest, ms);
            said.push((ms, news.cars.iter().map(|c| c.net_id).collect()));
        }
        let first: Vec<&Vec<u32>> = said.iter().map(|s| &s.1).filter(|of| !of.is_empty()).take(4).collect();
        for (i, of) in first.iter().enumerate().take(1) {
            let nearest: Vec<u32> = cars[i * 60..(i + 1) * 60].iter().map(|car| fake_title::number(*car)).collect();
            assert!(of.len() == 60 && nearest.iter().all(|n| of.contains(n)), "{of:?}");
        }
        assert!(said.iter().filter(|s| s.0 < 2_000).flat_map(|s| &s.1).collect::<std::collections::BTreeSet<_>>().len() == 240);
        let times = |car: usize, from: u64, to: u64| {
            let number = fake_title::number(cars[car]);
            said.iter().filter(|s| (from..to).contains(&s.0)).flat_map(|s| &s.1).filter(|n| **n == number).count()
        };
        assert!((100..240).step_by(7).all(|car| times(car, 0, 6_000) == 3 && times(car, 6_000, 40_000) <= 2));
        assert!(times(200, 40_000, 41_000) >= 1, "it was put elsewhere");
    }

    /// With less room what goes is told first, then what is parked by how far it is, and the boats last.
    #[test]
    fn what_goes_comes_first_then_the_parked_and_the_moored_last() {
        let things = street();
        let with = |vehicles, people| {
            let (chosen, whole) = all_for(&things, HOST, stands_within(HOST, HOST), |_| false, (vehicles, people), AIRCRAFT_MOST);
            (of_each(&things, &chosen), chosen, whole)
        };
        let (of, _, whole) = with(300, 400);
        assert_eq!(of, [35, 252, 13, 214]);
        assert!(whole[SeenSort::Car as usize] == f32::INFINITY && whole[SeenSort::Boat as usize] < 100.0);
        let (of, chosen, whole) = with(100, 50);
        assert_eq!(of, [35, 65, 0, 50]);
        let until = whole[SeenSort::Car as usize];
        let parked = |t: &&SeenThing| t.sort == SeenSort::Car && !t.moves;
        let nearer = things.iter().filter(parked).filter(|t| on_the_map(t.at, HOST) < until).count();
        let told = chosen.iter().filter(|i| parked(&&things[**i])).count();
        assert_eq!((nearer, told), (65, 65), "the nearest, and no hole among them");
    }

    /// What stands is the host's within one circle and the guest's own out of it, for the two sides alike.
    #[test]
    fn what_is_parked_is_either_the_hosts_or_the_guests_own() {
        let things = street();
        for apart in [0.0, 60.0, 120.0, 200.0, 235.0] {
            let eye = [HOST[0] + apart, HOST[1], HOST[2]];
            let (centre, stands) = stands_within(HOST, eye);
            let (chosen, whole) = all_for(&things, eye, (centre, stands), |_| false, ROOM, AIRCRAFT_MOST);
            let told = ([centre[0] as f32, centre[1] as f32], f32::from(stands));
            let (point, far) = nothing_parks_where(eye, told, seen_from(SeenSort::Car, false, true).1.min(whole[2]));
            for (i, t) in things.iter().enumerate().filter(|(_, t)| t.sort == SeenSort::Car && !t.moves) {
                let cleared = on_the_map(t.at, point) <= far;
                assert_eq!(chosen.contains(&i), cleared, "{apart} m apart: {t:?}");
            }
            assert!(stands >= 300 && (apart > 0.0 || stands == 600));
        }
        // Some were left out: around the guest, and no further than those that were told.
        assert_eq!(nothing_parks_where(HOST, ([1_000.0, 1_000.0], 600.0), 140.0), (HOST, 140.0));
    }

    /// The line is given more while it is used and nothing is lost, and less at once when it is full.
    #[test]
    fn the_line_grows_while_it_carries_and_yields_at_once() {
        let mut line = Line::default();
        let mut came = 0;
        let mut second = |line: &mut Line, s: u64, rtt, lost: u64, bytes: f32| {
            came += 30;
            line.now = LineNow { rtt_ms: rtt, came, lost: line.was.lost + lost };
            line.follow(bytes, s * 1_000)
        };
        // Not known, or not used: today's.
        (0..5).for_each(|s| assert_eq!(second(&mut line, s, None, 0, 60_000.0), LINE_BYTES));
        (5..9).for_each(|s| assert_eq!(second(&mut line, s, Some(40), 0, 20_000.0), LINE_BYTES));
        let mut most = LINE_BYTES;
        for s in 10..30 {
            // (A little more or less there and back, and one lost now and then.)
            most = second(&mut line, s, Some(40 + (s % 4) as u32 * 5), u64::from(s % 7 == 0), most);
        }
        assert_eq!(most, LINE_MOST);
        let less = second(&mut line, 31, Some(140), 0, most);
        assert_eq!(less, LINE_MOST * LINE_YIELDS);
        assert_eq!(second(&mut line, 32, Some(40), 0, less), less, "and not more again at once");
        let less = second(&mut line, 33, Some(40), 6, less);
        assert!(less < LINE_MOST * 0.4);
        // A line that is full whatever is said: as much as ever.
        (34..60).for_each(|s| assert!(second(&mut line, s, Some(300), 9, 60_000.0) >= LINE_BYTES));
        assert_eq!(line.most, LINE_BYTES);
    }

    fn slot(net_id: u32, is_veh: bool, entity: u64, x: f32) -> CoopWorldSyncSlot {
        let mut slot = leonida_streets_tests::slot(net_id, [HOST[0] + x, HOST[1], HOST[2]]);
        (slot.is_veh, slot.ent_ptr) = (is_veh, entity);
        slot
    }

    /// From 550 vehicles on, whoever made them, nothing far is made; under 520 it is again, and not between the two.
    #[test]
    fn a_table_that_is_nearly_full_is_left_alone_until_there_is_room() {
        let mut holds = [false; 2];
        let mut steps = Vec::new();
        for taken in [519, 549, 550, 551, 540, 521, 520, 519, 530, 549, 550] {
            holds[0] = holds_back(holds[0], taken, 0);
            steps.push(holds[0]);
        }
        assert_eq!(steps, [false, false, true, true, true, true, true, false, false, false, true]);
        assert!(holds_back(false, 450, 1) && holds_back(true, 420, 1) && !holds_back(true, 419, 1) && !holds_back(false, 449, 1));
        let holds = HeldBack { far: holds, ..HeldBack::default() };
        let (far, close, person) = (slot(1, true, 0, 90.0), slot(2, true, 0, 50.0), slot(3, false, 0, 90.0));
        assert!(waits_for_room(&far, holds, HOST) && !waits_for_room(&close, holds, HOST) && !waits_for_room(&person, holds, HOST));
        assert!(!waits_for_room(&CoopWorldSyncSlot { is_mission: true, ..far }, holds, HOST));
    }

    /// What scripts hold is read as well: no person is made from 300 places on and nothing from 340 on, however near and
    /// whoever it is; and all are again under 270.
    #[test]
    fn what_scripts_hold_stops_what_is_made_before_its_table_is_full() {
        let mut t = title();
        t.has_what_scripts_hold();
        let slots = [slot(1, true, 0, 9.0), slot(2, false, 0, 9.0), CoopWorldSyncSlot { is_mission: true, ..slot(3, false, 0, 9.0) }];
        let mut waits = |held: u32| {
            fake_title::set_held_by_scripts(held);
            let holds = the_table(BASE, &t.table, &slots, HOST);
            slots.each_ref().map(|s| waits_for_room(s, holds, HOST))
        };
        assert_eq!(waits(46), [false; 3]);
        assert_eq!(waits(299), [false; 3]);
        assert_eq!(waits(300), [false, true, true]);
        assert_eq!(waits(339), [false, true, true]);
        assert_eq!(waits(340), [true; 3]);
        assert_eq!(waits(270), [true; 3]);
        assert_eq!(waits(269), [false; 3]);
        // The host is asked for no more people than there are places for, nor for any more drivers.
        t.table.leonida_set_rva("script_handles", 0);
        let mut room = |held| {
            fake_title::set_held_by_scripts(held);
            room_for_all(BASE, &t.table, [100, 50], 1.0)
        };
        assert_eq!((room(46), room(280), room(300)), ((540, 304), (540, 70), (540, 50)));
        assert_eq!(room(345), (100, 50));
        fake_title::set_held_by_scripts(310);
        let mut car = [slot(1, true, t.make(Kind::Vehicle, HOST), 9.0)];
        car[0].veh_flags = crate::coop::WORLD_ENT_FLAG_HAS_DRIVER;
        assert_eq!(drivers_wanted(BASE, &t.table, &car, HOST, |_| true).most, 0);
        fake_title::set_held_by_scripts(40);
        assert!(drivers_wanted(BASE, &t.table, &car, HOST, |_| true).most > 0);
    }

    /// People who take a place each among what scripts hold are found by that, once; those who take none are not.
    #[test]
    fn people_who_take_a_place_each_are_said_once() {
        let told = |places: fn(usize) -> u32| {
            let mut watch = PeopleHeld::default();
            let all: Vec<_> = (0..200).filter_map(|people| watch.shows(people, 45 + places(people))).collect();
            all
        };
        assert_eq!(told(|people| people as u32), [(20, 20)]);
        assert_eq!(told(|people| (people % 7) as u32), []);
    }

    /// The real table is counted, the title's own in it; what goes is what stands farthest, the boats first, and never one
    /// that goes, that is near anybody, that a player uses or that a mission has.
    #[test]
    fn when_there_are_too_many_the_farthest_that_stand_go() {
        let mut t = title();
        t.table.model_info_veh_type = 0x100;
        t.player(HOST);
        let make = |x: f32, kind: u8| {
            let one = t.make(Kind::Vehicle, [HOST[0] + x, HOST[1], HOST[2]]);
            fake_title::set_model(one, 11 + u64::from(kind));
            let model = trainer::safe_read::<u64>((one + 0x20) as usize).unwrap();
            assert!(trainer::safe_write::<u8>((model + 0x100) as usize, kind));
            one
        };
        let kinds = [(500.0, 0), (420.0, 0), (320.0, 0), (180.0, 9), (30.0, 0), (560.0, 0), (570.0, 0), (580.0, 0), (590.0, 0)];
        let mut slots: Vec<CoopWorldSyncSlot> =
            kinds.iter().enumerate().map(|(i, (x, kind))| slot(i as u32 + 1, true, make(*x, *kind), *x)).collect();
        slots[5].last_vel = [9.0, 0.0, 0.0];
        slots[6].is_mission = true;
        // (Another player stands beside the eighth, and the ninth is this player's last one.)
        let (other, mine) = ([HOST[0] + 585.0, HOST[1] + 20.0, HOST[2]], [0, slots[8].ent_ptr]);
        slots[8].target_pos = [HOST[0] + 400.0, HOST[1] + 400.0, HOST[2]];
        let mut look = |taken: u32| {
            fake_title::set_taken(&t.table, true, taken);
            let gone = let_go_of_the_far(BASE, &t.table, &mut slots, &[other], mine, HOST);
            let which: Vec<u32> = slots.iter().filter(|s| s.ent_ptr == 0).map(|s| s.net_id).collect();
            (gone.len(), which)
        };
        assert_eq!(look(550), (0, vec![]));
        assert_eq!(look(551), (1, vec![4]), "the boat");
        assert_eq!(look(552), (2, vec![1, 2, 4]), "then the farthest");
        assert_eq!(look(690), (1, vec![1, 2, 3, 4]), "and nothing else, however many there are");
    }

    /// The room a guest says is what its real table leaves, theirs and the title's together never over 550 and 450.
    #[test]
    fn the_room_said_leaves_the_title_its_own() {
        let mut t = title();
        fake_title::set_taken(&t.table, true, 480);
        fake_title::set_taken(&t.table, false, 300);
        // (The tests' title has room for four hundred handles, of which a quarter is left to it.)
        let (vehicles, people) = room_for_all(BASE, &t.table, [380, 215], 1.0);
        assert!((290..=300).contains(&(vehicles + people)) && vehicles > people, "{vehicles} {people}");
        t.table.leonida_set_rva("script_handles", 0);
        assert_eq!(room_for_all(BASE, &t.table, [380, 215], 1.0), (450, 365));
        assert_eq!(room_for_all(BASE, &t.table, [380, 215], 0.5), (225, 182));
        assert_eq!(room_for_all(BASE, &t.table, [0, 0], 1.0), (70, 150));
        fake_title::set_taken(&t.table, true, 650);
        assert_eq!(room_for_all(BASE, &t.table, [0, 0], 1.0).0, 0);
    }
}
