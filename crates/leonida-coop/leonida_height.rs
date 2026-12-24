// Leonida's rules for the height another player is seen at: included into `hook.rs`. Written for
// Leonida.
//
// Heights travel as exact metres in the world, so what puts a player in the air is what this PC does
// with them. Everything here is about that side, but for the jump flag, which the sender decides.

/// The title's gravity, m/s².
const GRAVITY_MPS2: f32 = 9.81;

/// A jump's own climb is over by then (45 steps, 0.75 s at 60 a second): what still rises walks
/// uphill or stands in a lift.
const JUMP_STEPS: u64 = 45;

/// Whether a player who says they jump does. Players of an engine that takes any climb faster than
/// 1.6 m/s for a jump say so all the way up a hill, a stair or a lift.
fn jump_is_real(ticks_since_jump: u64, vel_z: f32) -> bool {
    ticks_since_jump < JUMP_STEPS || vel_z.is_nan() || vel_z <= 1.2
}

/// The upward speed that takes a character still on the ground after its player's jump: enough to
/// come up to them, and theirs once they fall. A fixed 3.5 m/s sent it 0.6 m over them, and up again
/// while they came down.
fn jump_arc_speed(player_vz: f32, below_m: f32) -> f32 {
    if !player_vz.is_finite() || player_vz <= 0.0 {
        return player_vz.clamp(-12.0, 0.0);
    }
    player_vz.max((2.0 * GRAVITY_MPS2 * below_m.clamp(0.0, 3.0)).sqrt()).min(12.0)
}

/// Whether another player's packets stopped: the engine carries them on along their last speed for
/// this long, and then holds them where that led.
fn packets_are_late(extrapolated_ms: u32) -> bool {
    extrapolated_ms >= crate::coop::DEFAULT_HIGH_LATENCY_MAX_EXTRAP_MS
}

/// Where a player on foot whose packets stopped is to be, how fast and doing what: at a stand, and
/// not above where their character is. One cut off in the middle of a jump was held up there, or
/// lifted back each time it fell, until the next packet or for the 20 s before they are forgotten.
fn late_on_foot(cur: [f32; 3], held: [f32; 3], action_flags: u16) -> ([f32; 3], [f32; 3], u16) {
    use crate::coop::{ACT_JUMP, ACT_RUN, ACT_SPRINT, ACT_WALK};
    let z = if held[2] > cur[2] { cur[2] } else { held[2] };
    (
        [held[0], held[1], z],
        [0.0; 3],
        action_flags & !(ACT_JUMP | ACT_WALK | ACT_RUN | ACT_SPRINT),
    )
}

/// Each PC moves its own water, so what floats at another player's height floats over this one's
/// waves, or under them. Up to this far apart a boat or a swimmer is left to the water here.
const OWN_WATER_M: f32 = 1.5;

/// A boat, a jet ski, a canoe or a rowing boat, by its model's type.
fn is_boat(veh_type: Option<u8>) -> bool {
    matches!(veh_type, Some(9..=11))
}

/// Whether a swimming character `below_m` under its player's height is left to this PC's water: not
/// when the player dives or comes up.
fn floats_on_own_water(below_m: f32, player_vz: f32) -> bool {
    below_m.abs() <= OWN_WATER_M && player_vz.abs() < 1.0
}

/// Whether another player's vehicle keeps the height this PC gives it, instead of theirs: a boat,
/// on its water; on wheels when their packets stopped, or one cut off over a jump would hang there.
/// `veh_type` is the model's (`read_vehicle_type`).
fn vehicle_keeps_own_height(veh_type: Option<u8>, above_m: f32, extrapolated_ms: u32) -> bool {
    match veh_type {
        boat if is_boat(boat) => above_m.abs() <= OWN_WATER_M,
        Some(0 | 2 | 3 | 4 | 7 | 8) => packets_are_late(extrapolated_ms),
        _ => false,
    }
}

/// Whether a passenger whose driver is no player gets a vehicle of their own here: 2.5 s after they
/// got in, the engine's wait for a model. Until then the one they ride in may still be found.
fn passenger_gets_a_vehicle(waited_ticks: u64) -> bool {
    waited_ticks >= 150
}

/// Where a passenger no seat of the vehicle took is kept: over a boat, beside anything else.
fn place_beside(boat: bool, right: [f32; 3], at: [f32; 3]) -> [f32; 3] {
    if boat {
        [at[0], at[1], at[2] + 1.5]
    } else {
        [at[0] + right[0] * 2.2, at[1] + right[1] * 2.2, at[2] + 0.3]
    }
}

/// Takes along a passenger who sits in no seat, when the vehicle is more than 4 m gone: nothing
/// else moved the character, which stayed where the vehicle had been, in the air over the water.
fn keep_beside_vehicle(base: u64, rvas: &RvaTable, ped: u64, veh: u64, dt_s: f32) {
    let (Some((_, fwd, _, cur)), Some((right, _, _, at))) = (
        trainer::read_entity_basis_and_pos(ped, rvas),
        trainer::read_entity_basis_and_pos(veh, rvas),
    ) else {
        return;
    };
    let gone = (at[0] - cur[0]).hypot(at[1] - cur[1]).hypot(at[2] - cur[2]);
    if gone <= 4.0 {
        return;
    }
    let vel = read_entity_velocity_direct(base, rvas, veh).unwrap_or([0.0; 3]);
    let to = place_beside(is_boat(read_vehicle_type(veh, rvas)), right, at);
    let heading = (-fwd[0]).atan2(fwd[1]).to_degrees();
    let _ = move_coop_entity_smooth_3d(
        base, rvas, ped, rvas.ped_pool, to, heading, 0.0, 0.0, vel, dt_s,
    );
}

/// Who is held at their player's height, and until which step.
static HELD_UP: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());

/// Held this long before the floor is looked for again.
const HOLD_TICKS: u64 = 60;

fn hold_up(peer_id: u32, tick: u64) {
    if let Ok(mut held) = HELD_UP.try_lock() {
        held.retain(|&(id, until)| id != peer_id && until > tick);
        held.push((peer_id, tick + HOLD_TICKS));
    }
}

fn is_held_up(peer_id: u32, tick: u64) -> bool {
    HELD_UP
        .try_lock()
        .is_ok_and(|held| held.iter().any(|&(id, until)| id == peer_id && tick < until))
}

/// Whether this PC has ground or a floor under a player who is at `at`, their middle a metre up: a
/// lift that is on another floor here, or a place not loaded, has none. Yes when it cannot be asked.
fn has_floor(base: u64, rvas: &RvaTable, ped: u64, at: [f32; 3]) -> bool {
    rvas.fn_worldprobe_raycast_sync == 0
        || worldprobe_raycast_ground(base, rvas, ped, at, [0.0, 0.0, -1.0], 1.8).is_some()
}

/// Keeps a character at its player's height, going as they go, its own fall undone at every step.
#[allow(clippy::too_many_arguments)]
fn hold_at_height(
    base: u64,
    rvas: &RvaTable,
    peer_id: u32,
    ped: u64,
    cur: [f32; 3],
    to: [f32; 3],
    heading: f32,
    vel: [f32; 3],
    dt_s: f32,
) {
    let walked = COOP_PEER_LOCO_STATE.try_lock().is_ok_and(|mut loco| {
        loco.iter_mut()
            .find(|e| e.peer_id == peer_id)
            .is_some_and(|e| std::mem::take(&mut e.was_moving))
    });
    if walked && rvas.fn_clear_ped_tasks != 0 {
        // SAFETY: the title's own task clear, called on the game's thread as everywhere above.
        let clear: extern "system" fn(u64) =
            unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
        clear(ped);
    }
    let off = (to[0] - cur[0]).hypot(to[1] - cur[1]).hypot(to[2] - cur[2]);
    if off > 0.05 {
        let _ = move_coop_entity_smooth_3d(
            base, rvas, ped, rvas.ped_pool, to, heading, 0.0, 0.0, vel, dt_s,
        );
    }
    set_entity_velocity_native(base, rvas, ped, vel.map(|v| v.clamp(-6.0, 6.0)));
}

// The log of heights: `LEONIDA_LOG=info,leonida_coop::proxy=debug`, as for the vehicles.

/// How far off its player's height a character may be, and for how long, before it is said.
const HEIGHT_OFF_M: f32 = 1.5;
const HEIGHT_OFF_MS: u64 = 500;
const HEIGHT_SAID_EVERY_MS: u64 = 3_000;

/// Since when a character is off its player's height, and when that was last said.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HeightWatch {
    since_ms: Option<u64>,
    said_ms: Option<u64>,
}

impl HeightWatch {
    /// One step: whether to say it now.
    fn step(&mut self, above_m: f32, now_ms: u64) -> bool {
        if !(above_m.abs() > HEIGHT_OFF_M) {
            *self = Self::default();
            return false;
        }
        let since = *self.since_ms.get_or_insert(now_ms);
        let due = now_ms.saturating_sub(since) > HEIGHT_OFF_MS
            && self.said_ms.is_none_or(|said| now_ms.saturating_sub(said) >= HEIGHT_SAID_EVERY_MS);
        if due {
            self.said_ms = Some(now_ms);
        }
        due
    }
}

static HEIGHT_WATCH: Mutex<Vec<(u32, HeightWatch)>> = Mutex::new(Vec::new());

/// What is known of a player whose character is at the wrong height, the likeliest first.
struct HeightFacts {
    in_vehicle: bool,
    /// Their vehicle here, and the one their character sits in.
    vehicle: Option<u64>,
    seated_in: Option<u64>,
    seated_live: bool,
    late: bool,
    on_deck: bool,
    held: bool,
    action_flags: u16,
    ext_action_flags: u8,
    /// How fast they go up or down.
    vz: f32,
}

fn height_reason(f: &HeightFacts) -> &'static str {
    use crate::coop::{ACT_DEAD, ACT_JUMP, ACT_RAGDOLL, EXT_ACT_CLIMB, EXT_ACT_SWIM};
    match f.seated_in {
        Some(_) if !f.seated_live => return "it sits in a vehicle that is gone",
        Some(_) if !f.in_vehicle => return "it still sits in the vehicle its player left",
        Some(v) if f.vehicle.is_some_and(|own| own != v) => return "it sits in another vehicle",
        None if f.in_vehicle && f.vehicle.is_none() => return "their vehicle is not here",
        None if f.in_vehicle => return "it is not in its seat",
        _ => {}
    }
    let does = |flag| f.action_flags & flag != 0;
    let also = |flag| f.ext_action_flags & flag != 0;
    match () {
        () if f.late => "no packet for a while",
        () if does(ACT_DEAD) => "they are dead",
        () if does(ACT_RAGDOLL) => "they tumble",
        () if f.on_deck => "they stand on a boat",
        () if also(EXT_ACT_SWIM) => "they swim",
        () if also(EXT_ACT_CLIMB) => "they climb",
        () if does(ACT_JUMP) => "they jump",
        () if f.held => "no floor here",
        () if f.vz.abs() > 3.0 => "they fall or fly",
        () if f.in_vehicle => "their vehicle is off its height",
        () => "not known",
    }
}

/// Says when another player's character stays off the height its player is at: how far, and why as
/// far as is known. Looks at what the step before left.
fn report_height(
    base: u64,
    rvas: &RvaTable,
    peer: &crate::coop::RemotePeerRenderState,
    ped: u64,
    vehicle: Option<u64>,
    dist_m: f32,
    tick: u64,
) {
    if !proxy_log_on() {
        return;
    }
    let seated_in = read_ped_vehicle_ptr(base, rvas, ped);
    let seated_live = seated_in
        .is_some_and(|v| trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, v));
    // A seated character is where its vehicle is: compared with the vehicle's own place.
    let measured = if seated_live { seated_in.unwrap_or(ped) } else { ped };
    let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(measured, rvas) else {
        return;
    };
    let want = if peer.in_vehicle { peer.interp_veh_pos } else { peer.interp_pos };
    let above = at[2] - want[2];
    let due = HEIGHT_WATCH.try_lock().is_ok_and(|mut all| {
        let i = all.iter().position(|(id, _)| *id == peer.peer_id).unwrap_or_else(|| {
            if all.len() >= 32 {
                all.remove(0);
            }
            all.push((peer.peer_id, HeightWatch::default()));
            all.len() - 1
        });
        all[i].1.step(above, hook_monotonic_ms())
    });
    if !due {
        return;
    }
    let late = if peer.in_vehicle { &peer.evaluated_veh_pose } else { &peer.evaluated_ped_pose };
    let why = height_reason(&HeightFacts {
        in_vehicle: peer.in_vehicle,
        vehicle,
        seated_in,
        seated_live,
        late: late.as_ref().is_some_and(|p| packets_are_late(p.extrapolated_ms)),
        on_deck: is_on_deck(peer.peer_id),
        held: is_held_up(peer.peer_id, tick),
        action_flags: peer.action_flags,
        ext_action_flags: peer.ext_action_flags,
        vz: peer.vel[2],
    });
    let kind = vehicle.or(seated_in.filter(|_| seated_live)).and_then(|v| read_vehicle_type(v, rvas));
    tracing::debug!(
        target: PROXY_LOG,
        "player {:08x}: character {above:+.1} m off their height ({why}), vehicle type {kind:?}, \
         actions {:#06x} {:#04x}, up at {:.1} m/s, {dist_m:.0} m away",
        peer.peer_id, peer.action_flags, peer.ext_action_flags, peer.vel[2]
    );
}

/// Forgets every player, with the session.
fn clear_height_state() {
    if let Ok(mut held) = HELD_UP.lock() {
        held.clear();
    }
    if let Ok(mut all) = HEIGHT_WATCH.lock() {
        all.clear();
    }
    clear_deck_state();
    FALLS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    fallen().clear();
    getting_up().clear();
    KEPT_ON_FEET.lock().unwrap_or_else(|e| e.into_inner()).clear();
    forget_canopies();
}

#[cfg(test)]
mod leonida_height_tests {
    use super::*;
    use crate::coop::{ACT_AIM, ACT_JUMP, ACT_RUN};

    #[test]
    fn running_uphill_is_not_a_jump() {
        // 5 m/s up a 20 degree street, and up a stair: neither the flag nor the climb says jump.
        for climb in [1.3, 1.7, 2.9] {
            assert!(!says_jump(Some((0, 0)), climb), "{climb} m/s up");
            assert!(!is_coop_remote_jumping(ACT_RUN, climb));
        }
        // The title's own word for it, on the way up and down.
        for (config, reset) in [(0x02, 0), (0x04, 0), (0, 0x80), (0, 0x100)] {
            assert!(says_jump(Some((config, reset)), -3.0));
        }
        assert!(is_coop_remote_jumping(ACT_JUMP | ACT_RUN, -3.0));
        // Not known: the climb is all there is.
        assert!(says_jump(None, 4.5) && !says_jump(None, 1.0));
    }

    #[test]
    fn a_jump_that_goes_on_rising_is_a_hill() {
        assert!(jump_is_real(0, 4.6) && jump_is_real(20, 2.0));
        assert!(!jump_is_real(60, 1.8), "an older engine's player, a second up the hill");
        assert!(jump_is_real(60, -8.0), "a long fall after a jump off a roof");
    }

    #[test]
    fn a_character_helped_up_does_not_go_over_its_player() {
        for below in [0.1f32, 0.3, 0.6, 1.0] {
            let v = jump_arc_speed(0.5, below);
            let rise = v * v / (2.0 * GRAVITY_MPS2);
            assert!((rise - below).abs() < 0.02, "{rise} m for {below} m");
        }
        assert_eq!(jump_arc_speed(4.6, 0.2), 4.6);
        assert_eq!(jump_arc_speed(-4.0, 0.3), -4.0, "its player comes down");
        assert_eq!(jump_arc_speed(f32::NAN, 0.3).max(0.0), 0.0);
        assert!(jump_arc_speed(1e9, 1e9) <= 12.0);
    }

    #[test]
    fn a_player_cut_off_in_a_jump_comes_down() {
        let (pos, vel, flags) =
            late_on_foot([10.0, 5.0, 3.0], [11.0, 5.0, 3.9], ACT_JUMP | ACT_RUN | ACT_AIM);
        assert_eq!((pos, vel, flags), ([11.0, 5.0, 3.0], [0.0; 3], ACT_AIM));
        // Their place is below: the character goes there.
        assert_eq!(late_on_foot([0.0, 0.0, 3.0], [0.0, 0.0, 1.0], 0).0[2], 1.0);
        assert!(!packets_are_late(0) && !packets_are_late(120) && packets_are_late(180));
    }

    #[test]
    fn what_flies_stays_up_when_its_packets_stop_and_what_rolls_comes_down() {
        for road in [0, 2, 7] {
            assert!(vehicle_keeps_own_height(Some(road), 0.8, 180), "type {road}");
            assert!(!vehicle_keeps_own_height(Some(road), 0.8, 60), "heard from");
        }
        for up in [1, 5, 6, 15] {
            assert!(!vehicle_keeps_own_height(Some(up), 0.8, 180), "type {up}");
        }
        assert!(!vehicle_keeps_own_height(None, 0.8, 180));
    }

    #[test]
    fn a_passenger_without_a_seat_or_a_vehicle_is_not_left_behind() {
        assert!(!passenger_gets_a_vehicle(0) && !passenger_gets_a_vehicle(149));
        assert!(passenger_gets_a_vehicle(150));
        let (right, at) = ([0.0, 1.0, 0.0], [10.0, 20.0, 3.0]);
        assert_eq!(place_beside(true, right, at), [10.0, 20.0, 4.5]);
        assert_eq!(place_beside(false, right, at), [10.0, 22.2, 3.3]);
        // Within the 4 m where it is left alone, so it is not moved twice.
        for boat in [true, false] {
            let to = place_beside(boat, right, at);
            assert!((0..3).map(|i| (to[i] - at[i]).powi(2)).sum::<f32>().sqrt() < 4.0);
        }
    }

    #[test]
    fn a_wrong_height_is_said_after_half_a_second_and_not_at_every_step() {
        let mut watch = HeightWatch::default();
        assert!(!watch.step(2.0, 1_000) && !watch.step(2.0, 1_400));
        assert!(!watch.step(0.2, 1_450), "back: a jump");
        assert!(!watch.step(-2.0, 1_500) && !watch.step(-2.0, 2_000));
        let said = (2_001..8_000).filter(|&ms| watch.step(-2.0, ms)).count();
        assert_eq!(said, 2);
        assert!(!watch.step(f32::NAN, 9_000));
    }

    #[test]
    fn the_reason_said_is_the_likeliest() {
        let facts = |change: fn(&mut HeightFacts)| {
            let mut f = HeightFacts {
                in_vehicle: false,
                vehicle: None,
                seated_in: None,
                seated_live: false,
                late: false,
                on_deck: false,
                held: false,
                action_flags: 0,
                ext_action_flags: 0,
                vz: 0.0,
            };
            change(&mut f);
            height_reason(&f)
        };
        assert_eq!(facts(|_| ()), "not known");
        assert_eq!(facts(|f| f.in_vehicle = true), "their vehicle is not here");
        assert_eq!(facts(|f| (f.in_vehicle, f.vehicle) = (true, Some(7))), "it is not in its seat");
        assert_eq!(facts(|f| f.seated_in = Some(7)), "it sits in a vehicle that is gone");
        assert_eq!(
            facts(|f| (f.seated_in, f.seated_live) = (Some(7), true)),
            "it still sits in the vehicle its player left"
        );
        assert_eq!(facts(|f| (f.late, f.action_flags) = (true, ACT_JUMP)), "no packet for a while");
        assert_eq!(facts(|f| f.held = true), "no floor here");
    }

    #[test]
    fn a_player_with_no_floor_here_is_held_a_second_at_a_time() {
        const PEER: u32 = 0xFFFF_0001;
        assert!(!is_held_up(PEER, 100));
        hold_up(PEER, 100);
        assert!(is_held_up(PEER, 100) && is_held_up(PEER, 159));
        assert!(!is_held_up(PEER, 160) && !is_held_up(PEER + 1, 100));
    }

    #[test]
    fn a_boat_and_a_swimmer_float_on_the_water_of_this_pc() {
        for boat in [9, 10, 11] {
            // The waves differ by that much; a boat on its trailer or up a slipway by more.
            assert!(vehicle_keeps_own_height(Some(boat), 1.2, 0));
            assert!(vehicle_keeps_own_height(Some(boat), -1.2, 0));
            assert!(!vehicle_keeps_own_height(Some(boat), 4.0, 0));
        }
        assert!(!vehicle_keeps_own_height(Some(0), 0.4, 0), "a car on a slope");
        assert!(!vehicle_keeps_own_height(Some(9), f32::NAN, 0));
        assert!(floats_on_own_water(0.9, 0.3) && floats_on_own_water(-0.9, -0.3));
        assert!(!floats_on_own_water(-1.0, -2.0), "dives");
        assert!(!floats_on_own_water(-4.0, 0.0), "well under");
        // On a pontoon a metre over the character that fell in: raised, whatever the water.
        assert!(should_elevate_coop_ped_to_ledge_ex(0.5, 0.0, 1.0, false, false));
        assert!(!should_elevate_coop_ped_to_ledge_ex(0.5, 0.0, 0.4, false, false), "a wave");
    }
}
