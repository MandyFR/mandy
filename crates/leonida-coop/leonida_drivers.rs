// Who sits in the host's cars: included into `hook.rs`. Written for Leonida.
//
// Every car of the host's that goes has a driver here, as far off as the car itself is told of: the only limit is the room
// the title has for people ([`drivers_there_may_be`]). It was the nearest 44 within 130 m before, and of those some had
// nobody: whom to put there was taken from the passers-by around, the engine knows an animal by the name of its model, and it
// has no names here. An animal has no part for a seat, so a gull that was asked to drive was refused, four times, and the
// car left alone for a minute. The title's own part for animals tells them now ([`is_an_animal`]).
//
// The host says who sits where, by model and clothes (`leonida_riders_net.rs`), its passengers too. Of a host that does not,
// a driver is one of the people around, and not the same for each car ([`Drivers::model_for`]).
//
// A car is not seen before its driver is in it ([`waits_for_its_driver`]), for as long as one is on the way and no longer
// than [`UNSEEN_MOST_MS`]. A driver who was refused is asked for again, another one if need be; one who got out is put back;
// and one goes with its car.

/// `LEONIDA_ONLINE_DRIVERS` says the most; without it there is none.
const DRIVERS_ASKED_MOST: usize = 400;
/// A car that has one already counts this much nearer: two that change places do not change drivers.
const DRIVER_HAD_NEARER_M: f32 = 25.0;
/// So many have a driver however much this game labours at the host's things.
const DRIVERS_LEAST: usize = 40;
/// Places of the title's for people that are left alone: its own passers-by, and what a script makes.
const PEOPLE_LEFT: usize = 40;
/// With so many entities held by scripts no driver is made: under what stops the cars.
const DRIVERS_HELD_FULL: u32 = 325;
/// So many different faces.
const FACES_MOST: usize = 12;
/// So many are asked for at a time. (The title makes one an update.)
const RIDERS_AT_ONCE: usize = 12;
/// Passengers are made out from this near, and let go this much further off.
const PASSENGERS_WITHIN_M: f32 = 120.0;
const PASSENGERS_UNTIL_M: f32 = 150.0;
const PASSENGERS_MOST: usize = 80;
/// A car just made is kept out of sight this long at the most for want of its driver, and not this near to the player, who
/// would run into nothing.
const UNSEEN_MOST_MS: u64 = 2_500;
const UNSEEN_FROM_M: f32 = 12.0;
/// Nor so many seconds before the two meet: at a hundred kilometres an hour each, those metres are a fifth of a second.
const UNSEEN_FROM_S: f32 = 1.5;
/// The host's own model for a seat is waited for this long, in updates; then it is somebody else.
const SAID_WAITS: u64 = 120;
/// And its word on a car, of a host that says who sits in them: it looks twice a second.
const WORD_WAITS: u64 = 40;
/// With a player this near to a car nobody is put back into it: they are at its door.
const AT_THE_DOOR_M: f32 = 8.0;
/// Whether each still sits is looked at this often, in updates.
const SITS_LOOKED_AT: u64 = 8;
const DRIVERS_SAID_MS: u64 = 10_000;

/// Ordinary people of the title's own, a driver of a taxi and two of a shop, for when there is nobody around to take the
/// looks of: a road through the swamp has no passers-by.
const ANYBODY: [u64; 3] = [0x672D_BB57_6A4C_4FB0, 0xBA44_DC4F_5F15_21FA, 0x424F_C7F7_2D73_6DD8];

fn drivers_asked() -> usize {
    static ASKED: OnceLock<usize> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let said = std::env::var("LEONIDA_ONLINE_DRIVERS").ok().and_then(|v| v.trim().parse::<usize>().ok());
        said.inspect(|n| tracing::info!("online: LEONIDA_ONLINE_DRIVERS={n}")).unwrap_or(DRIVERS_ASKED_MOST).min(DRIVERS_ASKED_MOST)
    })
}

/// One of the host's cars, and how far off it is: infinitely, if nobody drives it there.
#[derive(Clone, Copy, Debug)]
struct DrivenCar {
    net_id: u32,
    veh: u64,
    away: f32,
    /// It has one here.
    has: bool,
}

/// Of the host's cars those that are to have a driver here, the nearest first, and those that lose theirs.
fn who_has_a_driver(cars: &[DrivenCar], most: usize) -> (Vec<u32>, Vec<u64>) {
    let mut near: Vec<(f32, &DrivenCar)> = cars
        .iter()
        .filter(|c| c.away.is_finite())
        .map(|c| (if c.has { c.away - DRIVER_HAD_NEARER_M } else { c.away }, c))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(most);
    let to_have: Vec<u32> = near.into_iter().map(|(_, c)| c.net_id).collect();
    let those: std::collections::BTreeSet<u32> = to_have.iter().copied().collect();
    let lose = cars.iter().filter(|c| c.has && !those.contains(&c.net_id)).map(|c| c.veh).collect();
    (to_have, lose)
}

/// How many of them are nearer than `seen_m`: whom [`who_has_a_driver`] has first.
fn cars_seen_from_here(cars: &[DrivenCar], seen_m: f32) -> usize {
    cars.iter().filter(|c| if c.has { c.away - DRIVER_HAD_NEARER_M } else { c.away } <= seen_m).count()
}

/// What one update does about them.
#[derive(Debug, Default)]
struct Drivers {
    to_have: Vec<u32>,
    lose: Vec<u64>,
    most: usize,
    /// How many of the host's cars go.
    go: usize,
    /// How many passengers there may be besides.
    passengers: usize,
    /// Of whom there is one in this game now: passers-by who may drive.
    faces: Vec<u64>,
}

impl Drivers {
    /// Who sits in seat `who` ([`RiderWanted::who`]): always the same as long as the same people are around, and the next of
    /// them for each that the title would not have there.
    fn model_for(&self, who: u32, refused: u32) -> Option<u64> {
        let which = (who.wrapping_mul(0x9E37_79B9) >> 16) as usize + refused as usize;
        self.faces.get(which % self.faces.len().max(1)).copied()
    }
}

/// Who drives which car, from when one was first asked for, and when that was used last. The title takes some updates to
/// make somebody, and one made for another face than the one wanted by then is thrown away: the people around change all
/// the time, and there would be no driver at all.
static FACE_OF: Mutex<Vec<(u32, u64, u64)>> = Mutex::new(Vec::new());
/// Of which seat the title would not have who was asked for it, how many of them, and when last. The next one is somebody
/// else: it was the same again and again, whom the host said or the one of the people around whose turn it is.
static WOULD_NOT: Mutex<Vec<(u32, u32, u64)>> = Mutex::new(Vec::new());
/// The session is over.
pub(crate) fn leonida_forget_faces() {
    FACE_OF.lock().unwrap_or_else(|e| e.into_inner()).clear();
    WOULD_NOT.lock().unwrap_or_else(|e| e.into_inner()).clear();
    WAIT_FOR_DRIVERS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    SAID_WAIT.lock().unwrap_or_else(|e| e.into_inner()).clear();
    riders_awaited().clear();
}

/// In updates: a car that gets its driver back within this gets the same one.
const FACE_KEPT: u64 = 3_600;

/// The model of who sits in seat `who`, or what `other` finds when there is nobody around to take one from (0: nobody).
fn face_of(drivers: &Drivers, who: u32, tick: u64, other: impl FnOnce() -> u64) -> u64 {
    let mut faces = FACE_OF.lock().unwrap_or_else(|e| e.into_inner());
    faces.retain(|f| tick.saturating_sub(f.2) < FACE_KEPT);
    if let Some(one) = faces.iter_mut().find(|f| f.0 == who) {
        one.2 = tick;
        return one.1;
    }
    let model = drivers.model_for(who, refused_there(who, tick)).unwrap_or_else(other);
    if model != 0 {
        faces.push((who, model, tick));
    }
    model
}

/// How many the title would not have in seat `who`, as long as the last of them is not long ago.
fn refused_there(who: u32, tick: u64) -> u32 {
    let mut all = WOULD_NOT.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|r| tick.saturating_sub(r.2) < FACE_KEPT);
    all.iter().find(|r| r.0 == who).map_or(0, |r| r.1)
}

/// That one would not sit: somebody else is asked.
fn somebody_else_for(who: u32, tick: u64) {
    FACE_OF.lock().unwrap_or_else(|e| e.into_inner()).retain(|f| f.0 != who);
    let mut all = WOULD_NOT.lock().unwrap_or_else(|e| e.into_inner());
    match all.iter_mut().find(|r| r.0 == who) {
        Some(r) => (r.1, r.2) = (r.1 + 1, tick),
        None => all.push((who, 1, tick)),
    }
}

/// How many there may be of `go` that are wanted: fewer when this game has little room for people, and fewer than all when
/// it labours at the host's things. `here` of them are here.
fn drivers_there_may_be(go: usize, here: usize, (taken, room): (u32, u32), part: f32) -> usize {
    go.min(DRIVERS_LEAST.max((go as f32 * part.clamp(0.0, 1.0)).ceil() as usize)).min(places_left(here, (taken, room)))
}

/// Places for people, those `here` counted in.
fn places_left(here: usize, (taken, room): (u32, u32)) -> usize {
    if room == 0 { usize::MAX } else { (here + room.saturating_sub(taken) as usize).saturating_sub(PEOPLE_LEFT) }
}

fn drivers_wanted(
    base: u64,
    rvas: &RvaTable,
    slots: &[CoopWorldSyncSlot],
    player: [f32; 3],
    may_drive: impl Fn(u64) -> bool,
) -> Drivers {
    let seated: Vec<u64> = COOP_WS_DRIVER_PEDS.try_lock().map(|all| all.iter().map(|d| d.1).collect()).unwrap_or_default();
    let is_wreck = |s: &&CoopWorldSyncSlot| s.is_veh && is_a_wreck_there(s);
    let wrecks: std::collections::BTreeSet<u32> = slots.iter().filter(is_wreck).map(|s| s.net_id).collect();
    // (The host's got out: so does the one here, wherever the car is.)
    let cars: Vec<DrivenCar> = slots
        .iter()
        .filter(|s| s.is_veh && s.ent_ptr > 0x10000)
        .map(|s| DrivenCar {
            net_id: s.net_id,
            veh: s.ent_ptr,
            away: if is_driven_there(s) { on_the_map(s.target_pos, player) } else { f32::INFINITY },
            has: seated.contains(&s.ent_ptr),
        })
        // (In a wreck there is nobody but who was in it when it blew up.)
        .map(|c| if !c.has && wrecks.contains(&c.net_id) { DrivenCar { away: f32::INFINITY, ..c } } else { c })
        // (Nor is anybody made for one of a model that seats nobody: `leonida_seats.rs`.)
        .map(|c| if !c.has && seats_nobody(read_entity_model_hash64(c.veh), hook_monotonic_ms()) { DrivenCar { away: f32::INFINITY, ..c } } else { c })
        .collect();
    let go = cars.iter().filter(|c| c.away.is_finite()).count();
    let part = BROUGHT.lock().unwrap_or_else(|e| e.into_inner()).part;
    let (people, held) = (census_room(base, rvas, rvas.ped_pool), held_stops(base, rvas));
    // (The passengers' places are the drivers' if it comes to that. Not counted, one place too few took all of them at once,
    // and at the next update there was room for all of them again.)
    let ride = passengers().len();
    let most = drivers_there_may_be(go, seated.len() + ride, people, part).min(drivers_asked());
    // (Nor does a driver take the last places of what scripts hold, from which on no car is made any more: `leonida_all.rs`. A
    // passer-by and a passenger stop before.)
    let scripts_hold = held_by_scripts(base, rvas);
    let full = held[0] || scripts_hold.is_some_and(|held| held >= DRIVERS_HELD_FULL);
    // (A mission of the title's own may need those places: as many go as there are too many, if they take any.)
    let over = scripts_hold.filter(|_| people_take_places()).map_or(0, |held| held.saturating_sub(DRIVERS_HELD_FULL) as usize);
    let most = if full { most.min(seated.len().saturating_sub(over.saturating_sub(ride))) } else { most };
    let passengers = match most == go {
        false => 0,
        true if held[1] => ride.saturating_sub(over),
        true => places_left(seated.len() + ride, people).saturating_sub(most).min(PASSENGERS_MOST),
    };
    // (Of the places the title has for people the drivers have theirs before the passengers: `leonida_places.rs`.)
    let (left, comes) = (places_for_people(base, rvas), riders_on_their_way());
    let here = (seated.len() + comes.0, ride + comes.1);
    let (most, passengers) = riders_there_may_be(left, how_many_leave(base, rvas, 1), (most, passengers), here);
    // (And the far ones none while somebody on foot waits for a place, who is seen where a driver is not: `leonida_walkers.rs`.)
    let most = if people_wait() { most.min(cars_seen_from_here(&cars, wheel_seen_m())) } else { most };
    let (to_have, lose) = who_has_a_driver(&cars, most);
    let mut faces: Vec<u64> = Vec::new();
    if to_have.len() > cars.iter().filter(|c| c.has).count() - lose.len() {
        for slot in slots.iter().filter(|s| !s.is_veh && s.ent_ptr > 0x10000 && !s.last_dead && !s.is_mission) {
            if faces.len() < FACES_MOST
                && !faces.contains(&slot.model_hash)
                && may_drive(slot.model_hash)
                && !is_an_animal(base, rvas, slot.ent_ptr)
            {
                faces.push(slot.model_hash);
            }
        }
        // (Slots come and go in any order.)
        faces.sort_unstable();
    }
    Drivers { to_have, lose, most, go, passengers, faces }
}

fn is_driven_there(slot: &CoopWorldSyncSlot) -> bool {
    slot.veh_flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER != 0
}

/// Whether one of the host's passers-by may stand for a driver: no animal, no player, nobody of a story, no police. (The
/// engine's names say so where it has any.)
fn is_an_ordinary_driver(rvas: &RvaTable, model: u64, own_model: u64, players: &[u64]) -> bool {
    use crate::names::PedSkinGroup::{Animal, LawAndService, Player, StoryMission};
    let (one, other) = (rvas.protag_model_hash_0, rvas.protag_model_hash_1);
    !should_exclude_world_sync_ped_model(model, false, one, other, own_model, players)
        && crate::names::lookup_ped(model).is_none_or(|entry| {
            !matches!(crate::names::classify_ped_entry(&entry, false), Animal | Player | StoryMission | LawAndService)
        })
}

/// What an update knows of a guest's game.
struct GuestNow<'a> {
    player: [f32; 3],
    ped: u64,
    vehicle: u64,
    own_model: u64,
    /// The other players' models, and what is theirs here.
    models: &'a [u64],
    others: &'a [u64],
    tick: u64,
    now_ms: u64,
}

/// The nearest person of this game's own whose looks who sits in seat `who` may have; or somebody of [`ANYBODY`], and only
/// them once the title would not have one there.
fn somebody_around(base: u64, rvas: &RvaTable, who: u32, now: &GuestNow<'_>) -> u64 {
    let refused = refused_there(who, now.tick);
    let around = trainer::find_nearby_entities_in_pool(base, rvas, rvas.ped_pool, now.player, 240.0, now.others, 48);
    let mut models = around.iter().filter(|(_, ped)| !is_an_animal(base, rvas, *ped) && !is_ped_dead_safe(base, rvas, *ped)).map(|(_, ped)| read_entity_model_hash64(*ped));
    models
        .find(|model| refused == 0 && *model != 0 && is_an_ordinary_driver(rvas, *model, now.own_model, now.models))
        .unwrap_or(ANYBODY[(who as usize + refused as usize) % ANYBODY.len()])
}

// ---- Seats ----

/// One who is to sit in a car of the host's.
#[derive(Clone, Copy, Debug)]
struct RiderWanted {
    net_id: u32,
    veh: u64,
    /// 0: the wheel.
    seat: u8,
    at: [f32; 3],
    heading: f32,
    /// By the host's word: what model, and what they wear.
    said: Option<(u64, u32)>,
}

impl RiderWanted {
    /// The creation's and the seating's key of this one. (The driver's is the one the engine tells harm by.)
    fn key(&self) -> u64 {
        coop_world_sync_spawn_key(self.net_id ^ 0x4000_0000) | u64::from(self.seat) << 40
    }

    /// Which seat of which car, for the choice of who sits there: the car's own number at the wheel.
    fn who(&self) -> u32 {
        self.net_id ^ u32::from(self.seat) << 24
    }
}

/// The passengers here: of which of the host's cars, the car here, the seat and the character.
static PASSENGERS: Mutex<Vec<(u32, u64, u8, u64)>> = Mutex::new(Vec::new());

fn passengers() -> std::sync::MutexGuard<'static, Vec<(u32, u64, u8, u64)>> {
    PASSENGERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// All of them, to be taken away.
fn take_passengers() -> Vec<u64> {
    passengers().drain(..).map(|p| p.3).collect()
}

/// Whether this character is one of them.
fn is_a_passenger(ped: u64) -> bool {
    passengers().iter().any(|p| p.3 == ped)
}

fn drivers_here() -> std::sync::MutexGuard<'static, Vec<(u32, u64, u64)>> {
    COOP_WS_DRIVER_PEDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Puts `ped`, that was made for it, into its seat. False: the title would not, and it is known why.
fn sits_down(base: u64, rvas: &RvaTable, ped: u64, one: &RiderWanted) -> Result<(), Refused> {
    let seat = if one.seat == 0 { resolve_driver_seat_idx(base, rvas, one.veh) } else { i32::from(one.seat) };
    let why = why_not_seated(base, rvas, ped, one.veh, seat);
    // (The rest is what the title says no to as well: it is asked, for it knows better. Of a vehicle that has not all its
    // parts it reads one that is not there.)
    if let Some(why @ (Refused::Animal | Refused::NotWhole | Refused::Taken | Refused::VehicleGoes)) = why {
        return Err(why);
    }
    // (As the title does before it seats one of its own that has something else to do.)
    if rvas.fn_clear_ped_tasks_both != 0 {
        // SAFETY: the title's own call, on a character of its that is all there.
        let stop: extern "system" fn(u64, u8, u8) = unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks_both) as usize) };
        stop(ped, 1, 1);
    }
    let sits = warp_any_ped_into_vehicle(base, rvas, ped, one.veh, i32::from(one.seat))
        && read_ped_vehicle_ptr(base, rvas, ped) == Some(one.veh);
    if !sits {
        return Err(why.unwrap_or_else(|| {
            let why = why_the_title_did_not(base, rvas, ped, one.veh);
            say_who_was_refused(base, rvas, ped, one, seat, why);
            why
        }));
    }
    apply_entity_visible_native(base, rvas, ped, true);
    set_ped_config_flag(base, rvas, ped, PCF_DISABLE_VEHICLE_TRANSITIONS, true);
    // They are hurt by this player's rounds, which are then told to the host (`leonida_riders_harm.rs`); but no passenger of an
    // older host, that would not hear of it.
    if one.seat == 0 || passengers_can_be_hurt() {
        can_be_hurt(base, rvas, one.net_id, one.seat, ped);
    } else {
        call_damage_proof(base, rvas, ped, true);
    }
    if one.seat == 0 {
        note_seat_taken(read_entity_model_hash64(one.veh));
        drivers_here().push((one.net_id, one.veh, ped));
    } else {
        passengers().push((one.net_id, one.veh, one.seat, ped));
    }
    Ok(())
}

/// For the log, the first, the second, the fourth...: whom the title would not have in which seat, and of what car.
fn say_who_was_refused(base: u64, rvas: &RvaTable, ped: u64, one: &RiderWanted, seat: i32, why: Refused) {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed) + 1;
    if !n.is_power_of_two() {
        return;
    }
    let what = REFUSALS.iter().find(|r| r.0 == why).map_or("", |r| r.1);
    let goes = read_entity_velocity_direct(base, rvas, one.veh).map_or(-1.0, |v| dist3m(v, [0.0; 3]));
    tracing::info!(
        target: "leonida_coop::meter",
        "online: refused {what}: person {:#x}, seat {} (the title's {seat} of {}), car {:#x} of kind {:?}, going {goes:.1} m/s, {} the physics; \
         {n} so far",
        read_entity_model_hash64(ped),
        one.seat,
        read_veh_max_seats(base, rvas, one.veh),
        read_entity_model_hash64(one.veh),
        read_vehicle_type(one.veh, rvas),
        if trainer::safe_read::<u64>((one.veh + rvas.entity_ph_inst) as usize).is_some_and(|at| at > 0x10000) { "in" } else { "out of" },
    );
}

/// Those who sat, and do not any more though nothing happened to them, go back to their seat: the host's still sits. One who
/// is pulled out by a player does not, and one the title took away is asked for anew.
fn put_back_who_got_out(base: u64, rvas: &RvaTable, player: [f32; 3], tick: u64) {
    let is_there = |ped: u64| ped > 0x10000 && trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped);
    let mut players = crate::coop::leonida_players_places();
    players.push(player);
    let at_the_door = |veh: u64| {
        let at = trainer::read_entity_basis_and_pos(veh, rvas).map(|b| b.3);
        at.is_none_or(|at| players.iter().any(|p| near(*p, at, AT_THE_DOOR_M)))
    };
    let out = |veh: u64, ped: u64| {
        !is_ped_dead_safe(base, rvas, ped) && read_ped_vehicle_ptr(base, rvas, ped) != Some(veh) && !at_the_door(veh)
    };
    let mut back = Vec::new();
    drivers_here().retain(|d| is_there(d.2));
    passengers().retain(|p| is_there(p.3));
    drivers_here().retain(|&(net_id, veh, ped)| {
        let is_out = out(veh, ped);
        if is_out {
            back.push((net_id, veh, 0, ped));
        }
        !is_out
    });
    passengers().retain(|&(net_id, veh, seat, ped)| {
        let is_out = out(veh, ped);
        if is_out {
            back.push((net_id, veh, seat, ped));
        }
        !is_out
    });
    for (net_id, veh, seat, ped) in back {
        let one = RiderWanted { net_id, veh, seat, at: [0.0; 3], heading: 0.0, said: None };
        let _ = with_ws_seating(|q| q.again(one.key(), veh, ped, tick));
    }
}

/// Who is to sit where: the drivers, the nearest first, and then the passengers there is room for.
/// `looks`: where the camera is, and where it looks.
fn riders_wanted(
    slots: &[CoopWorldSyncSlot],
    drivers: &Drivers,
    player: [f32; 3],
    looks: Option<([f32; 3], [f32; 3])>,
) -> Vec<RiderWanted> {
    let cars: std::collections::BTreeMap<u32, &CoopWorldSyncSlot> =
        slots.iter().filter(|s| s.is_veh && s.ent_ptr > 0x10000).map(|s| (s.net_id, s)).collect();
    let ride: std::collections::BTreeSet<u64> = passengers().iter().map(|p| p.1).collect();
    // (Near by alone while somebody on foot waits for a place: `leonida_walkers.rs`.)
    let [within, stay] = if people_wait() { BESIDE_SEEN_M } else { [PASSENGERS_WITHIN_M, PASSENGERS_UNTIL_M] };
    let until = |veh: u64| if ride.contains(&veh) { stay } else { within };
    let (mut all, mut others) = (Vec::new(), Vec::new());
    // (Who sat beside a driver that got out sits there still.)
    let left_alone = |s: &&CoopWorldSyncSlot| !is_driven_there(s) && on_the_map(s.target_pos, player) <= until(s.ent_ptr);
    let left_alone = cars.values().copied().filter(left_alone);
    for slot in drivers.to_have.iter().filter_map(|net_id| cars.get(net_id).copied()).chain(left_alone) {
        let said = crate::coop::leonida_riders_of(slot.net_id).unwrap_or_default();
        let one = |seat: u8, said| RiderWanted {
            net_id: slot.net_id,
            veh: slot.ent_ptr,
            seat,
            at: slot.target_pos,
            heading: slot.last_hdg,
            said,
        };
        if is_driven_there(slot) {
            all.push(one(0, said.iter().find(|r| r.seat == 0).map(|r| (r.model, r.outfit))));
        }
        if on_the_map(slot.target_pos, player) <= until(slot.ent_ptr) {
            others.extend(said.iter().filter(|r| r.seat != 0).map(|r| one(r.seat, Some((r.model, r.outfit)))));
        }
    }
    // (If there are too many, those go last who are near or looked at; and nobody gets out for one who is not here yet.)
    if places_are_shared_out() && others.len() > drivers.passengers {
        let sit: std::collections::BTreeSet<(u64, u8)> = passengers().iter().map(|p| (p.1, p.2)).collect();
        let is_seen = |at| on_the_map(at, player) <= TABLE_NEAR_M || looks.is_some_and(|camera| is_looked_at(camera, at));
        others.sort_by_key(|one| match (sit.contains(&(one.veh, one.seat)), is_seen(one.at)) {
            (true, true) => 0,
            (true, false) => 1,
            (false, _) => 2,
        });
    }
    others.truncate(drivers.passengers);
    all.extend(others);
    all
}

/// Once an update of a guest's game. The characters that are to be taken away.
fn step_drivers(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], now: &GuestNow<'_>) -> Vec<u64> {
    let drivers = drivers_wanted(base, rvas, slots, now.player, |model| is_an_ordinary_driver(rvas, model, now.own_model, now.models));
    for veh in &drivers.lose {
        // (Who got out at the host's gets out here: `leonida_riders_out.rs`.)
        let left = slots.iter().any(|s| s.ent_ptr == *veh && !is_driven_there(s));
        if !(left && hands_over_who_drove(base, rvas, *veh, now.player, now.now_ms)) {
            if let Some(one) = drivers_here().iter().find(|d| d.1 == *veh).map(|d| d.2) {
                gives_up_its_place(rvas, 1, one);
            }
            despawn_ws_driver_for_vehicle(base, rvas, *veh, now.ped, now.vehicle, now.others);
        }
    }
    let ride = passengers().clone();
    for (net_id, veh, seat, ped) in ride {
        let left = crate::coop::leonida_riders_of(net_id).is_some_and(|all| all.iter().all(|r| r.seat != seat));
        if left && slots.iter().any(|s| s.ent_ptr == veh && s.net_id == net_id) {
            lets_out(base, rvas, ped, now.player, now.now_ms);
        }
    }
    if now.tick % SITS_LOOKED_AT == 0 {
        put_back_who_got_out(base, rvas, now.player, now.tick);
    }
    let looks = trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead));
    let wanted = riders_wanted(slots, &drivers, now.player, looks);
    let mut gone = let_the_others_go(rvas, &wanted);
    gone.extend(share_the_fate_of_the_hosts(base, rvas, slots, now.tick, now.now_ms));
    gone.extend(step_who_got_out(base, rvas, now.now_ms));
    // (And one whose car is not that one of the host's any more. Another may be where it was, and had no driver for as long.)
    let stand: std::collections::BTreeSet<(u32, u64)> = slots.iter().filter(|s| s.is_veh).map(|s| (s.net_id, s.ent_ptr)).collect();
    drivers_here().retain(|&(net_id, veh, ped)| {
        let stays = stand.contains(&(net_id, veh));
        if !stays {
            gone.push(ped);
        }
        stays
    });
    let is_there = |ped: u64| ped > 0x10000 && trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped);
    let mut sit: std::collections::BTreeSet<(u64, u8)> = drivers_here().iter().map(|d| (d.1, 0)).collect();
    sit.extend(passengers().iter().map(|p| (p.1, p.2)));
    let mut asked = 0;
    for one in wanted.iter().filter(|one| !sit.contains(&(one.veh, one.seat))) {
        let veh_live = trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, one.veh);
        let step = with_ws_seating(|q| q.step(one.key(), now.tick, veh_live, |ped| is_there(ped) && made_here(rvas, ped)));
        match step {
            Some(crate::seating::Step::Drop(ped)) => gone.push(ped),
            Some(crate::seating::Step::Seat(ped)) => match sits_down(base, rvas, ped, one) {
                Ok(()) => {
                    let _ = with_ws_seating(|q| q.seated(one.key()));
                    RIDERS_SAT.fetch_add(1, Ordering::Relaxed);
                }
                Err(why) => {
                    count_a_refusal(why);
                    gone.extend(refused(one, ped, why, now.tick));
                }
            },
            Some(crate::seating::Step::Free)
                if veh_live
                    && asked < RIDERS_AT_ONCE
                    && takes_somebody(base, rvas, one.veh, one.seat)
                    && !somebody_sits(base, rvas, one) =>
            {
                asked += 1;
                gone.extend(ask_for(base, rvas, one, &drivers, now));
            }
            _ => {}
        }
    }
    show_those_with_a_driver(base, rvas, slots, &drivers, now);
    say_who_drives(base, rvas, slots, &drivers, now);
    gone.retain(|ped| is_there(*ped));
    gone
}

/// Whether there is somebody in that seat already who is not one of these.
fn somebody_sits(base: u64, rvas: &RvaTable, one: &RiderWanted) -> bool {
    let seat = if one.seat == 0 { resolve_driver_seat_idx(base, rvas, one.veh) } else { i32::from(one.seat) };
    read_veh_seat_ped_safe(base, rvas, one.veh, seat).is_some()
}

/// The title would not have `ped` in that seat: whom to take away, if it does not stay for another try.
fn refused(one: &RiderWanted, ped: u64, why: Refused, tick: u64) -> Option<u64> {
    match why {
        Refused::NotWhole => {
            let _ = with_ws_seating(|q| q.not_yet(one.key(), tick));
            None
        }
        // (It will never sit; or the seat has its rider, or the car goes.)
        Refused::Animal | Refused::Taken | Refused::VehicleGoes => {
            if why == Refused::Animal {
                somebody_else_for(one.who(), tick);
            }
            with_ws_seating(|q| q.cancel(one.key())).flatten().or(Some(ped))
        }
        Refused::LeavesAnother
        | Refused::TakenByOneWhoGoes
        | Refused::NoPartToSit
        | Refused::NoPartForAnybody
        | Refused::InAnother
        | Refused::TheTitle => {
            let (_, gone) = with_ws_seating(|q| q.failed(one.key(), tick))?;
            // Somebody else is asked soon, even if the host said who it is.
            gone.inspect(|_| {
                somebody_else_for(one.who(), tick);
                if one.seat == 0 && why == Refused::TheTitle {
                    note_no_seat(read_entity_model_hash64(one.veh), hook_monotonic_ms());
                }
            })
        }
    }
}

/// The host's own model that this game had to fetch: for which seat, which, since when, and when it was wanted last.
static SAID_WAIT: Mutex<Vec<(u64, u64, u64, u64)>> = Mutex::new(Vec::new());

/// Whether the model the host said for a seat is here, or may still come. One this game does not have, or that takes long, is
/// not worth an empty car.
fn comes_in_time(base: u64, rvas: &RvaTable, key: u64, model: u64, tick: u64) -> bool {
    let number = resolve_model_id_any(base, rvas, model);
    is_ped_model(base, rvas, number)
        && (is_coop_ped_model_loaded(base, rvas, model, number) || waited_less(key, model, SAID_WAITS, tick))
}

/// Whether `what` was waited for at that seat for less than so many updates, from the first time this is asked.
fn waited_less(key: u64, what: u64, updates: u64, tick: u64) -> bool {
    let mut waits = SAID_WAIT.lock().unwrap_or_else(|e| e.into_inner());
    waits.retain(|w| tick.saturating_sub(w.3) < FACE_KEPT);
    if let Some(w) = waits.iter_mut().find(|w| (w.0, w.1) == (key, what)) {
        w.3 = tick;
        return tick.saturating_sub(w.2) < updates;
    }
    waits.push((key, what, tick, tick));
    true
}

/// Asks the title for one, and has it wait for its seat once it is there. Whom to take away instead, if any.
fn ask_for(base: u64, rvas: &RvaTable, one: &RiderWanted, drivers: &Drivers, now: &GuestNow<'_>) -> Vec<u64> {
    if !coop_ped_pool_has_headroom(base, rvas, 12) {
        return Vec::new();
    }
    if one.said.is_none() && crate::coop::leonida_host_tells_riders() && waited_less(one.key(), 0, WORD_WAITS, now.tick) {
        return Vec::new();
    }
    let who = one.who();
    let known = one.said.filter(|(model, _)| refused_there(who, now.tick) == 0 && comes_in_time(base, rvas, one.key(), *model, now.tick));
    let (model, outfit) = known.unwrap_or_else(|| (face_of(drivers, who, now.tick, || somebody_around(base, rvas, who, now)), 0));
    if model == 0 {
        return Vec::new();
    }
    let ped = spawn_coop_peer_ped_ex(base, rvas, now.ped, one.key(), model, one.at, one.heading, now.tick, outfit);
    if ped <= 0x10000 {
        // (It waits in the queue: before the passers-by, for a car goes by empty until it comes.)
        crate::creation::before_the_passersby(one.key(), one.seat == 0 || !places_are_shared_out());
        riders_awaited().insert(one.key(), now.tick);
        return Vec::new();
    }
    let came = with_ws_seating(|q| q.arrived(one.key(), one.veh, ped, now.tick));
    let mut gone: Vec<u64> = came.and_then(|(_, before)| before).into_iter().collect();
    if came.is_none_or(|(arrival, _)| arrival != crate::seating::Arrival::Accepted) {
        gone.push(ped);
    }
    // (Nobody stands in the road where the car goes by, until they sit.)
    apply_entity_visible_native(base, rvas, ped, false);
    gone
}

/// Those that wait for a seat they are not to have any more, and the passengers who are to go: the host's got out, the car is
/// too far off, or is gone.
fn let_the_others_go(rvas: &RvaTable, wanted: &[RiderWanted]) -> Vec<u64> {
    let seats: std::collections::BTreeSet<(u64, u64)> = wanted.iter().map(|w| (w.key(), w.veh)).collect();
    let key = |net_id, seat| RiderWanted { net_id, veh: 0, seat, at: [0.0; 3], heading: 0.0, said: None }.key();
    let mut gone = Vec::new();
    if SEATING_WAITING.load(Ordering::Relaxed) {
        gone = with_ws_seating(|q| q.keep_only(|key, veh| seats.contains(&(key, veh)))).unwrap_or_default();
    }
    passengers().retain(|&(net_id, veh, seat, ped)| {
        let stays = seats.contains(&(key(net_id, seat), veh));
        if !stays {
            gives_up_its_place(rvas, 1, ped);
            gone.push(ped);
        }
        stays
    });
    gone
}

// ---- What is seen meanwhile ----

/// The host's cars that are kept out of sight until their driver is in them: the car, its number, and since when.
static WAIT_FOR_DRIVERS: Mutex<Vec<(u64, u32, u64)>> = Mutex::new(Vec::new());

fn waits_for_its_driver(veh: u64) -> bool {
    WAIT_FOR_DRIVERS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|w| w.0 == veh)
}

/// Whether the player, who goes so fast, is at that car or about to be, if the two go on as they do.
fn meets_them_soon(car: &CoopWorldSyncSlot, player: [f32; 3], goes: [f32; 3]) -> bool {
    let (way, by): ([f32; 3], [f32; 3]) = (minus(car.target_pos, player), minus(goes, car.last_vel));
    let away = length(way);
    let closing = (0..3).map(|i| way[i] * by[i]).sum::<f32>() / away.max(0.1);
    away <= UNSEEN_FROM_M + closing.max(0.0) * UNSEEN_FROM_S
}

/// One just made is out of sight from its first update on, if a driver is to come; and seen as soon as that sits, if none is
/// to come any more, or after a while all the same. One that was seen already is never hidden.
fn show_those_with_a_driver(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], drivers: &Drivers, now: &GuestNow<'_>) {
    let mut waits = WAIT_FOR_DRIVERS.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = |s: &&CoopWorldSyncSlot| s.is_veh && s.ent_ptr > 0x10000 && now.tick.saturating_sub(s.spawned_at_tick) <= 1;
    if waits.is_empty() && !slots.iter().any(|s| fresh(&s)) {
        return;
    }
    let empty = |veh: u64| read_veh_driver_ped_safe(base, rvas, veh).is_none();
    let mover = if now.vehicle > 0x10000 { now.vehicle } else { now.ped };
    let goes = read_entity_velocity_direct(base, rvas, mover).unwrap_or_default();
    let off = |s: &CoopWorldSyncSlot| s.ent_ptr != now.vehicle && !meets_them_soon(s, now.player, goes);
    let mut seen = Vec::new();
    waits.retain(|&(veh, number, since_ms)| {
        if !still_stands(base, rvas, veh, number) {
            return false;
        }
        let comes = slots.iter().any(|s| s.ent_ptr == veh && off(s) && drivers.to_have.contains(&s.net_id));
        let waits = comes && now.now_ms.saturating_sub(since_ms) < UNSEEN_MOST_MS && empty(veh);
        if !waits {
            seen.push(veh);
        }
        waits
    });
    for slot in slots.iter().filter(fresh).filter(|s| off(s) && drivers.to_have.contains(&s.net_id)) {
        if waits.iter().all(|w| w.0 != slot.ent_ptr) && !seen.contains(&slot.ent_ptr) && empty(slot.ent_ptr) {
            waits.push((slot.ent_ptr, entity_number(rvas, slot.ent_ptr), now.now_ms));
            apply_entity_visible_native(base, rvas, slot.ent_ptr, false);
        }
    }
    drop(waits);
    seen.into_iter().filter(|veh| !is_unpainted(*veh)).for_each(|veh| apply_entity_visible_native(base, rvas, veh, true));
}

static RIDERS_SAT: AtomicU32 = AtomicU32::new(0);

/// For the log every ten seconds: how many of the host's cars that go have a driver here, and why some have none.
fn say_who_drives(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], drivers: &Drivers, now: &GuestNow<'_>) {
    static SAID_MS: AtomicU64 = AtomicU64::new(0);
    let go = || slots.iter().filter(|s| s.is_veh && s.ent_ptr > 0x10000 && is_driven_there(s));
    let has = |s: &&CoopWorldSyncSlot| read_veh_driver_ped_safe(base, rvas, s.ent_ptr).is_some();
    if now.now_ms.saturating_sub(SAID_MS.load(Ordering::Relaxed)) < DRIVERS_SAID_MS {
        return;
    }
    SAID_MS.store(now.now_ms, Ordering::Relaxed);
    if drivers.go == 0 {
        crate::meter::no_driver(0);
        return;
    }
    let seen = go().filter(|s| on_the_map(s.target_pos, now.player) <= WHEEL_SEEN_M);
    let (near, near_with) = seen.fold((0, 0), |(all, with), s| (all + 1, with + usize::from(has(&s))));
    let away = |s: &CoopWorldSyncSlot| on_the_map(s.target_pos, now.player);
    let with = go().filter(has).count();
    let farthest = go().filter(has).map(away).fold(0.0, f32::max);
    let nearest = go().filter(|s| !has(s)).map(away).fold(f32::INFINITY, f32::min);
    crate::meter::no_driver(drivers.go.saturating_sub(with));
    let (sat, refused) = (RIDERS_SAT.swap(0, Ordering::Relaxed), refusals_since());
    let empty = if nearest.is_finite() { format!(", the nearest without one {nearest:.0} m away") } else { String::new() };
    tracing::info!(
        target: "leonida_coop::meter",
        "online: {with} of the host's {} cars that go have a driver here, as far as {farthest:.0} m{empty}; {} passengers; there \
         may be {}{}; within {WHEEL_SEEN_M:.0} m {near_with} of {near} have one; the last 10 s: {sat} sat down, refused: {}; {} cars out of sight until theirs sits",
        drivers.go,
        passengers().len(),
        drivers.most,
        if people_wait() { " (who is on foot has the places of the far ones)" } else { "" },
        if refused.is_empty() { "none" } else { &refused },
        WAIT_FOR_DRIVERS.lock().unwrap_or_else(|e| e.into_inner()).len(),
    );
}

// ---- The host's side ----

const RIDERS_LOOKED_AT_MS: u64 = 500;
/// Whether any of them died, oftener: a guest who sees them shot is not to wait for it.
const DEATHS_LOOKED_AT_MS: u64 = 100;
const RIDERS_WITHIN_M: f32 = 700.0;

/// Now and then, for a host with guests.
fn say_who_rides(base: u64, rvas: &RvaTable, host: [f32; 3], not: &NotTold<'_>, own_ped: u64) {
    static LOOKED_MS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let now_ms = hook_monotonic_ms();
    let is_time = |which: usize, every_ms: u64| {
        let is = now_ms.saturating_sub(LOOKED_MS[which].load(Ordering::Relaxed)) >= every_ms;
        if is {
            LOOKED_MS[which].store(now_ms, Ordering::Relaxed);
        }
        is
    };
    if !crate::coop::somebody_is_there() {
        return;
    }
    if is_time(0, RIDERS_LOOKED_AT_MS) {
        let (said, rode) = who_rides(base, rvas, host, not, own_ped);
        *rides() = rode;
        crate::coop::leonida_say_riders(said);
    }
    if is_time(1, DEATHS_LOOKED_AT_MS) {
        crate::coop::leonida_say_dead_riders(&who_is_dead(base, rvas));
        crate::coop::leonida_say_hurt_riders(&who_is_hurt(base, rvas));
    }
}

/// Who sits in the cars around, by seat, model and clothes, and who that is here. Not those the players drive, nor any
/// player.
fn who_rides(
    base: u64,
    rvas: &RvaTable,
    host: [f32; 3],
    not: &NotTold<'_>,
    own_ped: u64,
) -> (Vec<crate::coop::Riders>, Vec<Rides>) {
    let around = trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, host, RIDERS_WITHIN_M, not.vehicles, usize::MAX);
    // (Nobody is looked for in the hundreds that are parked, but in those that had a driver a moment ago.)
    let had: std::collections::BTreeSet<u32> = rides().iter().map(|r| r.car).collect();
    let (mut all, mut rode) = (Vec::new(), Vec::new());
    for (_, veh) in around {
        let wheel = resolve_driver_seat_idx(base, rvas, veh);
        let (driver, number) = (read_veh_seat_ped_safe(base, rvas, veh, wheel), entity_number(rvas, veh));
        let a_players = driver.is_some_and(|d| d == own_ped || not.people.contains(&d));
        if a_players || number == 0 || driver.is_none() && !had.contains(&number) {
            continue;
        }
        let mut rider = |seat: u8, ped: u64| {
            let is = entity_number(rvas, ped);
            let outfit = if is == 0 { 0 } else { read_active_ped_outfit_state(base, rvas, is).1 };
            let one = Some(crate::coop::Rider { seat, model: read_entity_model_hash64(ped), outfit }).filter(|r| r.model != 0)?;
            rode.push(Rides { car: number, seat, ped, number: is });
            Some(one)
        };
        let mut riders: Vec<_> = driver.and_then(|driver| rider(0, driver)).into_iter().collect();
        let seats = read_veh_max_seats(base, rvas, veh).min(menyoo_mp_proto::riders::SEATS_MOST as i32);
        for seat in (1..seats).filter(|seat| *seat != wheel) {
            // (One who is dead still sits there.)
            let rides = |p: &u64| *p != own_ped && !not.people.contains(p) && !is_an_animal(base, rvas, *p);
            let sits = read_veh_seat_ped_safe(base, rvas, veh, seat).filter(rides);
            riders.extend(sits.and_then(|ped| rider(seat as u8, ped)));
        }
        if !riders.is_empty() {
            all.push(crate::coop::Riders { net_id: number, all: riders });
        }
    }
    (all, rode)
}

#[cfg(test)]
mod leonida_drivers_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;

    pub(super) const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    const GULL: u64 = 0x6011;

    fn car(net_id: u32, away: f32, has: bool) -> DrivenCar {
        DrivenCar { net_id, veh: 0x10_0000 + u64::from(net_id), away, has }
    }

    #[test]
    fn the_nearest_come_first_and_two_do_not_change_drivers_as_they_pass() {
        let two = |a: f32, b: f32| who_has_a_driver(&[car(1, a, true), car(2, b, false)], 1).0;
        assert_eq!([two(50.0, 40.0), two(50.0, 20.0)], [vec![1], vec![2]]);
        assert_eq!(who_has_a_driver(&[car(1, 50.0, true)], 0), (vec![], vec![0x10_0001]));
        assert_eq!(who_has_a_driver(&[car(1, 590.0, false), car(2, f32::INFINITY, true)], 9), (vec![1], vec![0x10_0002]));
    }

    /// A street of the host's at a guest's, and the title that makes who is asked for, one an update.
    pub(super) struct Street {
        pub(super) t: fake_title::Title,
        me: u64,
        pub(super) slots: Vec<CoopWorldSyncSlot>,
        tick: u64,
        pub(super) asked: Vec<u64>,
    }

    impl Street {
        pub(super) fn new() -> Self {
            let mut t = title();
            t.makes_characters();
            t.seats_people(0);
            let me = t.player(HERE);
            fake_title::set_model(me, 1);
            forget_all();
            Self { t, me, slots: Vec::new(), tick: 100, asked: Vec::new() }
        }

        fn thing(&mut self, is_veh: bool, away: f32, model: u64) -> u64 {
            let at = [HERE[0] + away, HERE[1], HERE[2]];
            let mut slot = leonida_streets_tests::slot(self.slots.len() as u32 + 1, at);
            slot.ent_ptr = self.t.make(if is_veh { Kind::Vehicle } else { Kind::Ped }, at);
            fake_title::set_model(slot.ent_ptr, model);
            (slot.is_veh, slot.model_hash) = (is_veh, model);
            slot.veh_flags = if is_veh { crate::coop::WORLD_ENT_FLAG_HAS_DRIVER } else { 0 };
            slot.spawned_at_tick = self.tick;
            if is_veh {
                self.t.seats(slot.ent_ptr, 4);
            }
            if model == GULL {
                self.t.is_an_animal(slot.ent_ptr);
            }
            self.slots.push(slot);
            self.slots.last().unwrap().ent_ptr
        }

        pub(super) fn car(&mut self, away: f32) -> u64 {
            self.thing(true, away, 0xCA2)
        }

        pub(super) fn updates(&mut self, n: usize) {
            for _ in 0..n {
                self.tick += 1;
                crate::creation::begin_update();
                let now = GuestNow {
                    player: HERE,
                    ped: self.me,
                    vehicle: 0,
                    own_model: 1,
                    models: &[],
                    others: &[self.me],
                    tick: self.tick,
                    now_ms: 33 * self.tick,
                };
                for gone in step_drivers(BASE, &self.t.table, &self.slots, &now) {
                    fake_title::is_out(gone);
                    fake_title::remove(gone);
                }
                look_for_room_for_people(BASE, &self.t.table);
                if let Some(order) = crate::creation::next_async(|_| true) {
                    crate::creation::asked(order.key, self.tick as i32);
                    let ped = self.t.make(Kind::Ped, order.place);
                    fake_title::set_model(ped, order.model);
                    if order.model == GULL {
                        self.t.is_an_animal(ped);
                    }
                    note_made(&self.t.table, ped);
                    crate::creation::made(self.tick as i32, ped);
                    self.asked.push(order.model);
                }
            }
        }

        /// What the engine does with the models once a second.
        fn a_second_is_over(&self) {
            let there: Vec<_> = self.slots.iter().map(|s| (s.is_veh, coop_world_sync_spawn_key(s.net_id))).collect();
            let_go_of_ped_models(BASE, &self.t.table, self.tick, &[], &there);
        }

        pub(super) fn sits(&self, veh: u64, seat: i32) -> Option<u64> {
            read_veh_seat_ped_safe(BASE, &self.t.table, veh, seat)
        }

        fn driven(&self) -> usize {
            self.slots.iter().filter(|s| s.is_veh && self.sits(s.ent_ptr, 0).is_some()).count()
        }
    }

    impl Drop for Street {
        fn drop(&mut self) {
            forget_all();
        }
    }

    pub(super) fn forget_all() {
        crate::creation::clear();
        crate::creation::nobody_drains();
        leonida_forget_faces();
        leonida_walkers_tests::begins_anew();
        leonida_walkers_tests::CLOCK.set(None);
        SEATS_NOBODY.lock().unwrap_or_else(|e| e.into_inner()).clear();
        take_passengers();
        drivers_here().clear();
        COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner()).clear();
        DEAD_ALONE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        with_ws_seating(|q| q.clear());
        crate::coop::leonida_forget_riders_for_tests();
        *BROUGHT.lock().unwrap_or_else(|e| e.into_inner()) = Brought { took_us: 0.0, part: 1.0 };
        let _ = refusals_since();
    }

    /// Of the host's cars that go each one has a driver, up to the 600 m they are told to, and the nearest get theirs first:
    /// it was the 44 nearest within 130 m.
    #[test]
    fn every_car_that_goes_has_a_driver_as_far_as_it_is_told_of() {
        let mut s = Street::new();
        for i in 0..150 {
            s.car(598.0 - 3.9 * i as f32);
        }
        s.updates(70);
        let far = s.slots.iter().filter(|c| c.target_pos[0] - HERE[0] > 400.0 && s.sits(c.ent_ptr, 0).is_some()).count();
        assert!(s.driven() >= 60 && far == 0, "{} sit, {far} of them far off", s.driven());
        s.updates(100);
        assert_eq!(s.driven(), 150);
        // One that stands with nobody in it at the host's has nobody here.
        s.slots[0].veh_flags = 0;
        s.updates(3);
        assert_eq!((s.driven(), s.sits(s.slots[0].ent_ptr, 0)), (149, None));
    }

    /// The only ones around are gulls: they were asked to drive, for the engine did not know what they are, and the title
    /// has no seat for one. The car went on empty.
    #[test]
    fn an_animal_is_never_asked_to_drive() {
        let mut s = Street::new();
        let cars = [s.car(30.0), s.car(60.0)];
        for i in 0..5 {
            s.thing(false, 10.0 + i as f32, GULL);
        }
        s.updates(20);
        assert!(!s.asked.contains(&GULL) && cars.iter().all(|car| s.sits(*car, 0).is_some()), "{:x?}", s.asked);
        // With somebody around it is one of them.
        let (_, car) = (s.thing(false, 20.0, 0xF00D), s.car(90.0));
        s.updates(20);
        assert_eq!(s.sits(car, 0).map(read_entity_model_hash64), Some(0xF00D));
    }

    /// One the title does not seat is asked for again, and it is written why: the car was left empty for a minute.
    #[test]
    fn a_driver_who_was_refused_is_asked_for_again() {
        let mut s = Street::new();
        s.t.seats_people(6);
        let car = s.car(40.0);
        s.updates(40);
        assert_eq!(s.sits(car, 0), None);
        s.updates(110);
        assert!(s.sits(car, 0).is_some(), "after five seconds");
        assert_eq!(refusals_since(), "6 by the seat itself");
        assert_eq!(refusals_since(), "");
    }

    /// Of a model the title seats nobody in three are tried, and then no more: the car is seen at once, and takes no places. Once
    /// somebody sat in one, they are all asked for as ever.
    #[test]
    fn a_model_that_seats_nobody_is_let_be() {
        let made = || {
            let mut s = Street::new();
            s.t.seats_people(u32::MAX);
            s.car(40.0);
            s.updates(1_200);
            s.asked.len()
        };
        assert_eq!(made(), 3);
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_NO_SEAT"));
        let before = made();
        SAY_NO.with_borrow_mut(Vec::clear);
        assert!(before >= 7, "before: {before}, for ever");
        (0..3).for_each(|_| note_no_seat(7, 1_000));
        assert_eq!([seats_nobody(7, 1_000), seats_nobody(7, 61_001), seats_nobody(8, 1_000)], [true, false, false]);
        note_no_seat(7, 61_001);
        assert!(seats_nobody(7, 62_000), "one more, and they are let be again");
        note_seat_taken(7);
        note_no_seat(7, 63_000);
        assert!(!seats_nobody(7, 63_000));
        forget_all();
    }

    /// The title says nothing when it does not seat somebody: by what is missing after it was asked it is known why.
    #[test]
    fn what_the_title_lacked_to_seat_somebody_is_said() {
        extern "system" fn none_left(_: u32) -> u64 {
            0
        }
        extern "system" fn has_one(_: u32) -> u64 {
            0x20_0000
        }
        let mut s = Street::new();
        let car = s.car(40.0);
        let one = s.t.make(Kind::Ped, HERE);
        let mut why = |person: extern "system" fn(u32) -> u64, vehicle: extern "system" fn(u32) -> u64| {
            s.t.table.fn_get_ped_flags_comp = person as *const () as u64 - BASE;
            s.t.table.leonida_set_rva("part_of_a_car_somebody_sits_in", vehicle as *const () as u64 - BASE);
            why_the_title_did_not(BASE, &s.t.table, one, car)
        };
        assert_eq!(
            [why(none_left, has_one), why(has_one, none_left), why(has_one, has_one)],
            [Refused::NoPartToSit, Refused::NoPartForAnybody, Refused::TheTitle]
        );
    }

    #[test]
    fn why_somebody_is_not_seated_is_read_from_the_title() {
        let mut s = Street::new();
        let (car, other) = (s.car(40.0), s.car(50.0));
        let [gull, one, two] = std::array::from_fn(|_| s.t.make(Kind::Ped, HERE));
        s.t.is_an_animal(gull);
        s.t.sit(two, other, 0);
        let why = |ped, veh| why_not_seated(BASE, &s.t.table, ped, veh, 0);
        assert_eq!([why(gull, car), why(one, car), why(one, other)], [Some(Refused::Animal), None, Some(Refused::Taken)]);
        fake_title::remove(two);
        assert_eq!(why(one, other), Some(Refused::TakenByOneWhoGoes));
        fake_title::begins_to_get_out(one, Some(other));
        assert_eq!(why(one, car), Some(Refused::LeavesAnother));
        fake_title::take_seating_part(one);
        assert_eq!(why(one, car), Some(Refused::NotWhole));
    }

    /// One the title is not done with yet is not seated, for the game ended by that; it waits, and that is no failure.
    #[test]
    fn a_driver_who_is_not_whole_yet_waits_for_that_alone() {
        let mut s = Street::new();
        let car = s.car(40.0);
        while s.asked.is_empty() {
            s.updates(1);
        }
        let driver = (0..60).map(|i| s.t.nth(Kind::Ped, i)).find(|p| *p != s.me && s.t.live(*p)).unwrap();
        fake_title::take_seating_part(driver);
        s.updates(90);
        assert_eq!((s.sits(car, 0), s.t.live(driver), s.asked.len()), (None, true, 1));
        fake_title::give_seating_part(driver);
        s.updates(2);
        assert_eq!(s.sits(car, 0), Some(driver));
    }

    /// The model of the host's driver takes a second and a half to come. It is held for all that time, and it is them who sit
    /// down; it was let go after a second, and somebody of this street was put there. Of a car that goes meanwhile it is let
    /// go, and nobody is made for it.
    #[test]
    fn the_model_of_a_driver_is_waited_for_until_it_comes_or_the_car_goes() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        let mut s = Street::new();
        s.t.has_models_to_come();
        s.tick = 119;
        let car = s.car(40.0);
        say(1, vec![Rider { seat: 0, model: 0xD21, outfit: 0 }]);
        for _ in 0..3 {
            s.updates(30);
            assert_eq!((fake_title::models_held(), fake_title::models_let_go()), (1, 0));
            s.a_second_is_over();
        }
        assert_eq!((fake_title::models_held(), fake_title::models_let_go()), (1, 0));
        fake_title::the_models_are_there();
        s.updates(6);
        assert_eq!(s.sits(car, 0).map(read_entity_model_hash64), Some(0xD21));
        assert_eq!(fake_title::models_held(), 0, "who has it is there");
        // Another, whose car is gone before it comes.
        s.t.has_models_to_come();
        s.car(50.0);
        say(2, vec![Rider { seat: 0, model: 0xD22, outfit: 0 }]);
        s.updates(10);
        assert_eq!(fake_title::models_held(), 1);
        s.slots.remove(1);
        s.updates(RIDER_IS_AWAITED as usize + 1);
        s.a_second_is_over();
        assert_eq!(fake_title::models_held(), 0);
        let asked = s.asked.len();
        fake_title::the_models_are_there();
        s.updates(10);
        assert_eq!((s.asked.len(), crate::creation::busy()), (asked, false));
    }

    /// The host says who drives and who sits beside: it is them, in their seats; they go when the host's got out, and with
    /// the car.
    #[test]
    fn who_sits_there_is_who_sits_at_the_hosts() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        let mut s = Street::new();
        let (car, far) = (s.car(40.0), s.car(400.0));
        let of = |seat, model| Rider { seat, model, outfit: 0 };
        say(1, vec![of(0, 0xD21), of(1, 0xBE51), of(3, 0xBAC)]);
        say(2, vec![of(0, 0xD22), of(1, 0xBE52)]);
        s.updates(20);
        let who = |s: &Street, car| [0, 1, 2, 3].map(|seat| s.sits(car, seat).map_or(0, read_entity_model_hash64));
        assert_eq!([who(&s, car), who(&s, far)], [[0xD21, 0xBE51, 0, 0xBAC], [0xD22, 0, 0, 0]], "nobody sees who sits beside from 400 m");
        let beside = s.sits(car, 1).unwrap();
        assert!(is_a_passenger(beside) && is_coop_managed_proxy_entity(beside) && only_traffics_driver_in(BASE, &s.t.table, car));
        say(1, vec![of(0, 0xD21), of(3, 0xBAC)]);
        s.updates(3);
        assert_eq!((who(&s, car), s.t.live(beside)), ([0xD21, 0, 0, 0xBAC], false));
        // Of one just listed the host's word is waited for a little, not for ever.
        let new = s.car(50.0);
        s.updates(20);
        assert_eq!(s.sits(new, 0), None);
        s.updates(40);
        assert!(s.sits(new, 0).is_some());
        // The car goes off the host's list.
        let behind = s.sits(car, 3).unwrap();
        s.slots.remove(0);
        s.updates(3);
        assert!(!s.t.live(behind) && passengers().is_empty());
    }

    /// The host says who drives and the title will not have them: it was the same one again and again. Nor is one who has the
    /// looks of a passer-by asked for a second time.
    #[test]
    fn another_one_is_asked_who_would_not_sit() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        let mut s = Street::new();
        let (car, beside) = (s.car(40.0), 0xBE51);
        say(1, vec![Rider { seat: 0, model: GULL, outfit: 0 }, Rider { seat: 1, model: beside, outfit: 0 }]);
        s.updates(20);
        assert_eq!(s.asked.iter().filter(|m| **m == GULL).count(), 1, "{:x?}", s.asked);
        assert!(s.sits(car, 0).is_some() && s.sits(car, 1).map(read_entity_model_hash64) == Some(beside));
        // One of two who are around is refused to the last time; then it is the other.
        let mut s = { drop(s); Street::new() };
        s.t.seats_people(4);
        for model in [0xF00D, 0xF00E] {
            s.thing(false, 20.0, model);
        }
        let car = s.car(60.0);
        s.updates(110);
        assert_eq!(s.asked.len(), 2, "{:x?}", s.asked);
        assert!(s.asked[0] != s.asked[1] && s.sits(car, 0).is_some());
    }

    /// A car that has not all its parts yet, or not that seat: the title reads a part that is not there, and puts a passenger
    /// into any seat that is free. Nobody is made for it.
    #[test]
    fn nobody_is_asked_for_a_seat_that_is_not_there() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        let mut s = Street::new();
        let (half_made, two_seats) = (s.car(40.0), s.car(50.0));
        s.t.seats(two_seats, 2);
        fake_title::take_parts(half_made);
        say(1, vec![Rider { seat: 0, model: 0xD21, outfit: 0 }]);
        say(2, [0, 1, 9].map(|seat| Rider { seat, model: 0xE0 + u64::from(seat), outfit: 0 }).to_vec());
        s.updates(30);
        s.asked.sort_unstable();
        assert_eq!((s.asked.clone(), s.sits(half_made, 0), passengers().len()), (vec![0xE0, 0xE1], None, 1));
        let one = s.t.make(Kind::Ped, HERE);
        assert_eq!(why_not_seated(BASE, &s.t.table, one, half_made, 0), Some(Refused::VehicleGoes));
        assert!(!warp_any_ped_into_vehicle(BASE, &s.t.table, one, half_made, 0) && fake_title::sits_in(one).is_none());
    }

    /// A wreck is not driven by somebody alive; who was in it stays.
    #[test]
    fn nobody_is_made_for_a_wreck() {
        let mut s = Street::new();
        let (wreck, burns) = (s.car(40.0), s.car(50.0));
        s.slots[0].veh_flags |= crate::coop::WORLD_ENT_FLAG_VEH_WRECKED | crate::coop::WORLD_ENT_FLAG_VEH_ON_FIRE;
        s.updates(20);
        let was = s.sits(burns, 0);
        s.slots[1].veh_flags |= crate::coop::WORLD_ENT_FLAG_VEH_WRECKED | crate::coop::WORLD_ENT_FLAG_VEH_ON_FIRE;
        s.updates(20);
        assert!(s.sits(wreck, 0).is_none() && was.is_some() && s.sits(burns, 0) == was, "{:x?}", s.asked);
    }

    /// An older host says that each of its cars whose engine runs is a wreck: half of those that went by had nobody in them.
    #[test]
    fn a_car_that_only_has_the_mark_of_a_wreck_is_driven() {
        let mut s = Street::new();
        let car = s.car(40.0);
        s.slots[0].veh_flags |= crate::coop::WORLD_ENT_FLAG_VEH_WRECKED;
        s.updates(20);
        assert!(s.sits(car, 0).is_some(), "{:x?}", s.asked);
    }

    /// The title took a car of the host's away, and made another where it was.
    #[test]
    fn a_car_where_another_was_has_a_driver_of_its_own() {
        let mut s = Street::new();
        let car = s.car(40.0);
        s.updates(20);
        let was = s.sits(car, 0).unwrap();
        let number = fake_title::number(was);
        fake_title::is_out(was);
        fake_title::set_health_to(was, 0.0);
        fake_title::renumber(car);
        s.slots[0].net_id = 77;
        s.updates(20);
        // (Somebody else may be where they were.)
        assert!(s.sits(car, 0).is_some_and(|ped| fake_title::number(ped) != number));
        assert!(!s.t.live(was) || fake_title::number(was) != number, "nobody lies in the road for it");
    }

    /// Full to the last place but those left alone: the passengers make room one by one, and not all of them at once, and
    /// again at the next update.
    #[test]
    fn passengers_make_room_one_by_one() {
        use crate::coop::{Rider, leonida_riders_for_tests as say};
        let mut s = Street::new();
        for i in 0..10u32 {
            s.car(30.0 + i as f32);
            say(i + 1, [0, 1, 2].map(|seat| Rider { seat, model: 0xE0, outfit: 0 }).to_vec());
        }
        s.updates(60);
        assert_eq!((s.driven(), passengers().len()), (10, 20));
        let room = |s: &Street, taken| {
            fake_title::set_taken(&s.t.table, false, taken);
            let all = drivers_wanted(BASE, &s.t.table, &s.slots, HERE, |_| true);
            (all.most, all.passengers)
        };
        let full = trainer::safe_read::<u32>((trainer::safe_read::<u64>((BASE + s.t.table.ped_pool) as usize).unwrap() + 16) as usize).unwrap() - PEOPLE_LEFT as u32;
        assert_eq!([full, full + 1, full + 20, full + 23].map(|taken| room(&s, taken)), [(10, 20), (10, 19), (10, 0), (7, 0)]);
    }

    /// Those who hold a place among what scripts hold make room for the title's own mission, which ends the game otherwise.
    #[test]
    fn what_scripts_hold_has_room_for_the_titles_own() {
        let mut s = Street::new();
        for i in 0..20 {
            s.car(30.0 + i as f32);
        }
        s.updates(60);
        s.t.has_what_scripts_hold();
        let most = |s: &Street, held| {
            fake_title::set_held_by_scripts(held);
            drivers_wanted(BASE, &s.t.table, &s.slots, HERE, |_| true).most
        };
        // (It is not known that they take a place each.)
        assert_eq!([most(&s, DRIVERS_HELD_FULL), most(&s, DRIVERS_HELD_FULL + 8)], [20, 20]);
        PEOPLE_HELD.lock().unwrap().said = true;
        let now = [most(&s, DRIVERS_HELD_FULL), most(&s, DRIVERS_HELD_FULL + 8)];
        PEOPLE_HELD.lock().unwrap().said = false;
        most(&s, 0);
        assert_eq!(now, [20, 12]);
    }

    /// A player who drives towards a car that waits for its driver sees it in time.
    #[test]
    fn who_drives_at_a_car_sees_it_in_time() {
        let mut car = leonida_streets_tests::slot(1, [HERE[0] + 60.0, HERE[1], HERE[2]]);
        let soon = |car: &CoopWorldSyncSlot, mps| meets_them_soon(car, HERE, [mps, 0.0, 0.0]);
        assert_eq!([0.0, 28.0, 40.0, -40.0].map(|mps| soon(&car, mps)), [false, false, true, false]);
        car.last_vel = [-28.0, 0.0, 0.0];
        assert!(soon(&car, 28.0));
        car.target_pos[0] = HERE[0] + 11.0;
        assert!(soon(&car, 0.0));
    }

    /// A car the title just made is not seen going by itself: it comes into sight with its driver. If none will sit it is
    /// seen without one after a while, and right before the player it is never kept from them.
    #[test]
    fn a_car_comes_into_sight_with_its_driver() {
        let mut s = Street::new();
        s.t.seats_people(1);
        let (car, near) = (s.car(60.0), s.car(6.0));
        let seen = |car| fake_title::is_there_for_all(car)[1];
        let mut hidden = 0;
        for _ in 0..40 {
            s.updates(1);
            assert!(seen(near) && seen(car) == s.sits(car, 0).is_some());
            hidden += usize::from(!seen(car));
            let people = [near, car].map(|car| s.sits(car, 0));
            assert!(people.into_iter().flatten().all(seen), "nor its driver");
        }
        assert!((2..15).contains(&hidden), "{hidden} updates");
        s.t.seats_people(u32::MAX);
        let never = s.car(70.0);
        s.updates(60);
        assert!(!seen(never));
        ensure_coop_vehicle_visible_and_lod0_ex(BASE, &s.t.table, never, false, true);
        assert!(!seen(never), "nor by what shows the cars again and again");
        s.updates(20);
        assert!(seen(never) && s.sits(never, 0).is_none());
        // Nor is one hidden that was seen.
        s.updates(60);
        assert!(seen(never));
    }

    /// One who fell out of the seat goes back to it, for the host's still drives. Not while a player pulls them out.
    #[test]
    fn a_driver_who_got_out_is_put_back() {
        let mut s = Street::new();
        let (car, near) = (s.car(60.0), s.car(4.0));
        s.updates(20);
        let was = [car, near].map(|car| s.sits(car, 0).unwrap());
        was.iter().for_each(|ped| fake_title::is_out(*ped));
        let asked = s.asked.len();
        s.updates(SITS_LOOKED_AT as usize + 3);
        assert_eq!(([car, near].map(|car| s.sits(car, 0)), s.asked.len()), ([Some(was[0]), None], asked));
        // And one the title took away is made anew.
        fake_title::is_out(was[0]);
        fake_title::remove(was[0]);
        s.updates(SITS_LOOKED_AT as usize + 8);
        assert!(s.sits(car, 0).is_some());
    }

    /// The host's side: who sits in its cars, by seat and model, but no player and nothing of theirs.
    #[test]
    fn a_host_says_who_sits_in_its_cars() {
        let t = title();
        let me = t.player(HERE);
        let [mine, friends, street, parked] = std::array::from_fn(|i| t.make(Kind::Vehicle, [HERE[0] + 9.0 * i as f32, HERE[1], HERE[2]]));
        let sits = |veh, seat, model| {
            let ped = t.make(Kind::Ped, HERE);
            fake_title::set_model(ped, model);
            t.sit(ped, veh, seat);
            ped
        };
        t.sit(me, mine, 0);
        let friend = sits(friends, 0, 0xF21);
        sits(street, 0, 0xD21);
        sits(street, 2, 0xBAC);
        t.is_an_animal(sits(street, 1, 0xD06));
        [mine, friends, street, parked].iter().for_each(|car| t.seats(*car, 4));
        let not = NotTold { vehicles: &[friends], people: &[friend], places: &[], models: &[], own_model: 0, driven: &[] };
        let (all, _) = who_rides(BASE, &t.table, HERE, &not, me);
        let rider = |seat, model| crate::coop::Rider { seat, model, outfit: 0 };
        let street = crate::coop::Riders { net_id: entity_number(&t.table, street), all: vec![rider(0, 0xD21), rider(2, 0xBAC)] };
        assert_eq!(all, [street]);
    }

    #[test]
    fn there_are_fewer_when_the_game_labours_or_is_full() {
        assert_eq!(drivers_there_may_be(44, 0, (300, 600), 1.0), 44);
        assert_eq!([200, 44, 30].map(|go| drivers_there_may_be(go, 0, (300, 600), 0.5)), [100, 40, 30]);
        // Thirty here and twenty places left beside those left alone: they stay, and twenty more may come.
        assert_eq!(drivers_there_may_be(200, 30, (540, 600), 1.0), 50);
        assert_eq!(drivers_there_may_be(44, 30, (590, 600), 1.0), 0);
        assert_eq!(drivers_there_may_be(44, 0, (0, 0), 1.0), 44, "a pool that cannot be read");
    }

    #[test]
    fn they_are_not_all_the_same_person() {
        let t = title();
        t.player(HERE);
        forget_all();
        let mut slots = Vec::new();
        for i in 0..20u32 {
            let mut slot = leonida_streets_tests::slot(i + 1, [HERE[0] + 5.0 * i as f32, HERE[1], HERE[2]]);
            slot.is_veh = i < 12;
            slot.ent_ptr = t.make(if i < 12 { Kind::Vehicle } else { Kind::Ped }, slot.target_pos);
            slot.veh_flags = crate::coop::WORLD_ENT_FLAG_HAS_DRIVER;
            // (Five sorts of passers-by, one of which may not drive.)
            slot.model_hash = 100 + u64::from(i % 5);
            slots.push(slot);
        }
        let all = drivers_wanted(BASE, &t.table, &slots, HERE, |model| model != 103);
        assert_eq!((all.to_have.len(), all.faces.clone()), (12, vec![100, 101, 102, 104]));
        let who: std::collections::BTreeSet<_> = (1..=12).filter_map(|id| all.model_for(id, 0)).collect();
        assert!(who.len() >= 3, "{who:?}");
        // The people around are others by the time the title has made one: it is still the one that was asked for.
        FACE_OF.lock().unwrap().clear();
        let first = face_of(&all, 3, 10, || 0);
        let others = Drivers { faces: vec![900, 901], ..Drivers::default() };
        assert_eq!([face_of(&others, 3, 14, || 0), face_of(&Drivers::default(), 3, 20, || 77)], [first; 2]);
        assert!([900, 901].contains(&face_of(&others, 3, 20 + FACE_KEPT, || 0)), "long after it is somebody else");
        assert_eq!(face_of(&Drivers::default(), 5, 4_000, || 0), 0, "nobody: asked again the next time");
        assert_eq!([face_of(&Drivers::default(), 5, 4_004, || 77), face_of(&all, 5, 4_008, || 0)], [77; 2]);
        FACE_OF.lock().unwrap().clear();
        // One that has nobody at the wheel at the host's gets nobody, and who sits there here goes.
        slots[0].veh_flags = 0;
        COOP_WS_DRIVER_PEDS.lock().unwrap().push((1, slots[0].ent_ptr, slots[12].ent_ptr));
        let now = drivers_wanted(BASE, &t.table, &slots, HERE, |_| true);
        assert!(!now.to_have.contains(&1) && now.lose == [slots[0].ent_ptr]);
        COOP_WS_DRIVER_PEDS.lock().unwrap().clear();
    }
}
