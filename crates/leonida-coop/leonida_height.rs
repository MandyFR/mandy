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
