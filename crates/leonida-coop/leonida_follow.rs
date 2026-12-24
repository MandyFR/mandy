// One of the host's vehicles is brought along the way it truly took, and is where it is now for whoever is about to touch it:
// included into `hook.rs`. Written for Leonida. (Where that is: `leonida_path.rs`.)
//
// What is shown a tenth of a second late is a metre and a half behind where the host has it, at 50 km/h. That is not seen; but
// who drives into it there would hit nothing at the host's, or hit it when it is over here. So what comes near this player's
// vehicle, or runs at them on foot, is shown where it is now, by a guess of a few hundredths of a second as the players are;
// it goes there, and back, a quarter faster or slower for a moment. Not an aircraft: nobody drives into one.

/// So near this player's vehicle one is where it is now; and one that will be so near within so long.
const WHEEL_TO_WHEEL_M: f32 = 10.0;
const MEETS_M: f32 = 6.0;
const MEETS_S: f32 = 0.9;
/// The same for a player on foot: it runs at them.
const RUNS_AT_M: f32 = 2.5;
/// Once it is so, until it is this much farther.
const LEAVES: f32 = 1.4;

/// Whether one at `at` that goes `goes` is about to be touched by this player, who is at `me` and goes `my_way`. `was`: it was
/// so until now.
pub(crate) fn may_be_touched(
    (at, goes): ([f32; 3], [f32; 3]),
    (me, my_way, drives): ([f32; 3], [f32; 3], bool),
    was: bool,
) -> bool {
    let more = if was { LEAVES } else { 1.0 };
    if !near(at, me, 90.0) || (at[2] - me[2]).abs() > 6.0 {
        return false;
    }
    if drives && near(at, me, WHEEL_TO_WHEEL_M * more) {
        return true;
    }
    // Where they are nearest to each other in the next moment, if both go on.
    let less = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|i| a[i] - b[i]) };
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f32>();
    let (apart, by) = (less(at, me), less(goes, my_way));
    let when = (-dot(apart, by) / dot(by, by).max(0.01)).clamp(0.0, MEETS_S);
    let then: [f32; 3] = std::array::from_fn(|i| apart[i] + by[i] * when);
    dist3m(goes, [0.0; 3]) > 1.0 && near(then, [0.0; 3], more * if drives { MEETS_M } else { RUNS_AT_M })
}

/// The part of what is missing that is made good in a second, for what goes on wheels up and down as before.
const FOLLOWS: f32 = 8.0;
const FOLLOWS_THE_GROUND: f32 = 3.0;
const TURNS_AFTER: f32 = 7.0;
/// Farther off than this, in metres, and than it goes in a third of a second, it is put there; and turned away by more.
const PUT_OFF_M: f32 = 4.0;
const PUT_OFF_DEG: f32 = 75.0;
/// Slower than this one stands, and is held as before.
const HARDLY_GOES: f32 = 0.35;

/// How fast one is to go that is `off` from where it should be, where it goes `goes`: so that it is there soon, and by no
/// more than is seen as going.
pub(crate) fn along_the_path(off: [f32; 3], goes: [f32; 3], dt_s: f32, flies: bool) -> [f32; 3] {
    let gain = FOLLOWS.min(0.5 / dt_s.max(0.004));
    let up = if flies { gain } else { FOLLOWS_THE_GROUND.min(gain) };
    let mends = [off[0] * gain, off[1] * gain, off[2] * up];
    let most = 3.0 + 0.5 * dist3m(goes, [0.0; 3]);
    let part = (most / dist3m(mends, [0.0; 3]).max(0.001)).min(1.0);
    let fastest = [120.0, 120.0, if flies { 60.0 } else { 40.0 }];
    std::array::from_fn(|i| (goes[i] + mends[i] * part).clamp(-fastest[i], fastest[i]))
}

/// The host's vehicle `veh` is brought to where it is on its way. False: it stands, and is held as before.
fn keeps_to_its_path(
    base: u64,
    rvas: &RvaTable,
    veh: u64,
    seen: &menyoo_mp_proto::path::Seen,
    lean: Option<[f32; 2]>,
    dt_s: f32,
    now_ms: u64,
) -> bool {
    let Some((right, ahead, up, at)) = trainer::read_entity_basis_and_pos(veh, rvas) else { return false };
    let (heading, pitch, roll) = extract_yaw_pitch_roll_from_basis(right, ahead, up);
    let off: [f32; 3] = std::array::from_fn(|i| seen.pos[i] - at[i]);
    let speed = dist3m(seen.vel, [0.0; 3]);
    let turned = menyoo_mp_proto::shortest_angle_delta_deg(heading, seen.yaw_deg);
    if seen.put || dist3m(off, [0.0; 3]) > PUT_OFF_M + 0.33 * speed || turned.abs() > PUT_OFF_DEG {
        let [pitch, roll] = lean.unwrap_or([pitch.clamp(-45.0, 45.0), roll.clamp(-45.0, 45.0)]);
        let (right, ahead, up) = build_basis_from_yaw_pitch_roll(seen.yaw_deg, pitch, roll);
        let _ = write_entity_matrix_3d_safe(base, rvas, veh, right, ahead, up, seen.pos);
        commit_entity_phys_sync(base, rvas, veh);
        set_entity_velocity_native(base, rvas, veh, seen.vel);
        return true;
    }
    if speed < HARDLY_GOES {
        return false;
    }
    let flies = matches!(read_vehicle_type(veh, rvas), Some(1 | 5 | 6));
    let goes = along_the_path(off, seen.vel, dt_s, flies);
    let turns = match lean {
        Some(lean) => go_turned(base, rvas, veh, goes, seen.yaw_deg, lean, dt_s),
        None => read_entity_ang_vel_native(base, rvas, veh).is_some_and(|spin| {
            let turn = (seen.turns_deg_s + turned * TURNS_AFTER).to_radians().clamp(-4.0, 4.0);
            set_entity_vel_and_ang_vel_native(base, rvas, veh, goes, [spin[0], spin[1], turn])
        }),
    };
    if !turns {
        set_entity_velocity_native(base, rvas, veh, goes);
    }
    note_speed_given(base, rvas, veh, goes, now_ms);
    true
}

#[cfg(test)]
mod leonida_follow_tests {
    use super::*;

    const ME: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(right: f32, ahead: f32) -> [f32; 3] {
        [ME[0] + right, ME[1] + ahead, ME[2]]
    }

    #[test]
    fn what_is_about_to_be_touched_is_where_it_is_now() {
        let north = |v: f32| [0.0, v, 0.0];
        let (driving, on_foot) = ((ME, north(20.0), true), (ME, [0.0; 3], false));
        let is = |car, me| may_be_touched(car, me, false);
        assert!(is((at(0.0, 9.0), north(14.0)), driving), "the one ahead");
        assert!(is((at(3.5, 30.0), north(-14.0)), driving), "one that comes the other way");
        assert!(!is((at(0.0, 40.0), north(20.0)), driving) && !is((at(30.0, 0.0), north(20.0)), driving));
        // On foot: the one that runs at them, and not each one that goes by.
        assert!(is((at(1.0, -12.0), north(14.0)), on_foot) && !is((at(4.0, -12.0), north(14.0)), on_foot));
        assert!(!is((at(1.0, 5.0), [0.0; 3]), on_foot), "a parked one");
        // On the bridge above; and it does not go to and fro at the edge.
        assert!(!is(([ME[0], ME[1], ME[2] + 9.0], north(14.0)), driving));
        let edge = (at(12.0, 0.0), north(20.0));
        assert!(!may_be_touched(edge, driving, false) && may_be_touched(edge, driving, true));
    }

    #[test]
    fn one_off_its_way_is_brought_back_without_a_leap() {
        for dt_s in [1.0 / 60.0, 1.0 / 30.0, 1.0 / 12.0] {
            // A metre and a half beside where it should be, at 14 m/s.
            let (mut x, mut way) = (1.5f32, 0.0f32);
            for _ in 0..(1.0 / dt_s) as usize {
                let goes = along_the_path([-x, 0.0, 0.0], [0.0, 14.0, 0.0], dt_s, false);
                assert!(goes[0].abs() <= 10.01 && goes[1] == 14.0);
                x += goes[0] * dt_s;
                way += goes[1] * dt_s;
            }
            assert!(x.abs() < 0.02 && way > 11.0, "{x} m beside it after a second, at {dt_s} s a picture");
        }
    }
}
