// One of the host's cars beside a player is not that player's: included into `hook.rs`. Written for Leonida.
//
// So that a player's vehicle never has a second one on it, whatever the host had within 2.6 m of a player or of a vehicle of
// theirs was neither heard of here, nor made, nor moved. A parked car one walks along was not there; one that brushed
// somebody stood still, and was then put ten metres on.
//
// The host does not say its players' vehicles among its streets at all. What can still be one is what stands in the very
// place of it, its middle within [`VERY_PLACE_M`]: a car that a player has just got out of. Everything else is a car like any
// other, and goes where the host has it. It is only not made while it would stand in this player, or in what one drives: in
// the box of them, and of it. Another player on foot is in nobody's way: whoever stands on a boat's deck, or on the bed of a
// lorry, has it under their feet at the host's.

fn beside_is_no_players() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_BESIDE")
}

/// Nearer than this to where a player's vehicle is, one of the host's is that vehicle.
pub(crate) fn leonida_very_place_m() -> f32 {
    if beside_is_no_players() { VERY_PLACE_M } else { crate::coop::WORLD_SYNC_CLIENT_CLEARANCE_M }
}

/// Whether one of the host's cars of `model`, that is not here yet, is a vehicle of a player's that stands beside `at`: the
/// same car, a moment later. (Two of the same beside each other: the second is made once they are apart.)
fn is_the_same_car(at: [f32; 3], model: u64, players: &[u64], rvas: &RvaTable) -> bool {
    let beside = |veh: u64| {
        trainer::read_entity_basis_and_pos(veh, rvas).is_some_and(|(_, _, _, p)| near(p, at, crate::coop::WORLD_SYNC_CLIENT_CLEARANCE_M))
    };
    players.iter().any(|veh| read_entity_model_hash64(*veh) == model && beside(*veh))
}

/// Whether one of the host's cars, that is to go to `at`, is left as it is for that: it is one of `vehicles`, the players'
/// own. `around`: the players and their vehicles, as before; `others`: the cars here that stand for none of the host's.
fn is_a_players_own(
    at: [f32; 3],
    vehicles: &[[f32; 3]],
    around: &[([f32; 3], f32)],
    entity: u64,
    others: Option<&[(u64, [f32; 3])]>,
) -> bool {
    if beside_is_no_players() {
        return vehicles.iter().any(|v| near(*v, at, VERY_PLACE_M))
            || others.is_some_and(|all| is_world_sync_pos_blocked_by_other_veh(at, entity, all, VERY_PLACE_M));
    }
    should_skip_world_sync_veh_spawn(at, around)
        || others.is_some_and(|all| is_world_sync_pos_blocked_by_other_veh(at, entity, all, 2.5))
}

/// What something takes up: its middle, where it heads, and half of its width, length and height.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Takes {
    middle: [f32; 3],
    heading: f32,
    half: [f32; 3],
}

/// Half as wide as a lorry. What is wider than that has wings, or a deck to walk on: an aeroplane was not there for whoever
/// stood under the end of its wing.
const HALF_WIDE_M: f32 = 1.5;

impl Takes {
    /// Of a model from `low` to `high` around its place.
    fn of((low, high): ([f32; 3], [f32; 3]), at: [f32; 3], heading: f32) -> Self {
        let mut half: [f32; 3] = std::array::from_fn(|i| (high[i] - low[i]) / 2.0);
        half[0] = half[0].min(HALF_WIDE_M);
        let off: [f32; 3] = std::array::from_fn(|i| (high[i] + low[i]) / 2.0);
        let (sin, cos) = heading.to_radians().sin_cos();
        let middle = [at[0] + off[0] * cos - off[1] * sin, at[1] + off[0] * sin + off[1] * cos, at[2] + off[2]];
        Self { middle, heading, half }
    }

    /// Somebody on their feet.
    fn person(at: [f32; 3]) -> Self {
        Self { middle: at, heading: 0.0, half: [0.35, 0.35, 0.9] }
    }

    /// Its own directions on the map: to the right, and ahead.
    fn axes(&self) -> [[f32; 2]; 2] {
        let (sin, cos) = self.heading.to_radians().sin_cos();
        [[cos, sin], [-sin, cos]]
    }

    fn touches(&self, other: &Self) -> bool {
        let apart = [other.middle[0] - self.middle[0], other.middle[1] - self.middle[1]];
        let reach = |of: &Self, axis: [f32; 2]| {
            let along = |a: [f32; 2]| (a[0] * axis[0] + a[1] * axis[1]).abs();
            let [right, ahead] = of.axes();
            of.half[0] * along(right) + of.half[1] * along(ahead)
        };
        let between = |axis: &[f32; 2]| {
            (apart[0] * axis[0] + apart[1] * axis[1]).abs() > reach(self, *axis) + reach(other, *axis)
        };
        (other.middle[2] - self.middle[2]).abs() <= self.half[2] + other.half[2]
            && !self.axes().iter().chain(&other.axes()).any(between)
    }
}

/// The model of a car that is not known yet.
const SOME_CAR: ([f32; 3], [f32; 3]) = ([-1.0, -2.5, -0.7], [1.0, 2.5, 0.8]);

/// How big a car of `model` is, before there is one.
fn size_of_model(base: u64, rvas: &RvaTable, model: u64) -> ([f32; 3], [f32; 3]) {
    if rvas.fn_get_model_info_by_id == 0 {
        return SOME_CAR;
    }
    let id = resolve_model_id_any(base, rvas, model);
    if id & 0x3F_FFFF == 0x3F_FFFF {
        return SOME_CAR;
    }
    let find: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_model_info_by_id) as usize) };
    let info = find(id);
    let corner = |off: u64| trainer::safe_read::<[f32; 3]>((info + off) as usize);
    let size = Some(info).filter(|i| *i > 0x10000).and_then(|_| corner(0x30).zip(corner(0x40)));
    size.filter(|(low, high)| (0..3).all(|i| low[i].is_finite() && (0.3..60.0).contains(&(high[i] - low[i])))).unwrap_or(SOME_CAR)
}

/// What the players here take up: this one at `me`, and `vehicles`, what all of them drive or left.
fn players_take(rvas: &RvaTable, me: [f32; 3], vehicles: &[u64]) -> Vec<Takes> {
    let of = |veh: &u64| {
        let (right, ahead, up, at) = trainer::read_entity_basis_and_pos(*veh, rvas)?;
        let (heading, ..) = extract_yaw_pitch_roll_from_basis(right, ahead, up);
        Some(Takes::of(read_entity_model_bounds(*veh), at, heading))
    };
    std::iter::once(Takes::person(me)).chain(vehicles.iter().filter_map(of)).collect()
}

/// Whether one of the host's cars, that is not here yet, would stand in a player or in what they drive.
fn would_stand_in_somebody(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, players: &[Takes]) -> bool {
    // (Not worked out for the hundreds that are nowhere near.)
    let near_by = |p: &&Takes| near(p.middle, slot.target_pos, 30.0);
    if !players.iter().any(|p| near_by(&p)) {
        return false;
    }
    let car = Takes::of(size_of_model(base, rvas, slot.model_hash), slot.target_pos, slot.last_hdg);
    players.iter().filter(near_by).any(|p| car.touches(p))
}

/// How long one of the host's cars may take to be made after it was asked for. Taken, not measured.
const MADE_WITHIN_S: f32 = 0.7;
/// Slower than this, in metres a second, one comes up to nothing meanwhile.
const COMES_UP_M_S: f32 = 3.0;

/// `LEONIDA_ONLINE_AHEAD=0`: only where the player is at that moment is looked at, as before.
fn looks_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_AHEAD")
}

/// Whether one of the host's cars, that is not here yet, would be made in the way of this player, who drives `drives` and
/// goes `goes` metres a second: it is made where it was asked for, a moment later, and a motorbike was in it by then. Both
/// are followed for that moment, the car where it was asked for and on its way.
fn would_be_run_into(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, drives: &Takes, goes: [f32; 3]) -> bool {
    let length = |v: [f32; 3]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let speed = length(goes);
    if !looks_ahead() || !speed.is_finite() || speed < COMES_UP_M_S {
        return false;
    }
    let its_way = if length(slot.last_vel).is_finite() { slot.last_vel } else { [0.0; 3] };
    if !near(drives.middle, slot.target_pos, 30.0 + (speed + length(its_way)) * MADE_WITHIN_S) {
        return false;
    }
    let car = Takes::of(size_of_model(base, rvas, slot.model_hash), slot.target_pos, slot.last_hdg);
    // (A step of a metre at the most: nothing is stepped over.)
    let steps = ((speed + length(its_way)) * MADE_WITHIN_S).ceil().clamp(1.0, 120.0) as u32;
    let after = |of: &Takes, goes: [f32; 3], s: f32| Takes { middle: std::array::from_fn(|i| of.middle[i] + goes[i] * s), ..*of };
    (0..=steps).map(|i| MADE_WITHIN_S * i as f32 / steps as f32).any(|s| {
        let me = after(drives, goes, s);
        car.touches(&me) || after(&car, its_way, s).touches(&me)
    })
}

#[cfg(test)]
mod leonida_beside_tests {
    use super::fake_title::{self, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn beside(right: f32, ahead: f32) -> [f32; 3] {
        [HERE[0] + right, HERE[1] + ahead, HERE[2]]
    }

    #[test]
    fn a_car_beside_a_player_goes_on_and_theirs_is_theirs() {
        // This player walks along, and a friend's car is parked at 10 m; what was near either was left out.
        let friends = beside(10.0, 0.0);
        let around = [(HERE, 2.6), (friends, 2.6)];
        let left = |at| is_a_players_own(at, &[friends], &around, 1, Some(&[(7, friends)]));
        assert!(!left(beside(1.4, 0.0)), "one brushes past them");
        assert!(!left(beside(0.0, 0.5)), "one runs into them");
        assert!(!left(beside(12.4, 0.0)), "one stands beside the friend's");
        assert!(left(beside(10.3, 0.4)), "it is the friend's");
        // (One of the same model beside a vehicle of a player's is that one, a moment ago; a word of another is another.)
        let t = title();
        let parked = t.make(Kind::Vehicle, beside(10.0, 0.0));
        fake_title::set_model(parked, 0xCA2);
        let same = |ahead, model| is_the_same_car(beside(10.0, ahead), model, &[parked], &t.table);
        assert!(same(1.5, 0xCA2) && !same(1.5, 0xCA3) && !same(4.0, 0xCA2));
        // One is not in its own way.
        assert!(!is_a_players_own(friends, &[], &around, 7, Some(&[(7, friends)])));
    }

    #[test]
    fn a_car_is_made_beside_somebody_and_not_in_them() {
        let t = title();
        let slot = |at, heading| {
            let mut slot = leonida_streets_tests::slot(1, at);
            slot.last_hdg = heading;
            slot
        };
        let players = [Takes::person(HERE)];
        let waits = |at, heading| would_stand_in_somebody(fake_title::BASE, &t.table, &slot(at, heading), &players);
        assert!(!waits(beside(1.45, 0.0), 0.0), "a parked car they walk along");
        assert!(waits(beside(1.45, 0.0), 90.0), "the same across their way");
        assert!(waits(beside(0.5, 2.0), 0.0) && !waits(beside(0.5, 3.1), 0.0));
        assert!(!waits([HERE[0], HERE[1], HERE[2] - 4.0], 0.0), "on the level below");
    }

    #[test]
    fn a_car_is_not_made_in_the_way_of_somebody_who_drives() {
        let t = title();
        let bike = Takes { middle: HERE, heading: 0.0, half: [0.4, 1.1, 0.7] };
        let at = |place, goes| {
            let mut slot = leonida_streets_tests::slot(1, place);
            (slot.last_hdg, slot.last_vel) = (0.0, goes);
            slot
        };
        let in_the_way = |slot: &CoopWorldSyncSlot, speed| would_be_run_into(fake_title::BASE, &t.table, slot, &bike, [0.0, speed, 0.0]);
        // One that stands 20 m ahead: a motorbike at 30 m/s is there before it is made.
        let ahead = at(beside(0.0, 20.0), [0.0; 3]);
        assert!(in_the_way(&ahead, 30.0));
        assert!(!in_the_way(&ahead, 10.0), "there is time");
        assert!(!in_the_way(&ahead, 1.0) && !in_the_way(&ahead, f32::NAN));
        // In the next lane, behind, or on the bridge above: made as ever.
        assert!(!in_the_way(&at(beside(3.5, 20.0), [0.0; 3]), 30.0));
        assert!(!in_the_way(&at(beside(0.0, -20.0), [0.0; 3]), 30.0));
        assert!(!in_the_way(&at([HERE[0], HERE[1] + 20.0, HERE[2] + 6.0], [0.0; 3]), 30.0));
        // One that comes from the other way, and one that crosses: further off, and beside the way.
        assert!(in_the_way(&at(beside(0.0, 35.0), [0.0, -25.0, 0.0]), 30.0));
        assert!(!in_the_way(&at(beside(0.0, 35.0), [0.0; 3]), 30.0));
        assert!(in_the_way(&at(beside(8.0, 12.0), [-20.0, 0.0, 0.0]), 30.0));
    }

    #[test]
    fn what_a_player_drives_takes_up_what_its_model_does() {
        let t = title();
        let car = t.make(Kind::Vehicle, beside(20.0, 0.0));
        let takes = players_take(&t.table, HERE, &[car, 0x20_0000]);
        assert_eq!(takes.len(), 2, "this player, and the car that is there");
        assert_eq!(takes[1].middle, beside(20.0, 0.0));
        let turned = Takes::of(([-1.0, -2.0, -0.5], [1.0, 4.0, 1.5]), HERE, 90.0);
        let middle: [f32; 3] = std::array::from_fn(|i| turned.middle[i] - HERE[i]);
        assert!(near(middle, [-1.0, 0.0, 0.5], 0.01), "its middle is ahead of its place: {middle:?}");
        assert_eq!(turned.half, [1.0, 3.0, 1.0]);
    }

    /// An aeroplane 34 m wide and 38 long, and somebody under its wing, or under the middle of it.
    #[test]
    fn what_has_wings_is_there_for_who_stands_under_them() {
        let plane = |heading| Takes::of(([-17.0, -19.0, -2.0], [17.0, 19.0, 8.0]), HERE, heading);
        let under = |right, ahead, heading| plane(heading).touches(&Takes::person(beside(right, ahead)));
        assert!(!under(12.0, 0.0, 0.0) && !under(0.0, 12.0, 90.0) && !under(-3.0, 10.0, 0.0));
        assert!(under(0.5, 12.0, 0.0) && under(12.0, 0.5, 90.0));
    }
}
