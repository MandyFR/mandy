// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: getting into a vehicle by its door, this
// player into a friend's one (see docs/credits.md), and another player's character into the one they drive.
//
// Both had been put in the seat at once, while getting out has always been the title's own task. Here the title's task goes
// first, once, and the seat at once is what is left when it does not get there: the vehicle drives off, or time is up.
//
// The others are told in time: the title says "in a vehicle" once its door opens and "out of it" once it is shut again, and
// their copy of the player only began then, two seconds late.

/// The longest a player or a character takes to the door, and to their seat in all. The title names the vehicle as theirs
/// from the opening of the door on: they were taken off it at the first of the two, about to sit, and put in the seat.
const TO_THE_DOOR_MS: u64 = 4_000;
const BY_THE_DOOR_MS: u64 = 8_000;
/// Another player's character is told at the press of their key, and may have farther to go than this PC's own player.
const CHARACTER_TO_THE_DOOR_MS: u64 = 7_000;
/// The farthest a player is from a vehicle when the key sends them into it.
const KEY_REACHES_M: f32 = 12.0;
/// The engine lets a passenger walk to the door from 8 m, and round the vehicle: a metre of that.
const PASSENGER_WALKS_M: f32 = 7.0;

/// The title's task, too, has a time after which it does something else: later than any of ours.
const ENTER_TASK_MS: i32 = 10_000;

/// This PC's player, on their way to a seat of a friend's vehicle.
#[derive(Clone, Copy)]
struct Boarding {
    peer_id: u32,
    veh: u64,
    ped: u64,
    seat: i32,
    since_ms: u64,
    /// How far they were when they set out, in metres.
    from_m: f32,
}

impl Boarding {
    /// [`passenger_still_gets_in`], with half a second more for each metre beyond those the engine gives a passenger.
    fn still_gets_in(&self, away_m: f32, speed: f32, named: bool, elapsed_ms: u64) -> bool {
        let more_m = (self.from_m - PASSENGER_WALKS_M).clamp(0.0, KEY_REACHES_M);
        let more_ms = (more_m * 500.0) as u64;
        away_m.is_finite()
            && passenger_still_gets_in((away_m - more_m).max(0.0), speed, named, elapsed_ms.saturating_sub(more_ms))
    }
}

static BOARDING: Mutex<Option<Boarding>> = Mutex::new(None);

fn boarding() -> std::sync::MutexGuard<'static, Option<Boarding>> {
    BOARDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// One line of the log for each vehicle somebody got into, up to a number: no name, no address.
fn log_boarding(who: &str, how: std::fmt::Arguments) {
    const LINES: u32 = 60;
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < LINES {
        tracing::info!(target: "leonida_coop::meter", "online: {who} {how}");
    }
}

fn seconds_since(since_ms: u64) -> f32 {
    hook_monotonic_ms().saturating_sub(since_ms) as f32 / 1000.0
}

/// The passenger seat to take: the one asked for if nobody is in it, else the first free one. `None` in a full vehicle:
/// the title would throw whoever sits there out.
fn free_passenger_seat(taken: u16, seats: u8, wanted: i32) -> Option<i32> {
    let free = |seat: &i32| (1..i32::from(seats.min(16))).contains(seat) && taken & (1u16 << seat) == 0;
    Some(wanted).filter(free).or_else(|| (1..16).find(free))
}

/// How far `ped` is from `veh`, in metres, and how fast that goes, in m/s.
fn way_to_vehicle(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> Option<(f32, f32)> {
    let (_, _, _, from) = trainer::read_entity_basis_and_pos(ped, rvas)?;
    let (_, _, _, to) = trainer::read_entity_basis_and_pos(veh, rvas)?;
    let speed = length(read_entity_velocity_direct(base, rvas, veh).unwrap_or_default());
    let away = length(minus(to, from));
    (away.is_finite() && speed.is_finite()).then_some((away, speed))
}

/// How long they have, with the vehicle named as theirs or not yet.
fn time_to_get_in(named: bool) -> u64 {
    if named { BY_THE_DOOR_MS } else { TO_THE_DOOR_MS }
}

/// The engine's rule for a passenger, with its 180 updates of the game as [`time_to_get_in`]: on a slow PC they were nine
/// seconds.
fn passenger_still_gets_in(away_m: f32, speed: f32, named: bool, elapsed_ms: u64) -> bool {
    should_use_natural_passenger_entry(away_m, speed, elapsed_ms.saturating_mul(180) / time_to_get_in(named))
}

fn updates_to_ms(updates: u64, update_s: f32) -> u64 {
    (updates as f32 * update_s.max(0.0) * 1000.0) as u64
}

/// The seats of the vehicle this PC's player is in that somebody else than the other players' characters has. The engine
/// gives those the next free one, and counted the characters themselves: in its own seat each was in the way of itself, was
/// sent to the next one, found the first free again and went back, at every update of the game. Seen on a sports car, where
/// the next place is on the rear deck, lying.
fn seats_of_strangers(base: u64, rvas: &RvaTable, veh: u64) -> u16 {
    let players = COOP_ACTIVE_PEER_PROXIES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    read_veh_occupied_seats_mask(base, rvas, veh, &players).0
}

/// The door of a seat, as one of the engine's marks: the front two, then the rear two.
fn door_of_seat(seat: i32) -> u8 {
    if (0..4).contains(&seat) { 1 << seat } else { 0 }
}

/// Shuts the door of somebody who was put in their seat on the way through it: the title shuts it as the last thing of a
/// task they no longer have, and it stayed wide open.
fn shut_door_of_seat(base: u64, rvas: &RvaTable, veh: u64, seat: i32) {
    apply_remote_veh_door_mask_diff(base, rvas, veh, door_of_seat(seat), 0);
}

/// This PC's player gets into `veh`, which another player drives: by the door, or at once when it is too far or moves. Not
/// asked again while they are on their way. Whether they sit in it already.
fn board(base: u64, rvas: &RvaTable, ped: u64, veh: u64, peer_id: u32, wanted: i32) -> bool {
    let mut on_the_way = boarding();
    if on_the_way.is_some()
        || peer_id == 0
        || read_ped_vehicle_ptr(base, rvas, ped).is_some()
        || !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh)
    {
        return false;
    }
    let (taken, seats) = read_veh_occupied_seats_mask(base, rvas, veh, &[ped]);
    let (Some(seat), Some((away_m, speed))) =
        (free_passenger_seat(taken, seats, wanted), way_to_vehicle(base, rvas, ped, veh))
    else {
        return false;
    };
    if rvas.fn_clear_ped_tasks != 0 {
        // What the same press of the key made the title begin.
        // SAFETY: the title's own function, called on its thread.
        let clear: extern "system" fn(u64) =
            unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
        clear(ped);
    }
    ensure_warped_vehicle_ready(base, rvas, veh);
    let walks = Boarding { peer_id, veh, ped, seat, since_ms: hook_monotonic_ms(), from_m: away_m };
    if away_m <= KEY_REACHES_M
        && walks.still_gets_in(away_m, speed, false, 0)
        && try_task_enter_vehicle_natural(base, rvas, ped, veh, seat)
    {
        *on_the_way = Some(walks);
        return false;
    }
    drop(on_the_way);
    let sits = sit_down(base, rvas, ped, veh, peer_id, seat);
    log_boarding("this player", format_args!("put in a friend's vehicle at once ({sits}): {away_m:.1} m away, {speed:.1} m/s"));
    sits
}

/// At once, as it always was.
fn sit_down(base: u64, rvas: &RvaTable, ped: u64, veh: u64, peer_id: u32, seat: i32) -> bool {
    let sits = (warp_local_ped_into_vehicle(base, rvas, veh, seat) || seat_ped_in_any_passenger_seat(base, rvas, ped, veh))
        && read_ped_vehicle_ptr(base, rvas, ped) == Some(veh);
    if sits {
        crate::coop::set_ride_along_peer(peer_id);
    }
    sits
}

/// Follows the player to their seat, once an update of the game.
fn step_boarding(base: u64, rvas: &RvaTable) {
    let Some(b) = boarding().take() else {
        return;
    };
    if read_local_ped(base, rvas) != Some(b.ped)
        || !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, b.veh)
        || crate::coop::drives(b.peer_id, b.veh) == Some(false)
    {
        return;
    }
    let named = read_ped_vehicle_ptr(base, rvas, b.ped);
    if let Some(veh) = named {
        // The title names the vehicle from the opening of the door on, the seat once they sit.
        let seat = read_ped_seat_index_in_veh(base, rvas, veh, b.ped);
        if veh != b.veh || seat == 0 {
            return;
        }
        if seat > 0 {
            crate::coop::set_ride_along_peer(b.peer_id);
            log_boarding("this player", format_args!("in a friend's vehicle by the door, {:.1} s", seconds_since(b.since_ms)));
            return;
        }
    }
    let Some((away_m, speed)) = way_to_vehicle(base, rvas, b.ped, b.veh) else {
        return;
    };
    if b.still_gets_in(away_m, speed, named.is_some(), hook_monotonic_ms().saturating_sub(b.since_ms)) {
        *boarding() = Some(b);
    } else {
        let sits = away_m <= 12.0 && sit_down(base, rvas, b.ped, b.veh, b.peer_id, b.seat);
        if named.is_some() {
            shut_door_of_seat(base, rvas, b.veh, b.seat);
        }
        let after = seconds_since(b.since_ms);
        log_boarding(
            "this player",
            format_args!("not in a friend's vehicle by the door after {after:.1} s, put in the seat: {sits}; {away_m:.1} m away, {speed:.1} m/s"),
        );
    }
}

/// Whose vehicle the player gets into, and the seat, while the title names `veh` as theirs and no seat of it yet: without
/// it they are said to be at its wheel, and their PC takes it over.
fn boarding_into(veh: u64) -> Option<(u32, i8)> {
    boarding().filter(|b| b.veh == veh).map(|b| (b.peer_id, b.seat as i8))
}

/// Asks the title which vehicle this PC's player is on their way into: their character, the vehicle and the seat, 0 the
/// wheel; and whether they are on their way out of theirs (`leonida_hle::online::Title`).
type GetsInto = fn() -> Option<(u64, u64, i32)>;
type GetsOut = fn() -> bool;
static IN_AND_OUT: std::sync::OnceLock<(GetsInto, GetsOut)> = std::sync::OnceLock::new();

pub fn leonida_gets_in_and_out(into: GetsInto, out: GetsOut) {
    let _ = IN_AND_OUT.set((into, out));
}

/// Faster than this nobody opens a door to get out: who jumps is out once their seat is empty.
const STEPS_OUT_BELOW: f32 = 3.0;

/// The vehicle this PC's player was sent into by the title itself, at the press of the key, and its seat: a free one, of
/// a vehicle that stands. Who throws a driver out is said to be in when the title says so.
fn walks_to(base: u64, rvas: &RvaTable, ped: u64, sent: Option<(u64, u64, i32)>) -> Option<Boarding> {
    let (who, veh, seat) = sent?;
    if who != ped || !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh) {
        return None;
    }
    let (away_m, speed) = way_to_vehicle(base, rvas, ped, veh)?;
    let (taken, _) = read_veh_occupied_seats_mask(base, rvas, veh, &[ped]);
    let peer_id = crate::coop::player_at_the_wheel(veh).unwrap_or(0);
    let free = taken & (1u16 << seat.clamp(0, 15)) == 0 && (seat > 0 || peer_id == 0);
    (free && away_m <= KEY_REACHES_M && speed < 1.0)
        .then(|| Boarding { peer_id, veh, ped, seat, since_ms: hook_monotonic_ms(), from_m: away_m })
}

/// Whether the title may go on sending this player, `me`, to the seat `seat` of a vehicle a friend is at the wheel of:
/// to a free seat beside them. And to the wheel, if both set out for it before either heard of the other (`first`) and
/// this one has the higher number: of two claims made at once the same one counts.
fn goes_there(seat: i32, taken: u16, me: u32, friend: u32, first: bool) -> bool {
    if seat > 0 { taken & (1u16 << seat.min(15)) == 0 } else { first && me > friend }
}

/// The vehicle to whose wheel the title sends this player, nobody else having been at it when they set out.
static SET_OUT_FIRST: AtomicU64 = AtomicU64::new(0);

/// No friend is thrown out of their vehicle. The title's own way with the key is to drag the driver out, or to sit down
/// in their place while their character here is still on its way. So the player is sent to a free seat beside them
/// instead, from as far as the title sends them to the wheel; and when there is none, nothing comes of the key.
fn keep_off_the_wheel(base: u64, rvas: &RvaTable, ped: u64, sent: Option<(u64, u64, i32)>) {
    let to = sent.filter(|s| s.0 == ped && trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, s.1));
    let named = read_ped_vehicle_ptr(base, rvas, ped).is_some() || !crate::coop::leonida_wheels_are_kept();
    let Some((_, veh, seat)) = to.filter(|_| !named && boarding().is_none()) else {
        SET_OUT_FIRST.store(0, Ordering::Relaxed);
        return;
    };
    let Some(driver) = crate::coop::leonida_wheel_of(veh) else { return };
    let Some(friend) = driver else {
        SET_OUT_FIRST.store(if seat == 0 { veh } else { 0 }, Ordering::Relaxed);
        return;
    };
    let (taken, _) = read_veh_occupied_seats_mask(base, rvas, veh, &[ped]);
    let first = SET_OUT_FIRST.load(Ordering::Relaxed) == veh;
    if goes_there(seat, taken, crate::coop::local_peer_id(), friend, first) {
        return;
    }
    SET_OUT_FIRST.store(0, Ordering::Relaxed);
    if !board(base, rvas, ped, veh, friend, 1) && boarding().is_none() {
        if rvas.fn_clear_ped_tasks != 0 {
            // SAFETY: the title's own function, called on its thread.
            let clear: extern "system" fn(u64) =
                unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
            clear(ped);
        }
        log_boarding("this player", format_args!("stays out of a friend's vehicle: no free seat"));
    }
}

/// How long who gave a wheel up has to be out of the seat before they are sent out of it again.
const GIVES_UP_MS: u64 = 2_000;
static GAVE_UP_MS: AtomicU64 = AtomicU64::new(0);

/// This player sits at the wheel of `veh`, and it is a friend's by now: they were there first, or their claim made at the
/// same moment counts. The player goes on beside them, or gets out of a full vehicle. Whether the wheel is not theirs.
fn give_up_the_wheel(base: u64, rvas: &RvaTable, ped: u64, veh: u64) -> bool {
    if !crate::coop::leonida_wheels_are_kept() {
        return false;
    }
    let Some(friend) = crate::coop::leonida_wheel_is_anothers(veh) else { return false };
    let now_ms = hook_monotonic_ms();
    if now_ms.saturating_sub(GAVE_UP_MS.load(Ordering::Relaxed)) < GIVES_UP_MS {
        return true;
    }
    GAVE_UP_MS.store(now_ms, Ordering::Relaxed);
    let (taken, seats) = read_veh_occupied_seats_mask(base, rvas, veh, &[ped]);
    let seat = free_passenger_seat(taken, seats, 1);
    let sits = seat.is_some_and(|seat| sit_down(base, rvas, ped, veh, friend, seat));
    if !sits && try_task_leave_vehicle_natural(base, rvas, ped, veh) {
        leaves_by_the_door(veh);
    }
    log_boarding("this player", format_args!("gives the wheel back to a friend who had it, and sits beside them: {sits}"));
    true
}

/// How long a player whose seat is gone has to be out of it, and how far from the vehicle's middle, to be on foot. Between
/// two seats, and over a bump, the title names none for a moment.
const OUT_OF_SEAT_MS: u64 = 100;
const OUT_OF_SEAT_M: f32 = 0.9;
/// How long a player who was sent out by the door is believed to be on their way, while the title has them sitting.
const LEAVES_MS: u64 = 3_000;

/// This PC's player in a vehicle, as long as the title names one.
#[derive(Clone, Copy, Default)]
struct Sitting {
    veh: u64,
    /// Last seen in a seat of it.
    last_ms: u64,
    /// Sent out of it by the door.
    leaves_ms: Option<u64>,
    /// Said to be on foot, until they sit again.
    out: bool,
}

static SITTING: Mutex<Sitting> = Mutex::new(Sitting { veh: 0, last_ms: 0, leaves_ms: None, out: false });

fn sitting() -> std::sync::MutexGuard<'static, Sitting> {
    SITTING.lock().unwrap_or_else(|e| e.into_inner())
}

impl Sitting {
    /// They are on their way out of `veh`, if it is the one they sat in.
    fn leaves(&mut self, veh: u64, now_ms: u64) {
        if self.veh == veh && self.leaves_ms.is_none() {
            tracing::debug!(target: "leonida_coop::proxy", "this player gets out");
            self.leaves_ms = Some(now_ms);
        }
    }

    /// Whether they are getting out of `veh`, which the title still names. `beside`: farther from it than its seats.
    fn is_out(&mut self, veh: u64, seat: i8, beside: bool, now_ms: u64) -> bool {
        let leaves = self.veh == veh && self.leaves_ms.is_some_and(|at| now_ms.saturating_sub(at) < LEAVES_MS);
        if seat >= 0 {
            let leaves_ms = self.leaves_ms.filter(|_| leaves);
            *self = Self { veh, last_ms: now_ms, leaves_ms, out: leaves };
        } else if self.veh == veh {
            self.out |= leaves || (beside && now_ms.saturating_sub(self.last_ms) >= OUT_OF_SEAT_MS);
        } else {
            *self = Self::default();
        }
        self.out
    }
}

/// This PC's player was given the title's task to get out of `veh`.
fn leaves_by_the_door(veh: u64) {
    let mut sitting = sitting();
    sitting.leaves_ms = None;
    sitting.leaves(veh, hook_monotonic_ms());
}

/// What the others are told of this PC's player, who gets in or out: from the press of the key on when that is known, else
/// when the door opens, and as soon as their seat is empty.
fn say_in_time(base: u64, rvas: &RvaTable, ped: u64, cur_veh: Option<u64>, said: &mut crate::coop::LocalCoopFrame) {
    if let Some(veh) = cur_veh {
        let seat = read_ped_seat_index_in_veh(base, rvas, veh, ped);
        let way = way_to_vehicle(base, rvas, ped, veh);
        let beside = way.is_some_and(|(away_m, _)| away_m >= OUT_OF_SEAT_M);
        // From the press of the key on.
        if way.is_some_and(|(_, speed)| speed < STEPS_OUT_BELOW) && IN_AND_OUT.get().is_some_and(|ask| ask.1()) {
            sitting().leaves(veh, hook_monotonic_ms());
        }
        if sitting().is_out(veh, seat, beside, hook_monotonic_ms()) {
            say_on_foot(said);
        }
        return;
    }
    *sitting() = Sitting::default();
    let sent = IN_AND_OUT.get().and_then(|ask| ask.0());
    keep_off_the_wheel(base, rvas, ped, sent);
    let on_the_way = *boarding();
    if let Some(b) = on_the_way.or_else(|| walks_to(base, rvas, ped, sent))
        && b.ped == ped
        && trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, b.veh)
        && let Some((right, forward, up, at)) = trainer::read_entity_basis_and_pos(b.veh, rvas)
    {
        let turned = extract_yaw_pitch_roll_from_basis(right, forward, up);
        let vel = read_entity_velocity_direct(base, rvas, b.veh).unwrap_or_default();
        if let Some(rgb) = read_vehicle_primary_rgb_2tier(base, rvas, b.veh) {
            (said.veh_rgb, said.has_veh_rgb) = (rgb, true);
        }
        say_on_board(said, &b, read_entity_model_hash64(b.veh), at, turned, vel);
    }
}

/// As the title says it a moment later, when the door is shut.
fn say_on_foot(said: &mut crate::coop::LocalCoopFrame) {
    said.in_vehicle = false;
    said.seat_idx = -1;
    said.ride_host_peer_id = 0;
    (said.veh_model, said.veh_pos, said.veh_heading_deg) = (0, said.pos, said.heading_deg);
    (said.veh_pitch_deg, said.veh_roll_deg, said.veh_yaw_rate_deg_s) = (0.0, 0.0, 0.0);
    (said.veh_rgb, said.has_veh_rgb) = ([0; 3], false);
    (said.veh_steer_rad, said.veh_throttle_brake) = (0.0, 0);
    (said.veh_flags, said.veh_ext_flags, said.tire_burst_mask) = (0, 0, 0);
    said.action_flags &= !(crate::coop::ACT_IN_VEH | crate::coop::ACT_PASSENGER);
}

/// As the title says it a moment later, when the door opens. Not of somebody who fell or died on the way.
fn say_on_board(
    said: &mut crate::coop::LocalCoopFrame,
    b: &Boarding,
    model: u64,
    at: [f32; 3],
    (yaw, pitch, roll): (f32, f32, f32),
    vel: [f32; 3],
) {
    use crate::coop::{ACT_DEAD, ACT_IN_CUTSCENE, ACT_IN_INTERIOR, ACT_IN_VEH, ACT_PASSENGER, ACT_RAGDOLL};
    if (said.action_flags & (ACT_DEAD | ACT_RAGDOLL)) != 0 || model == 0 {
        return;
    }
    said.in_vehicle = true;
    said.seat_idx = b.seat as i8;
    said.ride_host_peer_id = b.peer_id;
    (said.veh_model, said.veh_pos, said.vel) = (model, at, vel);
    (said.veh_heading_deg, said.veh_pitch_deg, said.veh_roll_deg) = (yaw, pitch, roll);
    // Neither the walk to the door nor a weapon: both would take their character off its way.
    let sits = if b.seat > 0 { ACT_IN_VEH | ACT_PASSENGER } else { ACT_IN_VEH };
    said.action_flags = (said.action_flags & (ACT_IN_CUTSCENE | ACT_IN_INTERIOR)) | sits;
    said.stance = crate::coop::STANCE_STAND;
    (said.is_aiming, said.is_shooting, said.is_reloading, said.is_melee) = (false, false, false, false);
}

/// Another player's character, on its way to the wheel of the vehicle they drive.
struct GettingIn {
    peer_id: u32,
    ped: u64,
    veh: u64,
    since_ms: u64,
    /// Sitting, or put in the seat: by the door only once for each time they get in.
    over: bool,
}

static GETTING_IN: Mutex<Vec<GettingIn>> = Mutex::new(Vec::new());

/// What is seen of a player who has just got into the vehicle they drive, and of their character beside it.
#[derive(Clone, Copy, Debug)]
struct AtTheDoor {
    /// They got in a moment ago (`allow_natural_veh_boarding`), and the driver's seat is free here.
    fresh: bool,
    /// From the character to the vehicle's middle, and from there to where the vehicle is at its player's.
    away_m: f32,
    off_m: f32,
    /// Theirs, in m/s.
    speed: f32,
    /// The title names the vehicle as the character's: the door is open.
    named: bool,
}

impl AtTheDoor {
    /// Beside it: a character that was just made stands in its middle.
    fn begins(self) -> bool {
        self.fresh && (0.8..=KEY_REACHES_M).contains(&self.away_m) && self.speed < 1.0 && self.off_m < 1.5
    }

    /// Not once they drive off: the vehicle has to follow, and it waits for its driver.
    fn goes_on(self, elapsed_ms: u64) -> bool {
        let time = if self.named { BY_THE_DOOR_MS } else { CHARACTER_TO_THE_DOOR_MS };
        elapsed_ms < time && self.away_m <= KEY_REACHES_M + 2.0 && self.speed < 1.5 && self.off_m < 2.5
    }
}

/// What to do with a character that is not in its seat.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GetIn {
    /// Give it the title's task.
    ByTheDoor,
    /// It has it.
    Wait,
    /// Put it in the seat at once.
    AtOnce,
}

fn get_in(all: &mut Vec<GettingIn>, who: (u32, u64, u64), seen: AtTheDoor, now_ms: u64) -> GetIn {
    let (peer_id, ped, veh) = who;
    all.retain(|g| g.peer_id != peer_id || (g.ped, g.veh) == (ped, veh));
    if let Some(g) = all.iter_mut().find(|g| g.peer_id == peer_id) {
        g.over |= !seen.goes_on(now_ms.saturating_sub(g.since_ms));
        return if g.over { GetIn::AtOnce } else { GetIn::Wait };
    }
    let begins = seen.begins();
    all.push(GettingIn { peer_id, ped, veh, since_ms: now_ms, over: !begins });
    if begins { GetIn::ByTheDoor } else { GetIn::AtOnce }
}

fn getting_in() -> std::sync::MutexGuard<'static, Vec<GettingIn>> {
    GETTING_IN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The player is out of their vehicle, or gone. Whether their character was still on its way to the door.
fn forget_getting_in(peer_id: u32) -> bool {
    let mut all = getting_in();
    let on_its_way = all.iter().any(|g| g.peer_id == peer_id && !g.over);
    all.retain(|g| g.peer_id != peer_id);
    on_its_way
}

/// The player did not get in after all: their character is not to either.
fn turns_back(base: u64, rvas: &RvaTable, ped: u64) {
    if rvas.fn_clear_ped_tasks != 0 && read_ped_vehicle_ptr(base, rvas, ped).is_none() {
        // SAFETY: the title's own function, called on its thread.
        let clear: extern "system" fn(u64) =
            unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
        clear(ped);
    }
}

/// Whether the character of `peer` is on its way to the wheel of `veh` by the door: it is not to be put there, then. `sits`:
/// it is there.
fn gets_in_by_the_door(
    base: u64,
    rvas: &RvaTable,
    peer: &crate::coop::RemotePeerRenderState,
    ped: u64,
    veh: u64,
    sits: bool,
) -> bool {
    if sits {
        if let Some(g) = getting_in().iter_mut().find(|g| g.peer_id == peer.peer_id && !g.over) {
            g.over = true;
            log_boarding("another player's character", format_args!("at the wheel by the door, {:.1} s", seconds_since(g.since_ms)));
        }
        return false;
    }
    // From the water to a boat's wheel is no way the title's task is sure to find.
    if rvas.fn_task_enter_vehicle == 0 || is_boat(read_vehicle_type(veh, rvas)) {
        return false;
    }
    let Some((away_m, _)) = way_to_vehicle(base, rvas, ped, veh) else {
        return false;
    };
    let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(veh, rvas) else {
        return false;
    };
    let named = read_ped_vehicle_ptr(base, rvas, ped);
    let seen = AtTheDoor {
        fresh: peer.allow_natural_veh_boarding
            && named.is_none()
            && read_veh_driver_ped_safe(base, rvas, veh).is_none(),
        away_m,
        off_m: length(minus(at, peer.interp_veh_pos)),
        speed: length(peer.vel),
        named: named == Some(veh),
    };
    let who = (peer.peer_id, ped, veh);
    let mut all = getting_in();
    let was = all.iter().find(|g| (g.peer_id, g.ped, g.veh) == who).map(|g| g.over);
    let what = get_in(&mut all, who, seen, hook_monotonic_ms());
    drop(all);
    match what {
        GetIn::AtOnce => {
            if was == Some(false) && seen.named {
                shut_door_of_seat(base, rvas, veh, 0);
            }
            if was != Some(true) {
                log_boarding("another player's character", format_args!("put at the wheel at once: {seen:?}"));
            }
            false
        }
        GetIn::Wait => true,
        GetIn::ByTheDoor => {
            let_through_doors(base, rvas, ped);
            ensure_warped_vehicle_ready(base, rvas, veh);
            let _ = disarm_vehicle_theft_alarm_and_tracker(base, rvas, veh, false);
            if let Ok(mut loco) = COOP_PEER_LOCO_STATE.try_lock() {
                loco.retain(|e| e.peer_id != peer.peer_id);
            }
            let goes = try_task_enter_vehicle_natural(base, rvas, ped, veh, 0);
            if goes {
                note_proxy(peer.peer_id, "character sent to the door", veh, "its player got in", away_m);
            } else if let Some(g) = getting_in().iter_mut().find(|g| g.peer_id == peer.peer_id) {
                g.over = true;
            }
            goes
        }
    }
}

/// Clears the marks the engine keeps a character in its seat with, or out of it: those it clears itself before it sends a
/// passenger to the door.
fn let_through_doors(base: u64, rvas: &RvaTable, ped: u64) {
    for flag in [41, 223, PCF_DISABLE_VEHICLE_TRANSITIONS, 368, 369, 47] {
        set_ped_config_flag(base, rvas, ped, flag, false);
    }
}

/// Whether the character of a player who got out of `veh` is on its way out by the door too. The engine did it for the
/// vehicle the player drove, and for 90 updates: a passenger's character was put beside the car at once.
#[allow(clippy::too_many_arguments)]
fn gets_out_by_the_door(
    base: u64,
    rvas: &RvaTable,
    peer: &crate::coop::RemotePeerRenderState,
    ped: u64,
    veh: u64,
    away_m: f32,
    tick: u64,
    update_s: f32,
) -> bool {
    // Not once they run off, or fall.
    if (peer.action_flags & crate::coop::ACT_RAGDOLL) != 0
        || !should_use_natural_veh_boarding(away_m, peer.vel[0].hypot(peer.vel[1]))
    {
        return false;
    }
    let Ok(mut on_the_way) = COOP_PEER_BOARDING_SINCE.try_lock() else {
        return false;
    };
    let whose = |e: &(u32, u64, u64, u64, bool)| (e.0, e.1, e.2, e.4) == (peer.peer_id, ped, veh, false);
    if let Some(e) = on_the_way.iter().find(|e| whose(e)) {
        return updates_to_ms(tick.saturating_sub(e.3), update_s) < LEAVES_MS;
    }
    if !peer.allow_natural_veh_boarding {
        return false;
    }
    let_through_doors(base, rvas, ped);
    let goes = try_task_leave_vehicle_natural(base, rvas, ped, veh);
    if goes {
        on_the_way.retain(|e| e.0 != peer.peer_id);
        on_the_way.push((peer.peer_id, ped, veh, tick, false));
    }
    goes
}

#[cfg(test)]
mod leonida_boarding_tests {
    use super::*;
    use super::fake_title::{Kind, title};
    use crate::coop::{ACT_AIM, ACT_FIRE, ACT_IN_INTERIOR, ACT_IN_VEH, ACT_PASSENGER, ACT_RAGDOLL, ACT_RUN, LocalCoopFrame};

    #[test]
    fn nobody_is_thrown_out_of_a_full_vehicle() {
        assert_eq!(free_passenger_seat(0b0001, 4, 1), Some(1));
        assert_eq!(free_passenger_seat(0b0011, 4, 1), Some(2), "the front seat is taken");
        assert_eq!(free_passenger_seat(0b0101, 4, 3), Some(3));
        assert_eq!(free_passenger_seat(0b1111, 4, 1), None);
        assert_eq!(free_passenger_seat(0b0001, 1, 1), None, "one seat, the driver's");
        assert_eq!(free_passenger_seat(0, 0, 1), None);
        assert_eq!(free_passenger_seat(0b0001, 4, 9), Some(1), "no such seat");
    }

    /// What the engine makes of it, in `coop.rs` and in `hook.rs`: the seat of a player who says they are in `said`.
    fn seat_given(t: &fake_title::Title, car: u64, character: u64, said: i8) -> usize {
        let base = fake_title::BASE;
        let preferred = crate::coop::resolve_conflict_free_passenger_seat(said, seats_of_strangers(base, &t.table, car) | 1, 8);
        let (others, seats) = read_veh_occupied_seats_mask(base, &t.table, car, &[character]);
        crate::coop::resolve_conflict_free_passenger_seat(preferred, others, seats) as usize
    }

    #[test]
    fn a_passenger_stays_in_their_seat() {
        let t = title();
        let me = t.player([0.0; 3]);
        let car = t.make(Kind::Vehicle, [0.0; 3]);
        let (friend, stranger) = (t.make(Kind::Ped, [0.0; 3]), t.make(Kind::Ped, [0.0; 3]));
        *COOP_ACTIVE_PEER_PROXIES.lock().unwrap_or_else(|e| e.into_inner()) = vec![friend];
        t.sit(me, car, 0);
        t.seats(car, 4);
        assert_eq!(read_veh_occupied_seats_mask(fake_title::BASE, &t.table, car, &[friend]).1, 4, "it has a next one");
        for update in 0..4 {
            assert_eq!(seat_given(&t, car, friend, 1), 1, "update {update}");
            t.sit(friend, car, 1);
        }
        // Next to somebody of the story, in the one behind, and there they stay too.
        t.sit(stranger, car, 1);
        for update in 0..4 {
            assert_eq!(seat_given(&t, car, friend, 1), 2, "update {update}");
            t.sit(friend, car, 2);
        }
        COOP_ACTIVE_PEER_PROXIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// A friend's vehicle goes, and with it whose it was: the title may put any other there.
    #[test]
    fn whose_a_vehicle_was_goes_with_it() {
        let t = title();
        let _ = crate::coop::leave_lobby();
        crate::coop::host_lobby_ephemeral("Wheel").expect("a session");
        let me = t.player([0.0; 3]);
        let car = t.make(Kind::Vehicle, [30.0, 0.0, 0.0]);
        note_made(&t.table, car);
        const THEIRS: u64 = 0x7777_0000_0002;
        crate::coop::bind_local_veh_net_id(THEIRS, car);
        assert_eq!(crate::coop::resolve_veh_ptr_by_net_id(THEIRS), car);
        despawn_coop_entities(fake_title::BASE, &t.table, &[car], me, 0, &[]);
        assert_eq!(t.deleted(), [car]);
        assert_eq!(crate::coop::resolve_veh_ptr_by_net_id(THEIRS), 0);
        assert_ne!(crate::coop::claim_local_vehicle_ownership(car, 1), THEIRS);
        let _ = crate::coop::leave_lobby();
    }

    #[test]
    fn a_passenger_has_four_seconds_to_the_door_whatever_the_frame_rate() {
        assert!(passenger_still_gets_in(4.0, 0.0, false, 0) && passenger_still_gets_in(4.0, 2.9, false, 3_900));
        assert!(!passenger_still_gets_in(4.0, 0.0, false, TO_THE_DOOR_MS));
        for named in [false, true] {
            assert!(!passenger_still_gets_in(4.0, 3.0, named, 100), "it drives off");
            assert!(!passenger_still_gets_in(8.5, 0.0, named, 100));
        }
        assert_eq!((updates_to_ms(60, 0.05), updates_to_ms(60, 1.0 / 60.0)), (3_000, 1_000));
    }

    /// Who presses the key ten metres away walks to the seat beside the driver as to the wheel of an empty vehicle.
    #[test]
    fn a_passenger_walks_from_as_far_as_the_key_sends_a_driver() {
        let from = |from_m| Boarding { peer_id: 5, veh: 0x30000, ped: 0x20000, seat: 1, since_ms: 0, from_m };
        assert!(from(11.0).still_gets_in(11.0, 0.0, false, 0) && from(11.0).still_gets_in(11.9, 0.0, false, 5_900));
        assert!(!from(11.0).still_gets_in(12.5, 0.0, false, 100), "it is not where it was");
        assert!(!from(11.0).still_gets_in(2.0, 0.0, false, 6_000) && !from(11.0).still_gets_in(9.0, 3.5, false, 100));
        // From near by as it was, and what is no distance is none.
        for (away, ms) in [(4.0, 0), (4.0, 3_999), (4.0, 4_000), (7.9, 100), (8.5, 100)] {
            assert_eq!(from(4.0).still_gets_in(away, 0.0, false, ms), passenger_still_gets_in(away, 0.0, false, ms), "{away} {ms}");
        }
        assert!(!from(f32::NAN).still_gets_in(f32::NAN, 0.0, false, 0));
    }

    #[test]
    fn a_friend_at_the_wheel_stays_there() {
        // To the wheel: never once they are heard of; and of two who set out at once one alone goes on.
        assert!(!goes_there(0, 0, 9, 5, false) && !goes_there(0, 1, 5, 9, false));
        assert!(goes_there(0, 0, 9, 5, true) && !goes_there(0, 0, 5, 9, true));
        // Beside them, where nobody sits.
        assert!(goes_there(1, 0b0001, 5, 9, false) && goes_there(2, 0b0011, 5, 9, false));
        assert!(!goes_there(1, 0b0011, 9, 5, true));
    }

    #[test]
    fn nobody_is_taken_off_the_seat_they_are_about_to_sit_in() {
        assert!(passenger_still_gets_in(0.5, 0.1, true, TO_THE_DOOR_MS) && passenger_still_gets_in(0.5, 0.0, true, 7_900));
        assert!(!passenger_still_gets_in(0.5, 0.0, true, BY_THE_DOOR_MS));
        let through_the_door = AtTheDoor { fresh: false, named: true, away_m: 0.5, ..BESIDE };
        let mut all = Vec::new();
        assert_eq!(get_in(&mut all, WHO, BESIDE, 1_000), GetIn::ByTheDoor);
        assert_eq!(get_in(&mut all, WHO, through_the_door, 5_100), GetIn::Wait);
        assert_eq!(get_in(&mut all, WHO, through_the_door, 8_900), GetIn::Wait);
        assert_eq!(get_in(&mut all, WHO, through_the_door, 9_000), GetIn::AtOnce);
        assert!(ENTER_TASK_MS as u64 > BY_THE_DOOR_MS);
    }

    #[test]
    fn the_door_that_is_shut_is_the_one_of_the_seat() {
        use crate::coop::{DOOR_BIT_FL, DOOR_BIT_FR, DOOR_BIT_RL, DOOR_BIT_RR};
        assert_eq!([0, 1, 2, 3].map(door_of_seat), [DOOR_BIT_FL, DOOR_BIT_FR, DOOR_BIT_RL, DOOR_BIT_RR]);
        assert_eq!([-1, 4, 15].map(door_of_seat), [0; 3], "neither the bonnet nor the boot");
    }

    #[test]
    fn a_player_is_on_foot_once_their_seat_is_empty() {
        let mut s = Sitting::default();
        // The title names the vehicle at the opening of the door: getting in, not out.
        assert!(!s.is_out(9, -1, true, 1_000) && !s.is_out(9, -1, true, 3_000));
        assert!(!s.is_out(9, 0, false, 3_100));
        // No seat for a moment, or from one seat to the next.
        assert!(!s.is_out(9, -1, true, 3_150) && !s.is_out(9, 0, false, 3_190));
        assert!(!s.is_out(9, -1, false, 5_000), "not beside the vehicle yet");
        assert!(s.is_out(9, -1, true, 5_016));
        assert!(s.is_out(9, -1, false, 5_032), "said once, it holds");
        assert!(!s.is_out(9, 1, false, 5_100), "in again");
        assert!(!s.is_out(8, -1, true, 9_000), "another vehicle's door");
        assert!(!s.is_out(9, -1, true, 9_100));
    }

    #[test]
    fn a_player_sent_out_by_the_door_is_on_foot_from_the_key_on() {
        let mut s = Sitting::default();
        assert!(!s.is_out(9, 1, false, 1_000));
        s.leaves_ms = Some(1_000);
        assert!(s.is_out(9, 1, false, 1_016) && s.is_out(9, 1, false, 3_900));
        assert!(s.is_out(9, -1, false, 3_950));
        // They stayed: said to sit again.
        assert!(!s.is_out(9, 1, false, 4_000) && s.leaves_ms.is_none());
    }

    #[test]
    fn the_others_hear_of_it_as_the_title_says_it_later() {
        let walks = LocalCoopFrame {
            pos: [10.0, 20.0, 3.0],
            vel: [2.0, 0.0, 0.0],
            action_flags: ACT_RUN | ACT_AIM | ACT_FIRE | ACT_IN_INTERIOR,
            is_shooting: true,
            stance: crate::coop::STANCE_CROUCH,
            seat_idx: -1,
            ..LocalCoopFrame::default()
        };
        let b = Boarding { peer_id: 5, veh: 0x30000, ped: 0x20000, seat: 1, since_ms: 0, from_m: 3.0 };
        let mut said = walks.clone();
        say_on_board(&mut said, &b, 77, [12.0, 20.0, 3.0], (90.0, 1.0, 2.0), [0.0; 3]);
        assert!(said.in_vehicle && !said.is_shooting);
        assert_eq!((said.seat_idx, said.ride_host_peer_id, said.veh_model), (1, 5, 77));
        assert_eq!((said.pos, said.veh_pos, said.vel), (walks.pos, [12.0, 20.0, 3.0], [0.0; 3]));
        assert_eq!(said.action_flags, ACT_IN_VEH | ACT_PASSENGER | ACT_IN_INTERIOR);
        assert_eq!(said.stance, crate::coop::STANCE_STAND);
        // Behind the wheel of their own.
        let mut drives = walks.clone();
        let own = Boarding { peer_id: 0, seat: 0, ..b };
        say_on_board(&mut drives, &own, 77, [12.0, 20.0, 3.0], (90.0, 1.0, 2.0), [0.0; 3]);
        assert_eq!((drives.seat_idx, drives.ride_host_peer_id), (0, 0));
        assert_eq!(drives.action_flags, ACT_IN_VEH | ACT_IN_INTERIOR);
        let mut fell = LocalCoopFrame { action_flags: ACT_RAGDOLL, ..walks.clone() };
        say_on_board(&mut fell, &b, 77, [12.0, 20.0, 3.0], (0.0, 0.0, 0.0), [0.0; 3]);
        assert!(!fell.in_vehicle, "they fell on the way");

        let mut out = LocalCoopFrame { veh_flags: 3, veh_throttle_brake: 100, tire_burst_mask: 1, has_veh_rgb: true, ..said.clone() };
        say_on_foot(&mut out);
        assert_eq!((out.in_vehicle, out.seat_idx, out.ride_host_peer_id, out.veh_model), (false, -1, 0, 0));
        assert_eq!((out.veh_pos, out.veh_flags, out.veh_throttle_brake, out.tire_burst_mask), (out.pos, 0, 0, 0));
        assert_eq!(out.action_flags, ACT_IN_INTERIOR);
        assert!(!out.has_veh_rgb);
    }

    const WHO: (u32, u64, u64) = (7, 0x20000, 0x30000);
    const BESIDE: AtTheDoor = AtTheDoor { fresh: true, away_m: 1.6, off_m: 0.1, speed: 0.0, named: false };

    #[test]
    fn a_character_goes_to_the_door_once() {
        let mut all = Vec::new();
        assert_eq!(get_in(&mut all, WHO, BESIDE, 1_000), GetIn::ByTheDoor);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 1_016), GetIn::Wait);
        // Later than the engine's "a moment ago": it is on its way all the same.
        assert_eq!(get_in(&mut all, WHO, AtTheDoor { fresh: false, ..BESIDE }, 7_900), GetIn::Wait);
        // Time is up, and no door open: the seat, and not the door again, whatever it does afterwards.
        assert_eq!(get_in(&mut all, WHO, BESIDE, 8_000), GetIn::AtOnce);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 8_016), GetIn::AtOnce);
        // Another vehicle, or out and in again: once more.
        assert_eq!(get_in(&mut all, (7, 0x20000, 0x40000), BESIDE, 9_000), GetIn::ByTheDoor);
        all.retain(|g| g.peer_id != 7);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 10_000), GetIn::ByTheDoor);
        // Each player on their own.
        assert_eq!(get_in(&mut all, (8, 0x50000, 0x60000), BESIDE, 10_010), GetIn::ByTheDoor);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 10_020), GetIn::Wait);
        // From where the key reaches.
        assert_eq!(get_in(&mut Vec::new(), WHO, AtTheDoor { away_m: 11.0, ..BESIDE }, 0), GetIn::ByTheDoor);
    }

    #[test]
    fn a_player_who_drives_off_is_not_waited_for() {
        for seen in [
            AtTheDoor { speed: 2.0, ..BESIDE },
            AtTheDoor { off_m: 3.0, ..BESIDE },
            AtTheDoor { away_m: 15.0, ..BESIDE },
            AtTheDoor { speed: f32::NAN, ..BESIDE },
        ] {
            let mut all = Vec::new();
            assert_eq!(get_in(&mut all, WHO, BESIDE, 1_000), GetIn::ByTheDoor);
            assert_eq!(get_in(&mut all, WHO, seen, 1_500), GetIn::AtOnce);
            assert_eq!(get_in(&mut all, WHO, BESIDE, 1_516), GetIn::AtOnce, "nor sent again when they stop");
            assert_eq!(get_in(&mut Vec::new(), WHO, seen, 1_000), GetIn::AtOnce, "nor sent at all");
        }
        // Got in long ago, or made in the middle of the vehicle.
        for seen in [AtTheDoor { fresh: false, ..BESIDE }, AtTheDoor { away_m: 0.1, ..BESIDE }] {
            assert_eq!(get_in(&mut Vec::new(), WHO, seen, 1_000), GetIn::AtOnce);
        }
    }
}
