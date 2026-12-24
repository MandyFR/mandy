// How the host's vehicles are turned besides where they head: included into `hook.rs`. Written for Leonida.
//
// The host's streets told a place, a heading and a speed. An aircraft in a turn flew flat at the guest's, or with its nose
// as its way went; a car on its roof stood on its wheels there; and one that was knocked over at the guest's alone was put
// upright by a guess: that whatever is driven stands on its wheels.
//
// The host says it now for what is not flat ([`leans`]), and flat again once it is ([`LeanTold`]). Here it is followed as
// smoothly as it comes ([`lean_shown`]). What stands on its wheels at the host's stays the ground's here, and its springs'.

/// Turned by more than this away from upright, in degrees, one is not as the ground has it: an aircraft; a boat that goes,
/// and one at rest, which the waves here rock; and what has wheels, which stands on steep streets.
const AIRCRAFT_LEANS: f32 = 2.0;
const BOAT_LEANS: [f32; 2] = [15.0, 5.0];
const WHEELS_LEAN: f32 = 37.0;
/// One that was said to lean does so until it is this part of that.
const LEANS_UNTIL: f32 = 0.7;
/// It is said again when it is off by this much, in degrees, and anyway after this long.
const LEAN_STEP: f32 = 1.0;
const LEAN_AGAIN_MS: u64 = 250;
/// That it is flat again is said once and a few times more ([`SAID_AGAIN_AFTER_MS`]).
const FLAT_TIMES: u8 = 1 + SAID_AGAIN_AFTER_MS.len() as u8;

/// How long after the last word that it is flat the next goes, `left` being how many are.
fn flat_again_ms(left: u8) -> u64 {
    let next = usize::from(FLAT_TIMES.saturating_sub(1 + left));
    let after = |i: usize| SAID_AGAIN_AFTER_MS.get(i).copied().unwrap_or(0);
    after(next) - if next == 0 { 0 } else { after(next - 1) }
}

/// How one of the host's is turned, its nose up and its roll in degrees, if it is not flat. `was`: it was not, lately.
fn leans(sort: SeenSort, moves: bool, was: bool, [right, ahead, up]: [[f32; 3]; 3]) -> Option<[f32; 2]> {
    let least = match sort {
        SeenSort::Person => return None,
        SeenSort::Aircraft => AIRCRAFT_LEANS,
        SeenSort::Boat => BOAT_LEANS[usize::from(moves)],
        SeenSort::Car => WHEELS_LEAN,
    };
    let off = up[2].clamp(-1.0, 1.0).acos().to_degrees();
    let (_, pitch, roll) = extract_yaw_pitch_roll_from_basis(right, ahead, up);
    (off > if was { least * LEANS_UNTIL } else { least }).then_some([pitch, roll])
}

/// The last a guest was told of how one is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct LeanTold {
    is: [f32; 2],
    ms: u64,
    /// How often it is still to be said that it is flat; all of [`FLAT_TIMES`] while it leans.
    flat_left: u8,
}

impl LeanTold {
    fn leant(&self) -> bool {
        self.flat_left == FLAT_TIMES
    }

    /// What is to be said of it now.
    fn says(&mut self, lean: Option<[f32; 2]>, now_ms: u64) -> Option<[f32; 2]> {
        let since = now_ms.saturating_sub(self.ms);
        let Some(lean) = lean else {
            if self.flat_left == 0 || !self.leant() && since < flat_again_ms(self.flat_left) {
                return None;
            }
            *self = Self { is: [0.0; 2], ms: now_ms, flat_left: self.flat_left - 1 };
            return Some([0.0; 2]);
        };
        let off = |i: usize| menyoo_mp_proto::shortest_angle_delta_deg(self.is[i], lean[i]).abs();
        if self.leant() && off(0) < LEAN_STEP && off(1) < LEAN_STEP && since < LEAN_AGAIN_MS {
            return None;
        }
        *self = Self { is: lean, ms: now_ms, flat_left: FLAT_TIMES };
        Some(lean)
    }
}

// ---- A guest's side ----

/// How the host's vehicles are shown to be turned: by number, and when that was looked at last.
static LEANS_SHOWN: Mutex<std::collections::BTreeMap<u32, ([f32; 2], u64)>> = Mutex::new(std::collections::BTreeMap::new());
/// The part of what is missing that is made good in a second, as a rate: a third of it in 50 ms.
const LEAN_FOLLOWS: f32 = 8.0;
/// Not looked at for this long, it is another one, or the same after a while.
const LEAN_FORGOTTEN_MS: u64 = 2_000;

/// How vehicle `number` of the host's is to be turned here now. `None`: this host does not say it.
fn lean_shown(number: u32, now_ms: u64) -> Option<[f32; 2]> {
    let told = crate::coop::leonida_lean_of(number)?;
    let mut all = LEANS_SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() > 400 {
        all.retain(|_, one| now_ms.saturating_sub(one.1) < LEAN_FORGOTTEN_MS);
    }
    let one = all.entry(number).or_insert((told, now_ms));
    let passed_ms = now_ms.saturating_sub(one.1);
    let part = if passed_ms >= LEAN_FORGOTTEN_MS { 1.0 } else { 1.0 - (-LEAN_FOLLOWS * passed_ms as f32 / 1_000.0).exp() };
    for (is, to) in one.0.iter_mut().zip(told) {
        let next = *is + menyoo_mp_proto::shortest_angle_delta_deg(*is, to) * part;
        *is = if next > 180.0 { next - 360.0 } else if next < -180.0 { next + 360.0 } else { next };
    }
    one.1 = now_ms;
    Some(one.0)
}

/// The same for one that is to be turned so, and not as the ground and the water here have it.
fn turned_as_theirs(rvas: &RvaTable, slot: &CoopWorldSyncSlot, now_ms: u64) -> Option<[f32; 2]> {
    let lean = lean_shown(slot.net_id, now_ms)?;
    let flies = matches!(read_vehicle_type(slot.ent_ptr, rvas), Some(1 | 5 | 6));
    (flies || lean.iter().any(|angle| angle.abs() > 0.5)).then_some(lean)
}

/// Has one go at `goes`, and turn to `heading` and `lean` as it goes.
fn go_turned(base: u64, rvas: &RvaTable, veh: u64, goes: [f32; 3], heading: f32, lean: [f32; 2], dt_s: f32) -> bool {
    let Some((right, ahead, up, _)) = trainer::read_entity_basis_and_pos(veh, rvas) else { return false };
    let Some(spin) = read_entity_ang_vel_native(base, rvas, veh) else { return false };
    let to = build_basis_from_yaw_pitch_roll(heading, lean[0], lean[1]);
    let turn = turn_of([right, ahead, up], [to.0, to.1, to.2], spin, 0.0, dt_s, false);
    set_entity_vel_and_ang_vel_native(base, rvas, veh, goes, turn.speed)
}

#[cfg(test)]
mod leonida_leans_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn axes(heading: f32, pitch: f32, roll: f32) -> [[f32; 3]; 3] {
        build_basis_from_yaw_pitch_roll(heading, pitch, roll).into()
    }

    #[test]
    fn only_what_is_not_as_the_ground_has_it_leans() {
        let says = |sort, moves, pitch, roll| leans(sort, moves, false, axes(70.0, pitch, roll)).is_some();
        assert!(says(SeenSort::Aircraft, true, 0.0, 25.0) && says(SeenSort::Aircraft, true, 8.0, 0.0));
        assert!(!says(SeenSort::Aircraft, false, 1.0, 0.0), "it stands on its wheels");
        assert!(!says(SeenSort::Car, true, 20.0, 8.0), "a steep street");
        assert!(says(SeenSort::Car, false, 0.0, 180.0) && says(SeenSort::Car, true, -80.0, 0.0));
        assert!(says(SeenSort::Boat, true, 8.0, 0.0) && !says(SeenSort::Boat, false, 6.0, 6.0));
        assert!(!says(SeenSort::Person, true, 90.0, 0.0));
        // The angles are those it is built from again.
        let [pitch, roll] = leans(SeenSort::Car, false, false, axes(70.0, 12.0, 170.0)).unwrap();
        assert!((pitch - 12.0).abs() < 0.1 && (roll - 170.0).abs() < 0.1, "{pitch} {roll}");
        // At the edge it does not go to and fro.
        assert!(leans(SeenSort::Aircraft, true, true, axes(0.0, 0.0, 1.6)).is_some());
    }

    #[test]
    fn a_lean_is_said_as_it_changes_and_flat_a_few_times() {
        let mut told = LeanTold::default();
        assert!((0..50).all(|i| told.says(None, i * 100).is_none()), "nothing of what never leant");
        assert_eq!(told.says(Some([0.0, 20.0]), 5_000), Some([0.0, 20.0]));
        assert_eq!(told.says(Some([0.0, 20.4]), 5_100), None);
        assert_eq!(told.says(Some([0.0, 24.0]), 5_200), Some([0.0, 24.0]));
        let again: Vec<u64> = (5_250..6_250).step_by(50).filter(|ms| told.says(Some([0.0, 24.0]), *ms).is_some()).collect();
        assert_eq!(again, [5_450, 5_700, 5_950, 6_200]);
        let flat: Vec<u64> = (9_300..14_800).step_by(50).filter(|ms| told.says(None, *ms) == Some([0.0; 2])).collect();
        assert_eq!(flat, [9_300, 9_350, 9_450, 9_650, 10_050, 10_800, 12_300]);
        // (Over the top: 179 and -179 are two degrees apart.)
        assert!(told.says(Some([0.0, 179.0]), 15_000).is_some() && told.says(Some([0.0, -180.0]), 15_100).is_some());
        assert_eq!(told.says(Some([0.0, 179.5]), 15_200), None);
    }

    #[test]
    fn a_lean_is_followed_little_by_little_and_the_short_way() {
        let _t = title();
        LEANS_SHOWN.lock().unwrap().clear();
        crate::coop::leonida_forget_named_for_tests();
        assert_eq!(lean_shown(7, 1_000), None, "a host that does not say it");
        crate::coop::leonida_lean_for_tests(7, [0.0, 170.0]);
        assert_eq!(lean_shown(8, 1_000), Some([0.0; 2]), "one that is flat");
        assert_eq!(lean_shown(7, 1_000), Some([0.0, 170.0]), "at once when it is new");
        crate::coop::leonida_lean_for_tests(7, [0.0, -170.0]);
        let mut was = 170.0f32;
        for i in 1..60u64 {
            let roll = lean_shown(7, 1_000 + i * 16).unwrap()[1];
            assert!(roll.abs() > 169.9, "over the top, not by the ground: {roll}");
            assert!(menyoo_mp_proto::shortest_angle_delta_deg(was, roll) >= -0.01 && roll.abs() <= 180.0);
            was = roll;
        }
        assert!((was + 170.0).abs() < 0.2, "{was}");
        crate::coop::leonida_forget_named_for_tests();
    }

    /// An aircraft in a turn, far away, is put as the host has it, and with an older host as its way goes.
    #[test]
    fn an_aircraft_banks_as_the_hosts_does() {
        let mut t = title();
        t.table.model_info_veh_type = 0x100;
        let plane = t.make(Kind::Vehicle, HERE);
        fake_title::set_model(plane, 1);
        let kind = trainer::safe_read::<u64>((plane + 0x20) as usize).unwrap();
        assert!(trainer::safe_write::<u8>((kind + 0x100) as usize, 1));
        let to = ([HERE[0] + 500.0, HERE[1], 90.0], 90.0, [-60.0, 0.0, 10.0]);
        let turned = || {
            let (right, ahead, up, _) = trainer::read_entity_basis_and_pos(plane, &t.table).unwrap();
            extract_yaw_pitch_roll_from_basis(right, ahead, up)
        };
        assert!(put_aircraft(BASE, &t.table, plane, HERE, to, Some([5.0, -32.0])));
        let (heading, pitch, roll) = turned();
        assert!((heading - 90.0).abs() < 0.1 && (pitch - 5.0).abs() < 0.1 && (roll + 32.0).abs() < 0.1, "{pitch} {roll}");
        assert!(put_aircraft(BASE, &t.table, plane, HERE, to, None));
        assert!((turned().1 - 9.46).abs() < 0.1 && turned().2.abs() < 0.1, "{:?}", turned());
    }
}
