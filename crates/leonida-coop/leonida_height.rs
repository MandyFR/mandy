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

#[cfg(test)]
mod leonida_height_tests {
    use super::*;
    use crate::coop::{ACT_JUMP, ACT_RUN};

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
}
