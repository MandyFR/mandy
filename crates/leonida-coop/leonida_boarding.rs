// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: getting into a vehicle by its door, this
// player into a friend's one (see docs/credits.md), and another player's character into the one they drive.
//
// Both had been put in the seat at once, while getting out has always been the title's own task. Here the title's task goes
// first, once, and the seat at once is what is left when it does not get there: the vehicle drives off, or time is up.

/// The longest a player or a character takes to the door, and to their seat in all. The title names the vehicle as theirs
/// from the opening of the door on: they were taken off it at the first of the two, about to sit, and put in the seat.
const TO_THE_DOOR_MS: u64 = 4_000;
const BY_THE_DOOR_MS: u64 = 8_000;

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
    if passenger_still_gets_in(away_m, speed, false, 0) && try_task_enter_vehicle_natural(base, rvas, ped, veh, seat) {
        *on_the_way = Some(Boarding { peer_id, veh, ped, seat, since_ms: hook_monotonic_ms() });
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
    if passenger_still_gets_in(away_m, speed, named.is_some(), hook_monotonic_ms().saturating_sub(b.since_ms)) {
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
        self.fresh && (0.8..=6.0).contains(&self.away_m) && self.speed < 1.0 && self.off_m < 1.5
    }

    /// Not once they drive off: the vehicle has to follow, and it waits for its driver.
    fn goes_on(self, elapsed_ms: u64) -> bool {
        elapsed_ms < time_to_get_in(self.named) && self.away_m <= 8.0 && self.speed < 1.5 && self.off_m < 2.5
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

/// The player is out of their vehicle, or gone.
fn forget_getting_in(peer_id: u32) {
    getting_in().retain(|g| g.peer_id != peer_id);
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
            // Those the engine clears before it sends a passenger to the door.
            for flag in [41, 223, PCF_DISABLE_VEHICLE_TRANSITIONS, 368, 369, 47] {
                set_ped_config_flag(base, rvas, ped, flag, false);
            }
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

#[cfg(test)]
mod leonida_boarding_tests {
    use super::*;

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

    const WHO: (u32, u64, u64) = (7, 0x20000, 0x30000);
    const BESIDE: AtTheDoor = AtTheDoor { fresh: true, away_m: 1.6, off_m: 0.1, speed: 0.0, named: false };

    #[test]
    fn a_character_goes_to_the_door_once() {
        let mut all = Vec::new();
        assert_eq!(get_in(&mut all, WHO, BESIDE, 1_000), GetIn::ByTheDoor);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 1_016), GetIn::Wait);
        // Later than the engine's "a moment ago": it is on its way all the same.
        assert_eq!(get_in(&mut all, WHO, AtTheDoor { fresh: false, ..BESIDE }, 4_900), GetIn::Wait);
        // Time is up, and no door open: the seat, and not the door again, whatever it does afterwards.
        assert_eq!(get_in(&mut all, WHO, BESIDE, 5_000), GetIn::AtOnce);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 5_016), GetIn::AtOnce);
        // Another vehicle, or out and in again: once more.
        assert_eq!(get_in(&mut all, (7, 0x20000, 0x40000), BESIDE, 6_000), GetIn::ByTheDoor);
        all.retain(|g| g.peer_id != 7);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 7_000), GetIn::ByTheDoor);
        // Each player on their own.
        assert_eq!(get_in(&mut all, (8, 0x50000, 0x60000), BESIDE, 7_010), GetIn::ByTheDoor);
        assert_eq!(get_in(&mut all, WHO, BESIDE, 7_020), GetIn::Wait);
    }

    #[test]
    fn a_player_who_drives_off_is_not_waited_for() {
        for seen in [
            AtTheDoor { speed: 2.0, ..BESIDE },
            AtTheDoor { off_m: 3.0, ..BESIDE },
            AtTheDoor { away_m: 9.0, ..BESIDE },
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
