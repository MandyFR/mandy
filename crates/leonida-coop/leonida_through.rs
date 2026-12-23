// Another player's vehicle where something stands: included into `hook.rs`. Written for Leonida.
//
// What stands here for another player's vehicle is put where they have it, and something else may be there in this game
// alone: a parked car of its own streets, a thing, another vehicle a little late, the ground a little higher. A friend made
// a car appear at a free place, and here it was made inside another one: the title throws two bodies in one place apart,
// the car burned, blew up, and he died in his, which had nothing.
//
// So what is just made, or is being brought back from where it should not be, runs into nothing until there is nothing in
// its place; and an aircraft that flies far from this player runs into nothing at all, for its player says where it is and
// what it hit. Meanwhile it is held where its player has it, for nothing else holds it up.

/// One just made runs into nothing for this long at least, and one brought back for that long.
const MADE_MS: u64 = 1_000;
const BROUGHT_BACK_MS: u64 = 300;
/// This far off its place it is being brought back.
const OFF_ITS_PLACE_M: f32 = 2.5;
/// How often it is looked at whether its place is free.
const PLACE_LOOKED_AT_MS: u64 = 100;
/// After this long only vehicles are in its way: the box of a street lamp takes in all that is under its arm, and that one
/// stands at its player's as well.
const THINGS_MATTER_MS: u64 = 3_000;
/// Bodies this much into each other only touch.
const TOUCHING_M: f32 = 0.08;
/// An aircraft faster than this, in metres a second, and farther from this player than that runs into nothing, and so does
/// the one they ride in: what it hits is found at its pilot's. (Nearer than the last it is as solid as any.)
const FLIES_M_S: f32 = 15.0;
const FLIES_FAR_M: f32 = 60.0;
const FLIES_NEAR_M: f32 = 40.0;
/// Slower than this it is held at its very place; faster it is driven there as ever.
const STANDS_M_S: f32 = 1.0;

/// Where a vehicle is to be: its three directions and its place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stand {
    axes: [[f32; 3]; 3],
    at: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
struct Through {
    veh: u64,
    number: u32,
    since_ms: u64,
    /// Until when at least, and when its place was looked at last.
    until_ms: u64,
    looked_ms: u64,
    stand: Stand,
    /// It was driven at this update.
    driven: bool,
    /// Just made: at its very place, however fast it goes.
    made: bool,
    /// It was seen with all its parts.
    whole: bool,
}

static THROUGH: Mutex<Vec<Through>> = Mutex::new(Vec::new());

fn all_through() -> std::sync::MutexGuard<'static, Vec<Through>> {
    THROUGH.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_THROUGH=0`: what stands for the others' vehicles runs into everything at once, as before.
fn lets_through() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_THROUGH")
}

/// Whether `veh` runs into nothing for now.
fn goes_through(veh: u64) -> bool {
    all_through().iter().any(|t| t.veh == veh)
}

/// From now on `veh` runs into nothing, for `for_ms` at least and until its place is free.
fn let_through(base: u64, rvas: &RvaTable, veh: u64, stand: Stand, for_ms: u64, made: bool) {
    if !lets_through() {
        return;
    }
    let since_ms = hook_monotonic_ms();
    let until_ms = since_ms + for_ms;
    let mut all = all_through();
    if let Some(t) = all.iter_mut().find(|t| t.veh == veh && t.number == entity_number(rvas, veh)) {
        t.until_ms = t.until_ms.max(until_ms);
        return;
    }
    all.retain(|t| t.veh != veh);
    all.push(Through { veh, number: entity_number(rvas, veh), since_ms, until_ms, looked_ms: 0, stand, driven: true, made, whole: false });
    drop(all);
    apply_entity_collision_native(base, rvas, veh, false);
}

/// `veh` is to be at `stand` from now on, if it runs into nothing for now.
fn stands_there(veh: u64, stand: Stand) {
    all_through().iter_mut().filter(|t| t.veh == veh).for_each(|t| t.stand = stand);
}

/// The vehicle of a player was just made here, who has it at `stand`.
fn made_in_its_place(base: u64, rvas: &RvaTable, veh: u64, stand: Stand) {
    let_through(base, rvas, veh, stand, MADE_MS, true);
}

/// Where a player has their vehicle by now, and how it goes.
fn stand_of(peer: &crate::coop::RemotePeerRenderState) -> (Stand, [f32; 3]) {
    let (axes, at, goes) = match &peer.evaluated_veh_pose {
        Some(pose) => (crate::coop::quat_to_basis_axes(pose.rot_quat), pose.pos, pose.vel),
        None => {
            let (h, p, r) = (peer.interp_veh_heading_deg, peer.interp_veh_pitch_deg, peer.interp_veh_roll_deg);
            (build_basis_from_yaw_pitch_roll(h, p, r), peer.interp_veh_pos, peer.vel)
        }
    };
    (Stand { axes: [axes.0, axes.1, axes.2], at }, goes)
}

/// A player's vehicle, right before it is driven to where they have it: whether it is put there, and is not to be driven.
/// `rides`: this player is in it; `aimed_at`: they may shoot at it, and an aircraft is solid from any distance.
fn has_its_place(
    base: u64,
    rvas: &RvaTable,
    veh: u64,
    (stand, goes): (Stand, [f32; 3]),
    player_at: [f32; 3],
    rides: bool,
    aimed_at: bool,
) -> bool {
    if !lets_through() {
        return false;
    }
    let Some((_, _, _, is_at)) = trainer::read_entity_basis_and_pos(veh, rvas) else { return false };
    let speed = goes.iter().map(|v| v * v).sum::<f32>().sqrt();
    let is = goes_through(veh);
    let far = if is { FLIES_NEAR_M } else { FLIES_FAR_M };
    let flies = speed > FLIES_M_S
        && read_vehicle_type(veh, rvas).is_some_and(is_vehicle_aircraft_type_byte)
        && (rides || !aimed_at && !near(stand.at, player_at, far));
    if flies || !near(is_at, stand.at, OFF_ITS_PLACE_M) {
        let_through(base, rvas, veh, stand, BROUGHT_BACK_MS, false);
    }
    let held = {
        let mut all = all_through();
        let Some(t) = all.iter_mut().find(|t| t.veh == veh) else { return false };
        (t.stand, t.driven) = (stand, true);
        t.made && hook_monotonic_ms() < t.until_ms || speed < STANDS_M_S
    };
    if held {
        put_at(base, rvas, veh, &stand, goes);
    }
    held
}

fn put_at(base: u64, rvas: &RvaTable, veh: u64, to: &Stand, goes: [f32; 3]) {
    let there = trainer::read_entity_basis_and_pos(veh, rvas)
        .is_some_and(|(right, ahead, _, at)| near(at, to.at, 0.01) && near(right, to.axes[0], 0.01) && near(ahead, to.axes[1], 0.01));
    if !there {
        let _ = write_entity_matrix_3d_safe(base, rvas, veh, to.axes[0], to.axes[1], to.axes[2], to.at);
        commit_entity_phys_sync(base, rvas, veh);
    }
    set_entity_velocity_native(base, rvas, veh, goes);
}

/// Once an update, after the others' vehicles were driven: those with a free place run into things again, and one nobody
/// drove is held where it is. `mine`: the vehicle this player drives.
fn step_through(base: u64, rvas: &RvaTable, mine: u64) {
    let now_ms = hook_monotonic_ms();
    let mut solid = Vec::new();
    let mut held = Vec::new();
    let mut look = Vec::new();
    all_through().retain_mut(|t| {
        let whole = is_all_there(base, rvas, t.veh, t.number);
        t.whole |= whole;
        // (One just made may not have them all yet; one that had them and has them no more is on its way out.)
        if !whole && (t.whole || !stays(base, rvas, t.veh, t.number)) {
            return false;
        }
        if t.veh == mine {
            solid.push(t.veh);
            return false;
        }
        if !std::mem::take(&mut t.driven) {
            held.push((t.veh, t.stand));
        }
        if now_ms >= t.until_ms && now_ms.saturating_sub(t.looked_ms) >= PLACE_LOOKED_AT_MS {
            t.looked_ms = now_ms;
            look.push((t.veh, t.stand, now_ms.saturating_sub(t.since_ms) < THINGS_MATTER_MS));
        }
        true
    });
    for (veh, stand) in held {
        put_at(base, rvas, veh, &stand, [0.0; 3]);
    }
    for (veh, stand, things) in look {
        let is_there = trainer::read_entity_basis_and_pos(veh, rvas).is_some_and(|(_, _, _, at)| near(at, stand.at, OFF_ITS_PLACE_M));
        if is_there && what_is_in_the_way(base, rvas, veh, &stand, things).is_none() {
            all_through().retain(|t| t.veh != veh);
            solid.push(veh);
        }
    }
    for veh in solid {
        apply_entity_collision_native(base, rvas, veh, true);
    }
}

/// The session is over: whatever is left is as solid as any.
fn nothing_goes_through(base: u64, rvas: &RvaTable) {
    let all = std::mem::take(&mut *all_through());
    for t in all.into_iter().filter(|t| is_all_there(base, rvas, t.veh, t.number)) {
        apply_entity_collision_native(base, rvas, t.veh, true);
    }
}

/// The body of an entity on the ground: its middle, half its width and length, which way they go, and its lowest and
/// highest point.
#[derive(Clone, Copy, Debug)]
struct Body {
    middle: [f32; 2],
    half: [f32; 2],
    axes: [[f32; 2]; 2],
    from_z: f32,
    to_z: f32,
}

impl Body {
    /// `low` and `high`: the corners of the entity's model.
    fn of((low, high): ([f32; 3], [f32; 3]), stand: &Stand) -> Self {
        let flat = |v: [f32; 3]| {
            let long = v[0].hypot(v[1]);
            if long > 1e-3 { [v[0] / long, v[1] / long] } else { [0.0; 2] }
        };
        let mid: [f32; 3] = std::array::from_fn(|i| (low[i] + high[i]) / 2.0);
        let at: [f32; 3] = std::array::from_fn(|i| stand.at[i] + (0..3).map(|a| stand.axes[a][i] * mid[a]).sum::<f32>());
        // (As high as it is, however it leans.)
        let tall: f32 = (0..3).map(|a| stand.axes[a][2].abs() * (high[a] - low[a]) / 2.0).sum();
        Self {
            middle: [at[0], at[1]],
            half: [(high[0] - low[0]) / 2.0, (high[1] - low[1]) / 2.0],
            axes: [flat(stand.axes[0]), flat(stand.axes[1])],
            from_z: at[2] - tall,
            to_z: at[2] + tall,
        }
    }

    /// Whether two bodies are in one place, by more than they touch: no line parts them.
    fn meets(&self, other: &Self) -> bool {
        let across = |v: [f32; 2], w: [f32; 2]| v[0] * w[0] + v[1] * w[1];
        let between = [other.middle[0] - self.middle[0], other.middle[1] - self.middle[1]];
        let parted_by = |line: [f32; 2]| {
            let reach = |b: &Self| (0..2).map(|i| b.half[i] * across(b.axes[i], line).abs()).sum::<f32>();
            across(between, line).abs() + TOUCHING_M >= reach(self) + reach(other)
        };
        let over = self.from_z + TOUCHING_M >= other.to_z || other.from_z + TOUCHING_M >= self.to_z;
        !over && !self.axes.iter().chain(&other.axes).any(|line| parted_by(*line))
    }
}

/// A vehicle, or one of the `things` too, that is where `veh` is to stand. (People get out of the way by themselves.)
fn what_is_in_the_way(base: u64, rvas: &RvaTable, veh: u64, stand: &Stand, things: bool) -> Option<u64> {
    let size = read_entity_model_bounds(veh);
    let its = Body::of(size, stand);
    let reach = its.half[0].hypot(its.half[1]);
    let hidden: Vec<u64> = OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|h| h.0).collect();
    let mut not = vec![veh];
    not.extend(hidden);
    // (Those that run into nothing themselves are in nobody's way.)
    not.extend(all_through().iter().map(|t| t.veh));
    let pools = if things { vec![rvas.vehicle_pool, rvas.object_pool] } else { vec![rvas.vehicle_pool] };
    pools.into_iter().find_map(|pool| {
        // (As far as the middle of a lorry beside it may be.)
        let around = trainer::find_nearby_entities_in_pool(base, rvas, pool, stand.at, reach + 9.0, &not, 24);
        around.into_iter().map(|a| a.1).find(|other| {
            trainer::read_entity_basis_and_pos(*other, rvas).is_some_and(|(right, ahead, up, at)| {
                let body = Body::of(read_entity_model_bounds(*other), &Stand { axes: [right, ahead, up], at });
                // (A lamp, a sign, a bag: what is as small as that is pushed aside.)
                body.half[0].min(body.half[1]) > 0.25 && its.meets(&body)
            })
        })
    })
}

/// The places the others' vehicles take, as points nowhere farther apart than a car is wide: a guest's own cars that stand
/// there go (`own_car_goes`).
fn places_of_the_others(base: u64, rvas: &RvaTable) -> Vec<[f32; 3]> {
    if !lets_through() {
        return Vec::new();
    }
    let vehicles: Vec<u64> = theirs().iter().filter(|t| is_all_there(base, rvas, t.veh, t.number)).map(|t| t.veh).collect();
    let mut places = Vec::new();
    for (veh, (_, ahead, _, at)) in vehicles.into_iter().filter_map(|v| Some((v, trainer::read_entity_basis_and_pos(v, rvas)?))) {
        let (low, high) = read_entity_model_bounds(veh);
        let half = ((high[1] - low[1]) / 2.0).clamp(0.0, 12.0);
        let steps = (half / ONE_PLACE_M).ceil() as i32;
        places.extend((-steps..=steps).map(|i| {
            let along = (i as f32 * ONE_PLACE_M).clamp(-half, half);
            std::array::from_fn(|c| at[c] + ahead[c] * along)
        }));
    }
    places
}

#[cfg(test)]
mod leonida_through_tests {
    use super::fake_title::{BASE, Kind, place, set_place, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const FAR: [f32; 3] = [100.0, 400.0, 20.0];
    /// A car's model: its corners at 0x30 and 0x40, and its type.
    static MODELS: [[AtomicU64; 64]; 2] = [const { [const { AtomicU64::new(0) }; 64] }; 2];
    static SOLID: Mutex<Vec<(u64, bool)>> = Mutex::new(Vec::new());

    extern "system" fn collide(entity: u64, on: u8, _: u8, _: u8) {
        SOLID.lock().unwrap().push((entity, on != 0));
    }

    fn solid(veh: u64) -> bool {
        SOLID.lock().unwrap().iter().rev().find(|s| s.0 == veh).is_none_or(|s| s.1)
    }

    fn model(i: usize, half: [f32; 3], kind: u8) -> u64 {
        let at = &raw const MODELS[i] as u64;
        for (c, h) in half.into_iter().enumerate() {
            assert!(trainer::safe_write::<f32>(at as usize + 0x30 + 4 * c, -h) && trainer::safe_write::<f32>(at as usize + 0x40 + 4 * c, h));
        }
        assert!(trainer::safe_write::<u8>(at as usize + 0x100, kind));
        at
    }

    fn fresh() -> fake_title::Title {
        let mut t = title();
        t.table.fn_set_entity_collision = collide as *const () as u64 - BASE;
        t.table.model_info_veh_type = 0x100;
        SOLID.lock().unwrap().clear();
        all_through().clear();
        t
    }

    fn make(t: &fake_title::Title, at: [f32; 3], model: u64) -> u64 {
        let veh = t.make(Kind::Vehicle, at);
        assert!(trainer::safe_write::<u64>((veh + 0x20) as usize, model));
        veh
    }

    fn at(at: [f32; 3]) -> Stand {
        Stand { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], at }
    }

    /// Updates of the title until `ms` later, in which its player says that it stands there; what `look` says at each.
    fn for_ms(t: &fake_title::Title, veh: u64, stand: Stand, goes: [f32; 3], ms: u64, mut look: impl FnMut()) {
        let until = hook_monotonic_ms() + ms;
        while hook_monotonic_ms() < until {
            has_its_place(BASE, &t.table, veh, (stand, goes), FAR, false, false);
            step_through(BASE, &t.table, 0);
            look();
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    /// A friend makes a car appear at a free place, and here a car of this game's own is parked right there.
    #[test]
    fn a_car_made_where_one_is_parked_runs_into_nothing_until_that_one_is_gone() {
        let t = fresh();
        let car = model(0, [1.0, 2.4, 0.7], 0);
        let parked = make(&t, [HERE[0] + 0.8, HERE[1] + 1.0, HERE[2]], car);
        // (The title makes it a little off, and higher.)
        let theirs = make(&t, [HERE[0], HERE[1], HERE[2] + 0.6], car);
        made_in_its_place(BASE, &t.table, theirs, at(HERE));
        assert!(!solid(theirs), "from the very first update");
        for_ms(&t, theirs, at(HERE), [0.0; 3], 1_400, || {
            assert!(!solid(theirs));
            assert!((0..3).all(|i| (place(theirs)[i] - HERE[i]).abs() < 0.02), "where its player has it: {:?}", place(theirs));
        });
        // The parked one drives off.
        set_place(parked, [HERE[0] + 30.0, HERE[1], HERE[2]]);
        for_ms(&t, theirs, at(HERE), [0.0; 3], 250, || {});
        assert!(solid(theirs) && !goes_through(theirs));
        assert!(solid(parked), "nothing is done with that one");
    }

    #[test]
    fn at_a_free_place_it_is_solid_after_a_second() {
        let t = fresh();
        let car = model(0, [1.0, 2.4, 0.7], 0);
        let beside = make(&t, [HERE[0] + 2.3, HERE[1], HERE[2]], car);
        let theirs = make(&t, HERE, car);
        made_in_its_place(BASE, &t.table, theirs, at(HERE));
        for_ms(&t, theirs, at(HERE), [0.0; 3], 800, || assert!(!solid(theirs)));
        for_ms(&t, theirs, at(HERE), [0.0; 3], 500, || {});
        assert!(solid(theirs) && solid(beside));
        // It is solid at once for who takes its wheel.
        made_in_its_place(BASE, &t.table, theirs, at(HERE));
        step_through(BASE, &t.table, theirs);
        assert!(solid(theirs) && !goes_through(theirs));
    }

    /// A street lamp's arm hangs over the place, here and at its player's.
    #[test]
    fn a_thing_that_was_always_there_does_not_make_a_ghost_of_it() {
        let t = fresh();
        let lamp = t.make(Kind::Object, HERE);
        assert!(trainer::safe_write::<u64>((lamp + 0x20) as usize, model(1, [3.0, 0.5, 5.0], 0)));
        let theirs = make(&t, HERE, model(0, [1.0, 2.4, 0.7], 0));
        made_in_its_place(BASE, &t.table, theirs, at(HERE));
        for_ms(&t, theirs, at(HERE), [0.0; 3], 2_700, || assert!(!solid(theirs)));
        for_ms(&t, theirs, at(HERE), [0.0; 3], 700, || {});
        assert!(solid(theirs));
    }

    #[test]
    fn one_brought_back_from_elsewhere_touches_nothing_on_the_way() {
        let t = fresh();
        let theirs = make(&t, HERE, model(0, [1.0, 2.4, 0.7], 0));
        for_ms(&t, theirs, at(HERE), [0.0; 3], 60, || assert!(solid(theirs)));
        // A fast one a little late is driven there as ever.
        let ahead = at([HERE[0] + 1.5, HERE[1], HERE[2]]);
        assert!(!has_its_place(BASE, &t.table, theirs, (ahead, [30.0, 0.0, 0.0]), FAR, false, false) && solid(theirs));
        let to = [HERE[0] + 9.0, HERE[1], HERE[2]];
        assert!(has_its_place(BASE, &t.table, theirs, (at(to), [0.0; 3]), FAR, false, false));
        assert!(!solid(theirs) && (place(theirs)[0] - to[0]).abs() < 0.02);
        for_ms(&t, theirs, at(to), [0.0; 3], 700, || {});
        assert!(solid(theirs));
    }

    #[test]
    fn a_plane_in_flight_runs_into_nothing_but_near_this_player() {
        let t = fresh();
        let plane = make(&t, HERE, model(1, [8.0, 7.0, 2.0], 1));
        let goes = [0.0, 118.0, 0.0];
        let flies = |player: [f32; 3], rides: bool| has_its_place(BASE, &t.table, plane, (at(HERE), goes), player, rides, false);
        // Where they shoot at each other a rocket has something to hit.
        assert!(!has_its_place(BASE, &t.table, plane, (at(HERE), goes), FAR, false, true) && solid(plane));
        assert!(!flies([HERE[0] + 30.0, HERE[1], HERE[2]], false) && solid(plane), "beside this player it is there");
        assert!(!flies(FAR, false) && !solid(plane), "driven as ever, through the trees");
        for_ms(&t, plane, at(HERE), goes, 500, || assert!(!solid(plane)));
        // On the runway, or beside this player: solid again.
        for_ms(&t, plane, at(HERE), [0.0, 5.0, 0.0], 500, || {});
        assert!(solid(plane));
        // The one this player rides in, wherever it is.
        assert!(!flies(HERE, true) && !solid(plane));
        let car = make(&t, HERE, model(0, [1.0, 2.4, 0.7], 0));
        assert!(!has_its_place(BASE, &t.table, car, (at(HERE), goes), FAR, false, false) && solid(car), "a car is no plane");
    }

    #[test]
    fn one_nobody_drives_any_more_does_not_fall() {
        let t = fresh();
        let theirs = make(&t, HERE, model(0, [1.0, 2.4, 0.7], 0));
        made_in_its_place(BASE, &t.table, theirs, at(HERE));
        step_through(BASE, &t.table, 0);
        for down in 1..5 {
            set_place(theirs, [HERE[0], HERE[1], HERE[2] - 0.2 * down as f32]);
            step_through(BASE, &t.table, 0);
            assert!((place(theirs)[2] - HERE[2]).abs() < 0.02);
        }
        nothing_goes_through(BASE, &t.table);
        assert!(solid(theirs) && all_through().is_empty());
    }

    #[test]
    fn two_bodies_meet_or_do_not() {
        let size = ([-1.0, -2.4, -0.7], [1.0, 2.4, 0.7]);
        let body = |x: f32, y: f32, z: f32, deg: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            Body::of(size, &Stand { axes: [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]], at: [x, y, z] })
        };
        let one = body(0.0, 0.0, 0.0, 0.0);
        assert!(one.meets(&body(1.5, 0.0, 0.0, 0.0)) && one.meets(&body(0.0, 4.0, 0.3, 0.0)));
        assert!(!one.meets(&body(2.1, 0.0, 0.0, 0.0)), "side by side in a car park");
        assert!(!one.meets(&body(0.0, 0.0, 1.5, 0.0)), "one on the bridge, one under it");
        assert!(one.meets(&body(3.0, 0.0, 0.0, 90.0)) && !one.meets(&body(3.5, 0.0, 0.0, 90.0)), "one across");
        assert!(!one.meets(&body(2.9, 3.2, 0.0, 45.0)), "corner by corner");
    }
}
