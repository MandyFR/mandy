// All that the host has around a guest: included into `hook.rs`. Written for Leonida.
//
// A guest was told of 120 cars and 60 people at the most, parked cars from 170 m and people from 150 m. A street of the
// real game has 35 cars that go, 250 parked, 120 boats and 220 people around its player, as far as 300 m and a few to
// 600 m: two who stood beside each other did not see the same street. Now a guest whose game says that it takes all
// (`RoomPacket::all`) has all of it: what goes first, then what is parked by how far it is, then the moored boats.
//
// The guest's own parked cars are out of the way as far as the host sees any, 600 m around the host, and there only: past
// that their title parks its own ([`park_beyond_the_hosts`]).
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

/// How far from the host what stands is the host's: as far as its title parks any that its player could see.
const STANDS_M: u16 = 600;
/// So much wider is the circle in which nothing of the guest's own parks, and so far may the host be from its middle before
/// it is given anew: whichever way the host drives, the guest's own are gone before the host's come there.
const CIRCLE_FOLLOWS_M: f32 = 40.0;

/// Around which point of the map, and how far, what stands is the host's.
fn stands_within(host: [f32; 3]) -> ([i32; 2], u16) {
    ([host[0] as i32, host[1] as i32], STANDS_M)
}

/// The same for a guest whose own street goes on beside the host's (`leonida_edge.rs`): as far as the host's game parks
/// many. Beyond that it had 19 of 252, and the guest would drive through a street without a car at its side.
fn stands_for(host: [f32; 3], keeps_its_own: bool) -> ([i32; 2], u16) {
    let (centre, stands) = stands_within(host);
    (centre, if keeps_its_own { CARS_GO_M as u16 } else { stands })
}

/// While the streets are the host's the guest's title makes nothing of its own, and that went for parked cars too, wherever
/// they were: past the host's circle there was not one. As long as the title has the order that nothing parks within that
/// circle, it parks its own beyond it again.
fn park_beyond_the_hosts(base: u64, rvas: &RvaTable) {
    if parked_cars_stay() || !the_hosts_circle_is_clear(base, rvas) {
        return;
    }
    let as_asked = f32::from_bits(VEH_DENSITY_BITS.load(Ordering::Relaxed));
    for rva in [rvas.veh_parked_density_frame, rvas.veh_parked_density_persist].into_iter().filter(|rva| *rva != 0) {
        let _ = trainer::safe_write::<f32>((base + rva) as usize, as_asked);
    }
}

/// Whether the title has the order that keeps the guest's own parked cars out of all of the circle that is the host's.
fn the_hosts_circle_is_clear(base: u64, rvas: &RvaTable) -> bool {
    let Some(([x, y], stands)) = crate::coop::leonida_told_all().filter(|_| crate::coop::leonida_named_by_the_host()) else {
        return false;
    };
    let ours = *NOTHING_PARKED.lock().unwrap_or_else(|e| e.into_inner());
    ours.is_some_and(|(point, far)| {
        stands > 0.0 && on_the_map(point, [x, y, 0.0]) + stands <= far + 1.0 && order_stands(base, rvas, (point, far))
    })
}

/// [`chosen_for`], for a guest that takes all and has room for so many vehicles and people.
fn all_for(
    things: &[SeenThing],
    eye: [f32; 3],
    (centre, stands): ([i32; 2], u16),
    had: impl Fn(&SeenThing) -> bool,
    comes_first: impl Fn(&SeenThing) -> bool,
    (vehicles, people): (usize, usize),
    aircraft: usize,
) -> (Vec<usize>, [f32; 4]) {
    let centre = [centre[0] as f32, centre[1] as f32, 0.0];
    let mut sorts: [Vec<(u8, f32, usize)>; 3] = Default::default();
    let mut pinned_there = [0; 3];
    for (i, t) in things.iter().enumerate() {
        let far = t.sort == SeenSort::Aircraft || t.sort == SeenSort::Boat && t.moves;
        let (away, had, pinned) = (on_the_map(t.at, eye), had(t), comes_first(t));
        let (from, until) = seen_from(t.sort, t.moves, true);
        let stands_there = !far && !t.moves && t.sort != SeenSort::Person;
        let out_of_reach = away > if had { until } else { from }
            || !far && (t.at[2] - eye[2]).abs() > HIGH_M
            || stands_there && on_the_map(t.at, centre) > f32::from(stands);
        if out_of_reach && !pinned {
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
        // (Beside somebody who plays, or held by one: before all, and whatever there is room for.)
        let first = if pinned { 0 } else { first + 1 };
        pinned_there[which] += usize::from(pinned);
        sorts[which].push((first, away - if had { HAD_NEARER_M } else { 0.0 }, i));
    }
    let (mut all, mut whole) = (Vec::new(), [f32::INFINITY; 4]);
    let vehicles = vehicles.saturating_sub(sorts[0].len().min(aircraft));
    for ((mut of, most), pinned) in sorts.into_iter().zip([aircraft, vehicles, people]).zip(pinned_there) {
        let most = most.max(pinned);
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

/// What the session knows of the line: there and back in milliseconds, and how many of the guests' places came and were
/// lost since it began.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LineNow {
    pub(crate) rtt_ms: Option<u32>,
    pub(crate) came: u64,
    pub(crate) lost: u64,
    /// Whether it is full by what the guests say came (`leonida_heard_net.rs`); `None`: one of them does not say it.
    pub(crate) guests_say: Option<bool>,
}

/// The line has no most of its own: it is as wide as it carries.
#[derive(Debug, Default)]
struct Line {
    now: LineNow,
    was: LineNow,
    /// The shortest way there and back lately, in milliseconds.
    best_ms: f32,
}

impl Line {
    /// Once a second: whether it is full. What the host sends waits in its line first, and the way there and back grows by
    /// it; what is lost of the guests' own places, more than one in twenty-five, says it only of the other way.
    fn is_full(&mut self) -> bool {
        let is_late = self.now.rtt_ms.is_some_and(|ms| {
            let ms = ms as f32;
            self.best_ms = if self.best_ms == 0.0 { ms } else { (self.best_ms * 1.01 + 0.1).min(ms) };
            ms > self.best_ms * 1.5 + 25.0
        });
        let (came, lost) = (self.now.came.saturating_sub(self.was.came), self.now.lost.saturating_sub(self.was.lost));
        self.was = self.now;
        // (By the guests' word of what the host sent, before what is seen of the other way.)
        self.now.guests_say.unwrap_or(is_late || lost >= 3 && lost * 25 > came)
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

/// How many vehicles and people there are in the title's tables: as many as make nothing far be made, of one that cannot be
/// read. (None were taken to be there then, and there was room for everything.)
fn table_has(base: u64, rvas: &RvaTable) -> [u32; 2] {
    let of = |pool: u64, which: usize| match census_room(base, rvas, pool) {
        (_, 0) => cannot_be_read(which, TABLE_FULL[which]),
        (taken, _) => taken,
    };
    [of(rvas.vehicle_pool, 0), of(rvas.ped_pool, 1)]
}

/// How many entities the title's scripts hold; so many that no more people are made, if that cannot be read.
fn held_now(base: u64, rvas: &RvaTable) -> u32 {
    if rvas.g_script_entity_ext_pool == 0 {
        return 0;
    }
    held_by_scripts(base, rvas).unwrap_or_else(|| cannot_be_read(2, HELD_FULL[1]))
}

/// One of the title's tables says nothing: the log has it once, and it counts for `so_many`.
fn cannot_be_read(which: usize, so_many: u32) -> u32 {
    static SAID: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];
    if !SAID[which].swap(true, Ordering::Relaxed) {
        let what = ["vehicles", "people", "what scripts hold"][which];
        tracing::warn!("online: the title's table of {what} cannot be read: it is taken to have {so_many}, and little is made");
    }
    so_many
}

/// What the title's scripts hold has a table of its own, of 400 places, and the title ends when that is full. Cars of ours
/// take none; people may. From the second on none of those is made, however near, and from the first on nothing at all; both
/// are again under [`HELD_AGAIN`].
const HELD_FULL: [u32; 2] = [340, 300];
const HELD_AGAIN: u32 = 270;

/// Whether nothing at all is made, of vehicles and of people, for what scripts hold.
static HELD_STOPS: Mutex<[bool; 2]> = Mutex::new([false; 2]);

fn held_stops(base: u64, rvas: &RvaTable) -> [bool; 2] {
    let held = held_now(base, rvas);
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

/// Whether it was seen that people made here take a place each among what scripts hold.
fn people_take_places() -> bool {
    PEOPLE_HELD.lock().unwrap_or_else(|e| e.into_inner()).said
}

/// What is held back: what is far, for the title's tables, and all there is, for what scripts hold; of vehicles and people.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HeldBack {
    far: [bool; 2],
    all: [bool; 2],
    /// For want of a place among those the title has for what is made here (`leonida_places.rs`).
    no_place: NoPlace,
}

/// Whether one that is to be made waits until there is room. `on_foot`: who of those on foot has a place, if that is known
/// one by one (`leonida_walkers.rs`).
fn waits_for_room(slot: &CoopWorldSyncSlot, holds: HeldBack, on_foot: Option<&[u32]>, player: [f32; 3]) -> bool {
    let which = usize::from(!slot.is_veh);
    let no_place = match on_foot.filter(|_| !slot.is_veh && !slot.is_mission && !is_seen_first(slot, player)) {
        Some(who) => holds.no_place.any[1] || who.binary_search(&slot.net_id).is_err(),
        None => holds.no_place.holds(slot, player),
    };
    holds.all[which]
        || no_place
        || !slot.is_mission && holds.far[which] && on_the_map(slot.target_pos, player) > TABLE_NEAR_M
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
        let waits = slots.iter().filter(|s| usize::from(!s.is_veh) == i && s.ent_ptr <= 0x10000 && waits_for_room(s, HeldBack { far: now, all, ..HeldBack::default() }, None, player));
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
    HeldBack { far: now, all, no_place: who_waits_for_a_place(base, rvas) }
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
        // (And people for what scripts hold, if they are seen to take places there.)
        let held = if which == 1 && people_take_places() { held_now(base, rvas).saturating_sub(HELD_FULL[0]) } else { 0 };
        let too_many = taken[which].saturating_sub(TABLE_FULL[which]).max(held) as usize;
        let give_up = places_to_give_up(base, rvas, which);
        let over = too_many.max(give_up).min(TABLE_GOES);
        if which == 1 && too_many == 0 && walkers_by_view() {
            // (Who is seen least goes, for want of places or for somebody who is seen more: `leonida_walkers.rs`.)
            let may = |s: &CoopWorldSyncSlot| {
                !s.is_mission
                    && !is_pinned(s.net_id)
                    && !players.iter().any(|p| near(*p, s.target_pos, WALKER_NEAR_M))
                    && !a_mission_has_it(rvas, s.ent_ptr)
                    && !is_after_a_player(s.net_id)
                    && !is_held(s.ent_ptr)
                    && who_lies().iter().all(|f| f.ped != s.ent_ptr)
            };
            let go = who_goes_on_foot(base, rvas, slots, player, may, over);
            gave_up_their_places(1, go.len());
            for i in go {
                gives_up_its_place(rvas, 1, slots[i].ent_ptr);
                crate::meter::went(false, slots[i].net_id, crate::meter::Why::NoRoom);
                gone.push(std::mem::take(&mut slots[i].ent_ptr));
            }
            continue;
        }
        if over == 0 {
            continue;
        }
        let mut may: Vec<((u8, i32, bool, i32), usize)> = Vec::new();
        for (i, s) in slots.iter().enumerate().filter(|(_, s)| usize::from(!s.is_veh) == which && s.ent_ptr > 0x10000) {
            let stands = near(s.last_vel, [0.0; 3], 0.3) && s.veh_flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER == 0;
            let away = on_the_map(s.target_pos, player);
            let is_near = away <= TABLE_NEAR_M || players.iter().any(|p| near(*p, s.target_pos, TABLE_NEAR_M));
            // (For a place alone, before anything is too much, nothing goes before the player's eyes: `leonida_places.rs`.)
            let is_looked_at = too_many == 0 && away <= SEEN_STAYS_M && in_sight(s.target_pos);
            // (And somebody who walks, if nobody sees it: two hundred of them had all the places, and nobody was at a wheel.)
            let walks_off = !s.is_veh && give_up > 0 && !in_sight(s.target_pos);
            if s.is_mission || !(stands || walks_off) || is_near || is_looked_at || mine.contains(&s.ent_ptr) || is_pinned(s.net_id) {
                continue;
            }
            if places_are_shared_out() && (a_mission_has_it(rvas, s.ent_ptr) || !s.is_veh && is_after_a_player(s.net_id)) {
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
        if give_up > 0 {
            gave_up_their_places(which, may.len().min(over));
        }
        for (_, i) in may.into_iter().take(over) {
            gives_up_its_place(rvas, which, slots[i].ent_ptr);
            crate::meter::went(slots[i].is_veh, slots[i].net_id, crate::meter::Why::NoRoom);
            gone.push(std::mem::take(&mut slots[i].ent_ptr));
        }
    }
    gone
}

/// How many vehicles and people of a host's this game has room for besides its own: `here` of them are here already.
fn room_for_all(base: u64, rvas: &RvaTable, here: [usize; 2]) -> (usize, usize) {
    let taken = table_has(base, rvas);
    // (Each of the host's keeps a script's handle: never more than three quarters of those, with what the title has.)
    let handles = handles_taken(base, rvas).map_or(1_000, |(taken, room)| {
        (room as usize * 3 / 4).saturating_sub((taken as usize).saturating_sub(here[0] + here[1]))
    });
    let room = |i: usize| (TABLE_FULL[i] as usize).saturating_sub((taken[i] as usize).saturating_sub(here[i]));
    // (And as if each of the host's people took a place among what scripts hold.)
    let held = held_now(base, rvas) as usize;
    let more = |i: usize| here[i] + (HELD_FULL[i] as usize).saturating_sub(held);
    let vehicles = room(0).min(VEHICLES_OF_ALL).min(if held < HELD_FULL[0] as usize { usize::MAX } else { here[0] });
    let people = room(1).min(PEOPLE_OF_ALL).min(more(1));
    let part = (handles as f32 / (vehicles + people).max(1) as f32).min(1.0);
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
         this game has {} of {} vehicles and {} of {} people in all; {}",
        rings.map(|r| r.says()).join(", "), vehicles.0, vehicles.1, people.0, people.1, say_places(base, rvas, slots, player),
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
            "online, the world as player {:08x} is told of it: {} (0-50/50-100/100-150/150-300/300-600 m/beyond); what is \
             far {:.1} times less often than ever; {}",
            view.guest, rings.map(|r| r.says()).join(", "), views.slow, crate::coop::leonida_what_they_heard(view.guest),
        );
    }
}

/// Where nothing of the guest's own is to park: around which point, and how far. Where the host's list has all, around the
/// host as far as it says; where some of it was left out, around the guest as far as it was not.
fn nothing_parks_where(player: [f32; 3], (centre, stands): ([f32; 2], f32), told_until: f32) -> ([f32; 3], f32) {
    let centre = [centre[0], centre[1], player[2]];
    let apart = on_the_map(centre, player);
    // (What is farther than a guest is told of anything is not seen by them.)
    let all = seen_from(SeenSort::Car, false, true).1;
    if told_until >= (stands + apart).min(all) {
        (centre, stands + CIRCLE_FOLLOWS_M)
    } else {
        (player, told_until.min((stands - apart).max(0.0)))
    }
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
        let (chosen, whole) = all_for(&things, HOST, stands_within(HOST), |_| false, |_| false, ROOM, AIRCRAFT_MOST);
        assert_eq!(of_each(&things, &chosen), [35, 252, 96, 214]);
        assert_eq!(whole, [f32::INFINITY; 4], "nothing was left out");
        // As it was before.
        let most = Most { cars: CARS_MOST, people: PEOPLE_FOR_ONE, aircraft: AIRCRAFT_MOST };
        let (before, _) = chosen_for(&things, HOST, true, |_| false, |_| false, most);
        assert!(before.len() < 210, "{:?}", of_each(&things, &before));
    }

    /// Two hundred and forty parked cars: a few at each picture, the nearest first, a few times over and then rarely; and one that
    /// drives off is told at once.
    #[test]
    fn a_street_of_parked_cars_comes_a_few_at_a_time_and_is_said_once() {
        let t = title();
        t.player(HOST);
        let cars: Vec<u64> = (0..240).map(|i| t.make(Kind::Vehicle, [HOST[0] + 5.0 + 2.0 * i as f32, HOST[1], HOST[2]])).collect();
        cars.iter().for_each(|car| fake_title::set_model(*car, 11));
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 900, all: Some(ROOM) };
        let mut side = HostSide::new();
        let mut said: Vec<(u64, Vec<u32>)> = Vec::new();
        for ms in (1_000..41_000u64).step_by(33) {
            if (39_990..40_023).contains(&ms) {
                fake_title::set_place(cars[200], [HOST[0] + 405.0, HOST[1] + 3.0, HOST[2]]);
            }
            let news = side.picture(&t.table, HOST, &not, &[guest], ms).remove(0);
            said.push((ms, news.cars.iter().map(|c| c.net_id).collect()));
        }
        let first = said.iter().map(|s| &s.1).find(|of| !of.is_empty()).unwrap();
        let nearest: Vec<u32> = cars[..60].iter().map(|car| fake_title::number(*car)).collect();
        assert!(first.len() <= FIRST_AT_ONCE && first.iter().all(|n| nearest.contains(n)), "{first:?}");
        assert!(said.iter().filter(|s| s.0 < 2_000).flat_map(|s| &s.1).collect::<std::collections::BTreeSet<_>>().len() == 240);
        let times = |car: usize, from: u64, to: u64| {
            let number = fake_title::number(cars[car]);
            said.iter().filter(|s| (from..to).contains(&s.0)).flat_map(|s| &s.1).filter(|n| **n == number).count()
        };
        let over = 1 + SAID_AGAIN_AFTER_MS.len();
        assert!((100..240).step_by(7).all(|car| times(car, 0, 6_000) == over && times(car, 6_000, 39_990) <= 2));
        assert!(times(200, 39_990, 40_030) == 1, "it was put elsewhere");
    }

    /// The session was in use when a parked car, somebody and the list were to be said: all of it is said at the next step,
    /// and not a third of a second later, or a second for the list.
    #[test]
    fn what_did_not_go_out_is_said_at_the_next_step() {
        let t = title();
        t.player(HOST);
        for (kind, model, x) in [(Kind::Vehicle, 11, 20.0), (Kind::Ped, 14, 25.0)] {
            fake_title::set_model(t.make(kind, [HOST[0] + x, HOST[1], HOST[2]]), model);
        }
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 900, all: Some(ROOM) };
        let mut side = HostSide::new();
        for ms in [900, 933, 966] {
            let picture = side.look(&t.table, HOST, &not, &[guest], ms);
            side.views.take(&picture);
        }
        let at = |ms: u64| Glance { now_ms: ms, host: HOST, players: vec![HOST], ..Glance::default() };
        side.views.choose(&guest, &at(1_000));
        let said = |news: &crate::coop::StreetNews| (news.cars.len(), news.people.len(), news.states.len(), news.named.is_some());
        let first = side.views.news(&guest, &at(1_000));
        assert_eq!(said(&first), (1, 1, 1, true));
        side.views.was_not_said(guest.id, &first);
        assert_eq!(said(&side.views.news(&guest, &at(1_033))), (1, 1, 1, true));
        assert_eq!(said(&side.views.news(&guest, &at(1_066))), (0, 0, 0, false), "it went out");
    }

    /// Six hundred things around a host whose game hitches again and again, who walks along the parked cars with a guest
    /// behind; one word in thirty is lost, and one step in fifty finds the session in use. In three minutes nobody goes at the
    /// guest's but who went at the host's, and nobody comes there but who came.
    #[test]
    fn nobody_goes_at_the_guests_but_who_went_at_the_hosts() {
        let t = title();
        t.player(HOST);
        let mut dice = 4_711u64;
        let mut roll = move |most: f32| {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 40) as f32 / (1u64 << 24) as f32 * most
        };
        let mut make = |kind, model, x: f32, y: f32| {
            let one = t.make(kind, [HOST[0] + x, HOST[1] + y, HOST[2]]);
            fake_title::set_model(one, model);
            one
        };
        // Two rows of parked cars along the way they walk, others in the streets around, and people.
        let mut parked: Vec<u64> = (0..120).map(|i| make(Kind::Vehicle, 11, (i / 2) as f32 * 6.0, if i % 2 == 0 { 1.2 } else { -1.2 })).collect();
        parked.extend((0..160).map(|_| make(Kind::Vehicle, 11, 20.0 + roll(460.0), 20.0 + roll(300.0))));
        let mut goes: Vec<u64> = (0..60).map(|_| make(Kind::Vehicle, 12, roll(250.0), 10.0 + roll(200.0))).collect();
        (0..260).for_each(|_| _ = make(Kind::Ped, 14, roll(260.0), 5.0 + roll(100.0)));
        let mut side = HostSide::new();
        let (mut there, mut made, mut gone) = (std::collections::BTreeSet::<u32>::new(), 0usize, 0usize);
        let (mut came, mut went, mut slowest) = (600usize, 0usize, 1.0f32);
        for (step, ms) in (1_000..181_000u64).step_by(100).enumerate() {
            let s = step as f32 / 10.0;
            for (i, car) in goes.iter().enumerate() {
                let is = fake_title::place(*car);
                let speed = if (step / 80 + i) % 2 == 0 { 11.0 } else { -11.0 };
                fake_title::set_place(*car, [is[0] + speed * 0.1, is[1], is[2]]);
                fake_title::set_speed_of(*car, [speed, 0.0, 0.0]);
            }
            // Every second one is taken away by the title, and one comes.
            if step % 10 == 9 && step < 1_750 {
                fake_title::remove(goes.remove(0));
                goes.push(make(Kind::Vehicle, 12, roll(250.0), 10.0 + roll(200.0)));
                (came, went) = (came + 1, went + 1);
            }
            let host = [HOST[0] + 1.4 * s, HOST[1], HOST[2]];
            let eye = [host[0] - 8.0, host[1], host[2]];
            let not = NotTold {
                vehicles: &[], people: &[], places: &[(host, 2.6), (eye, 2.6)], models: &[], own_model: 5, driven: &[],
            };
            let guest = crate::coop::FarGuest { id: 9, at: eye, room: 900, all: Some(ROOM) };
            side.views.weigh(if (step / 100) % 4 == 3 { 9_000.0 } else { 600.0 }, ms);
            slowest = slowest.max(side.views.slow);
            let news = side.picture(&t.table, host, &not, &[guest], ms).remove(0);
            if step % 50 == 49 {
                side.views.was_not_said(guest.id, &news);
                continue;
            }
            for word in news.cars.iter().chain(&news.people).filter(|_| roll(30.0) >= 1.0) {
                made += usize::from(there.insert(word.net_id));
            }
            if let Some((cars, people, _)) = news.named.filter(|_| roll(30.0) >= 1.0) {
                let before = there.len();
                there.retain(|id| cars.contains(id) || people.contains(id));
                gone += before - there.len();
            }
        }
        assert!(slowest > 2.0, "the host's game hitched: {slowest}");
        assert_eq!((made, gone, there.len()), (came, went, 600));
    }

    /// Everything that goes is said at every picture of the host's game, near and far, on foot, on wheels and in the air; one
    /// that stands is not. A stop is said at that very picture and twice again, a start at the first picture of it.
    #[test]
    fn what_goes_is_said_at_every_picture() {
        let mut t = title();
        t.table.model_info_veh_type = 0x100;
        t.player(HOST);
        let mut make = |kind, model, x: f32| {
            let one = t.make(kind, [HOST[0] + x, HOST[1], HOST[2]]);
            fake_title::set_model(one, model);
            one
        };
        let [near_car, far_car, walks, flies, parked] = [
            make(Kind::Vehicle, 11, 20.0), make(Kind::Vehicle, 12, 500.0), make(Kind::Ped, 13, 180.0),
            make(Kind::Vehicle, 14, 1_500.0), make(Kind::Vehicle, 15, 30.0),
        ];
        let kind = trainer::safe_read::<u64>((flies + 0x20) as usize).unwrap();
        assert!(trainer::safe_write::<u8>((kind + 0x100) as usize, 1));
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 900, all: Some(ROOM) };
        let mut side = HostSide::new();
        let mut said: Vec<(u64, u32, bool)> = Vec::new();
        let speeds = [(near_car, 14.0), (far_car, 9.0), (walks, 1.2), (flies, 70.0)];
        for ms in (1_000..9_000u64).step_by(25) {
            // The near one stops at a light from 4 to 7 s.
            let stops = (4_000..7_000).contains(&ms);
            for (one, mps) in speeds {
                let mps = if one == near_car && stops { 0.0 } else { mps };
                let is = fake_title::place(one);
                fake_title::set_place(one, [is[0], is[1] + mps * 0.025, is[2]]);
                fake_title::set_speed_of(one, [0.0, mps, 0.0]);
            }
            if ms == 7_500 {
                side.views.slow = SLOWEST;
            }
            let news = side.picture(&t.table, HOST, &not, &[guest], ms).remove(0);
            said.extend(news.cars.iter().chain(&news.people).map(|w| (ms, w.net_id, near(w.vel, [0.0; 3], 0.0))));
        }
        let of = |one: u64, from: u64, to: u64| -> Vec<(u64, bool)> {
            let its = said.iter().filter(|s| s.1 == fake_title::number(one) && (from..to).contains(&s.0));
            its.map(|s| (s.0, s.2)).collect()
        };
        for one in [near_car, far_car, walks, flies] {
            assert_eq!(of(one, 2_000, 4_000).len(), 80, "at each of eighty pictures");
        }
        assert!(of(parked, 1_000, 9_000).len() <= 9);
        assert_eq!(of(near_car, 4_000, 7_000), [4_000, 4_050, 4_150, 4_350, 4_750, 5_500].map(|ms| (ms, true)));
        assert_eq!(of(near_car, 7_000, 7_050), [(7_000, false), (7_025, false)]);
        // The host's game labours: what is near goes on at every picture, what is far ten times a second.
        assert_eq!(of(near_car, 7_500, 8_500).len(), 40);
        assert!((10..=13).contains(&of(far_car, 7_500, 8_500).len()), "{}", of(far_car, 7_500, 8_500).len());
    }

    /// The host opens the pause menu, in which its game goes on and its world does not, for two seconds; and later its game
    /// hangs for three. Everything that went stands meanwhile, once told, and nobody goes off the list; then it goes on, at
    /// the very picture, on wheels, on foot and out of the physics.
    #[test]
    fn a_host_that_is_held_or_hangs_loses_nobody() {
        let t = title();
        t.player(HOST);
        let mut make = |kind, model, x: f32| {
            let one = t.make(kind, [HOST[0] + x, HOST[1], HOST[2]]);
            fake_title::set_model(one, model);
            one
        };
        let [drives, walks, far] = [make(Kind::Vehicle, 11, 20.0), make(Kind::Ped, 13, 25.0), make(Kind::Vehicle, 12, 250.0)];
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HOST, room: 900, all: Some(ROOM) };
        let mut side = HostSide::new();
        let (mut said, mut lists): (Vec<(u64, u32, f32, f32)>, Vec<(u64, usize)>) = Default::default();
        let mut ms = 1_000u64;
        while ms < 14_000 {
            let held = (4_000..6_000).contains(&ms);
            for (one, mps) in [(drives, 14.0), (walks, 1.4), (far, 11.0)] {
                let is = fake_title::place(one);
                if !held {
                    fake_title::set_place(one, [is[0], is[1] + mps * 0.025, is[2]]);
                }
                // (One so far off is not in the physics: it has no speed there.)
                fake_title::set_speed_of(one, [0.0, if one == far { 0.0 } else { mps }, 0.0]);
            }
            let news = side.picture(&t.table, HOST, &not, &[guest], ms).remove(0);
            said.extend(news.cars.iter().chain(&news.people).map(|w| (ms, w.net_id, w.pos[1], w.vel[1])));
            lists.extend(news.named.map(|(cars, people, _)| (ms, cars.len() + people.len())));
            ms += if ms == 9_000 { 3_000 } else { 25 };
        }
        assert!(lists.iter().filter(|l| l.0 > 2_500).all(|l| l.1 == 3), "{lists:?}");
        for one in [drives, walks, far] {
            let of = |from: u64, to: u64| said.iter().filter(move |s| s.1 == fake_title::number(one) && (from..to).contains(&s.0));
            let stops: Vec<u64> = of(3_900, 6_000).filter(|s| s.3 == 0.0).map(|s| s.0).collect();
            assert!((5..=6).contains(&stops.len()) && (4_150..4_350).contains(&stops[0]), "{stops:?}");
            let goes_on = of(6_000, 7_000).find(|s| s.3 != 0.0).unwrap().0;
            assert!(goes_on <= if one == far { 6_125 } else { 6_025 }, "{goes_on}");
            // After the three seconds: at the first picture, as fast as before.
            let (before, after) = (of(8_900, 9_001).last().unwrap(), of(12_000, 12_050).next().unwrap());
            assert!((after.3 - before.3).abs() < 1.5 && after.0 == 12_000, "{before:?} {after:?}");
        }
    }

    /// Whoever stands within 25 m of somebody who plays is on the list whatever room there is, before all that goes; and so
    /// is one beside another player, out of this one's reach.
    #[test]
    fn who_is_beside_a_player_is_told_before_all_and_always() {
        let things = street();
        let far_player = [HOST[0] + 900.0, HOST[1], HOST[2]];
        let mut all = things.clone();
        let beside = |i: u32, x: f32, sort| SeenThing { entity: 9_000 + u64::from(i), number: 9_000 + i, sort, at: [HOST[0] + x, HOST[1], HOST[2]], moves: false };
        all.push(beside(1, 905.0, SeenSort::Person));
        all.push(beside(2, 895.0, SeenSort::Car));
        let first = |t: &SeenThing| [HOST, far_player].iter().any(|p| near(*p, t.at, BESIDE_M));
        let due: Vec<u32> = all.iter().filter(|t| first(t)).map(|t| t.number).collect();
        assert!(due.len() > 20, "{}", due.len());
        for room in [(0, 0), (10, 5), ROOM] {
            let (chosen, _) = all_for(&all, HOST, stands_within(HOST), |_| false, first, room, AIRCRAFT_MOST);
            let told: Vec<u32> = chosen.iter().map(|i| all[*i].number).collect();
            assert!(due.iter().all(|n| told.contains(n)), "{room:?}");
        }
    }

    /// With less room what goes is told first, then what is parked by how far it is, and the boats last.
    #[test]
    fn what_goes_comes_first_then_the_parked_and_the_moored_last() {
        let things = street();
        let with = |vehicles, people| {
            let (chosen, whole) = all_for(&things, HOST, stands_within(HOST), |_| false, |_| false, (vehicles, people), AIRCRAFT_MOST);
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

    /// The host drives through a town with a car parked every 25 m, and back again, and the guest behind, up to 230 m; the
    /// guest's title parks its own wherever it may, and takes ten away at a look. Nowhere is the host's and the guest's own
    /// in one place, whichever way the edge at 600 m goes over it; and within 350 m of the guest nothing of their own comes.
    #[test]
    fn what_is_parked_is_either_the_hosts_or_the_guests_own() {
        let places: Vec<[f32; 3]> = (0..90i32).flat_map(|x| (0..56i32).map(move |y| [x as f32 * 25.0, y as f32 * 25.0, 20.0])).collect();
        let along = |s: f32| [1_100.0 + 380.0 * (s / 19.0).sin(), 700.0 + 25.0 * (s / 7.0).cos(), 20.0];
        let mut own = vec![false; places.len()];
        let (mut order, mut most, mut near_ones) = (None::<([f32; 3], f32)>, 0, 0);
        let (mut own_there, mut hosts_there) = (0, 0);
        for step in 0..2_400 {
            let s = step as f32 / 10.0;
            let (host, eye) = (along(s), along((s - 9.0).max(0.0)));
            assert!(on_the_map(host, eye) < 235.0);
            let (centre, stands) = stands_within(host);
            let told_all = ([centre[0] as f32, centre[1] as f32], f32::from(stands));
            let (point, far) = nothing_parks_where(eye, told_all, seen_from(SeenSort::Car, false, true).1);
            // (As `nothing_parked_around` follows it.)
            if order.is_none_or(|(was, _)| on_the_map(was, point) > CIRCLE_FOLLOWS_M - 5.0) {
                order = Some((point, far));
            }
            let (from, wide) = order.unwrap();
            assert!(on_the_map(from, host) + f32::from(stands) <= wide + 1.0, "the order has all of the circle");
            let mut goes = 10;
            for (place, own) in places.iter().zip(&mut own) {
                let (away, is_the_hosts) = (on_the_map(*place, eye), on_the_map(*place, host) <= f32::from(stands));
                let may = on_the_map(*place, from) > wide;
                // Its title parks one where it may, as far as it parks any; and forgets it farther off.
                if !*own && may && away < 640.0 {
                    *own = true;
                    near_ones += usize::from(step > 0 && away < 350.0);
                }
                let taken = *own && !may && goes > 0;
                goes -= usize::from(taken);
                *own &= !taken && away < 700.0;
                most = most.max(usize::from(*own && is_the_hosts && away <= 600.0));
                (own_there, hosts_there) = (own_there + usize::from(*own), hosts_there + usize::from(is_the_hosts));
            }
        }
        assert_eq!((most, near_ones), (0, 0));
        assert!(own_there > 10_000 && hosts_there > 10_000, "{own_there} {hosts_there}");
        // Some were left out: around the guest, and no further than those that were told.
        assert_eq!(nothing_parks_where(HOST, ([1_000.0, 1_000.0], 600.0), 140.0), (HOST, 140.0));
    }

    /// The guest's title parks cars again while the order for the host's circle stands, and not a picture longer.
    #[test]
    fn the_guests_title_parks_beyond_the_hosts_circle_and_only_while_it_is_clear() {
        let mut t = title();
        let me = t.player(HOST);
        let kept: &'static mut [f32; 2] = Box::leak(Box::new([0.0; 2]));
        let place: [u64; 2] = std::array::from_fn(|i| &raw const kept[i] as u64 - BASE);
        (t.table.veh_traffic_density_frame, t.table.veh_parked_density_frame) = (place[0], place[1]);
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[1], &[]);
        crate::coop::leonida_told_all_for_tests([HOST[0] as i32, HOST[1] as i32], STANDS_M);
        let parks = || {
            let _ = trainer::direct_set_veh_density(BASE, &t.table, 0.0);
            park_beyond_the_hosts(BASE, &t.table);
            place.map(|at| trainer::safe_read::<f32>((BASE + at) as usize).unwrap())
        };
        assert_eq!(parks(), [0.0, 0.0], "there is no order yet");
        let order = |x: f32| nothing_parked_around(BASE, &t.table, [HOST[0] + x, HOST[1], fake_title::place(me)[2]], 640.0);
        assert!(order(0.0));
        assert_eq!(parks(), [0.0, 1.0], "parked ones, and none that goes");
        // The host is farther on than the order reaches.
        crate::coop::leonida_told_all_for_tests([HOST[0] as i32 + 90, HOST[1] as i32], STANDS_M);
        assert_eq!(parks(), [0.0, 0.0]);
        assert!(order(90.0));
        assert_eq!(parks(), [0.0, 1.0]);
        cars_park_again(BASE, &t.table);
        assert_eq!(parks(), [0.0, 0.0]);
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_forget_named_for_tests();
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
        assert!(waits_for_room(&far, holds, None, HOST) && !waits_for_room(&close, holds, None, HOST) && !waits_for_room(&person, holds, None, HOST));
        assert!(!waits_for_room(&CoopWorldSyncSlot { is_mission: true, ..far }, holds, None, HOST));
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
            slots.each_ref().map(|s| waits_for_room(s, holds, None, HOST))
        };
        assert_eq!(waits(46), [false; 3]);
        assert_eq!(waits(299), [false; 3]);
        assert_eq!(waits(300), [false, true, true]);
        assert_eq!(waits(339), [false, true, true]);
        assert_eq!(waits(340), [true; 3]);
        assert_eq!(waits(270), [true; 3]);
        assert_eq!(waits(269), [false; 3]);
        // The host is asked for no more people than there are places for. Drivers come before the passers-by, and stop before
        // the cars do.
        t.table.leonida_set_rva("script_handles", 0);
        let mut room = |held| {
            fake_title::set_held_by_scripts(held);
            room_for_all(BASE, &t.table, [100, 50])
        };
        assert_eq!((room(46), room(280), room(300)), ((540, 304), (540, 70), (540, 50)));
        assert_eq!(room(345), (100, 50));
        fake_title::set_held_by_scripts(DRIVERS_HELD_FULL);
        let mut car = [slot(1, true, t.make(Kind::Vehicle, HOST), 9.0)];
        car[0].veh_flags = crate::coop::WORLD_ENT_FLAG_HAS_DRIVER;
        assert_eq!(drivers_wanted(BASE, &t.table, &car, HOST, |_| true).most, 0);
        fake_title::set_held_by_scripts(345);
        assert_eq!(held_stops(BASE, &t.table), [true; 2]);
        fake_title::set_held_by_scripts(310);
        assert_eq!(drivers_wanted(BASE, &t.table, &car, HOST, |_| true).most, 0, "nothing at all until it is under 270");
        for held in [40, 310] {
            fake_title::set_held_by_scripts(held);
            assert_eq!(drivers_wanted(BASE, &t.table, &car, HOST, |_| true).most, 1, "with {held}");
        }
    }

    /// A table of the title's that cannot be read has no room, where it had all.
    #[test]
    fn a_table_that_cannot_be_read_has_no_room() {
        let mut t = title();
        t.table.leonida_set_rva("script_handles", 0);
        let nowhere = t.table.object_pool + 48;
        assert!(room_for_all(BASE, &t.table, [100, 50]).0 > 400);
        (t.table.vehicle_pool, t.table.ped_pool) = (nowhere, nowhere);
        assert_eq!(table_has(BASE, &t.table), TABLE_FULL);
        assert_eq!(room_for_all(BASE, &t.table, [100, 50]), (100, 50));
        t.table.g_script_entity_ext_pool = nowhere;
        assert_eq!(held_now(BASE, &t.table), HELD_FULL[1]);
        assert_eq!(held_stops(BASE, &t.table), [false, true]);
        t.table.g_script_entity_ext_pool = 0;
        assert_eq!(held_stops(BASE, &t.table), [false; 2]);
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

    /// The title's own mission takes places among what scripts hold, and the title ends when there is none left: people of the
    /// host's who stand far off go, once it was seen that they take a place each.
    #[test]
    fn people_make_room_among_what_scripts_hold() {
        let mut t = title();
        t.has_what_scripts_hold();
        let person = |i: u32| {
            let x = 50.0 + 20.0 * i as f32;
            slot(i + 1, false, t.make(Kind::Ped, [HOST[0] + x, HOST[1], HOST[2]]), x)
        };
        let mut slots: Vec<CoopWorldSyncSlot> = (0..8).map(person).collect();
        let mut look = |held: u32| {
            fake_title::set_held_by_scripts(held);
            let_go_of_the_far(BASE, &t.table, &mut slots, &[], [0; 2], HOST).len()
        };
        let before = look(350);
        PEOPLE_HELD.lock().unwrap().said = true;
        let gone = [340, 342, 390].map(&mut look);
        PEOPLE_HELD.lock().unwrap().said = false;
        assert_eq!((before, gone), (0, [0, 2, 5]));
        assert!(slots[0].ent_ptr != 0, "never one who is near");
    }

    /// The room a guest says is what its real table leaves, theirs and the title's together never over 550 and 450.
    #[test]
    fn the_room_said_leaves_the_title_its_own() {
        let mut t = title();
        fake_title::set_taken(&t.table, true, 480);
        fake_title::set_taken(&t.table, false, 300);
        // (The tests' title has room for four hundred handles, of which a quarter is left to it.)
        let (vehicles, people) = room_for_all(BASE, &t.table, [380, 215]);
        assert!((290..=300).contains(&(vehicles + people)) && vehicles > people, "{vehicles} {people}");
        t.table.leonida_set_rva("script_handles", 0);
        assert_eq!(room_for_all(BASE, &t.table, [380, 215]), (450, 365));
        assert_eq!(room_for_all(BASE, &t.table, [0, 0]), (70, 150));
        fake_title::set_taken(&t.table, true, 650);
        assert_eq!(room_for_all(BASE, &t.table, [0, 0]).0, 0);
    }
}
