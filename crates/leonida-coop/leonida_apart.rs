// One of the host's cars that comes to stand in this player: included into `hook.rs`. Written for Leonida.
//
// None is asked for where they are, nor in the way of who drives (`leonida_beside.rs`). But what is made takes its time, and
// one that stands here may be put where the host has it by now, metres on: either may end up in the player or in what they
// drive, and the title throws two bodies in one place apart. On a motorbike that is a death.
//
// So one that is new here, or that was just put somewhere else, does not run into this player, nor into their vehicle, while it
// is in them: the title's own way of having two things pass through each other, which leaves both as solid as ever for the
// ground and for everything else (what SET_ENTITY_NO_COLLISION_ENTITY calls, `(handle, handle, for now)`). It is said again
// at every update for as long as it is so. Whoever drives into a car that was there hits it as ever.
//
// One the title is still making, or takes away, is not told of (`leonida_all_there.rs`): it is once it is all there.

/// How long one is new here after it was made or put somewhere else.
const NEW_HERE_MS: u64 = 1_000;
/// What a car may go between two updates, over what its speed says, before it was put there.
const PUT_THERE_M: f32 = 1.5;
/// Cars this near are looked at: none farther off comes to stand in the player within an update.
const LOOKED_AT_M: f32 = 60.0;
/// It is said a little before they touch, for as far as they go in this time.
const JUST_BEFORE_S: f32 = 0.05;

#[derive(Clone, Copy, Debug)]
struct SeenHere {
    veh: u64,
    number: u32,
    at: [f32; 3],
    ms: u64,
    /// Until when it is new here; once it is in the player, until it is out of them.
    new_until_ms: u64,
    in_them: bool,
}

static SEEN_HERE: Mutex<Vec<SeenHere>> = Mutex::new(Vec::new());

/// `LEONIDA_ONLINE_APART=0`: one that comes to stand in the player runs into them, as before.
fn is_kept_apart() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_APART")
}

/// Two entities run into each other no more, for now. False: the title was not asked.
fn pass_through_each_other(base: u64, rvas: &RvaTable, one: u64, other: u64) -> bool {
    if rvas.fn_set_entity_no_collision_entity == 0 {
        return false;
    }
    let (Some(one), Some(other)) = (get_entity_script_handle(base, rvas, one), get_entity_script_handle(base, rvas, other)) else {
        return false;
    };
    // SAFETY: the title's own call, on its own thread, with the handles of two entities that are there.
    let set: extern "system" fn(*const trainer::ScriptHandle, *const trainer::ScriptHandle, u8) =
        unsafe { std::mem::transmute((base + rvas.fn_set_entity_no_collision_entity) as usize) };
    set(&one, &other, 1);
    true
}

/// Once an update, after the host's cars were put where they are by now. `cars`: those, with how they go; `me`: this player,
/// and what they are in (0: on foot).
fn keep_new_ones_apart(base: u64, rvas: &RvaTable, cars: &[(u64, [f32; 3])], (ped, vehicle): (u64, u64), now_ms: u64) {
    if !is_kept_apart() || rvas.fn_set_entity_no_collision_entity == 0 {
        return;
    }
    let mine = if vehicle > 0x10000 { vehicle } else { ped };
    let Some((right, ahead, up, me)) = trainer::read_entity_basis_and_pos(mine, rvas) else { return };
    let i_go = read_entity_velocity_direct(base, rvas, mine).filter(|v| v.iter().all(|x| x.is_finite())).unwrap_or([0.0; 3]);
    let takes = if vehicle > 0x10000 {
        Takes::of(read_entity_model_bounds(vehicle), me, extract_yaw_pitch_roll_from_basis(right, ahead, up).0)
    } else {
        Takes::person(me)
    };
    let mut seen = SEEN_HERE.lock().unwrap_or_else(|e| e.into_inner());
    let before = std::mem::take(&mut *seen);
    for &(veh, goes) in cars {
        if veh == vehicle {
            continue;
        }
        let Some((right, ahead, up, at)) = trainer::read_entity_basis_and_pos(veh, rvas) else { continue };
        if !near(at, me, LOOKED_AT_M) {
            continue;
        }
        let number = entity_number(rvas, veh);
        let last = before.iter().find(|s| s.veh == veh && s.number == number);
        let put_there = last.is_none_or(|s| {
            let speed = goes.iter().map(|v| v * v).sum::<f32>().sqrt();
            let since_s = now_ms.saturating_sub(s.ms) as f32 / 1000.0;
            let may_go = PUT_THERE_M + 1.5 * if speed.is_finite() { speed } else { 0.0 } * since_s;
            !near(s.at, at, may_go)
        });
        let new_until_ms = if put_there { now_ms + NEW_HERE_MS } else { last.map_or(0, |s| s.new_until_ms) };
        let mut in_them = false;
        if now_ms < new_until_ms || last.is_some_and(|s| s.in_them) {
            let car = Takes::of(read_entity_model_bounds(veh), at, extract_yaw_pitch_roll_from_basis(right, ahead, up).0);
            // (On a slope, or a little late: a hand's breadth more of each.)
            let wide = Takes { half: car.half.map(|h| h + 0.15), ..car };
            let soon = |of: &Takes| Takes { middle: std::array::from_fn(|i| of.middle[i] + (i_go[i] - goes[i]) * JUST_BEFORE_S), ..*of };
            in_them = wide.touches(&takes) || wide.touches(&soon(&takes));
        }
        if in_them && vehicle_is_all_there(base, rvas, veh, number) {
            // (Who sits on a motorbike is a body of their own.)
            let on = vehicle > 0x10000 && vehicle_is_all_there(base, rvas, vehicle, entity_number(rvas, vehicle));
            let mut told = on && pass_through_each_other(base, rvas, veh, vehicle);
            if person_is_all_there(base, rvas, ped, entity_number(rvas, ped)) {
                told |= pass_through_each_other(base, rvas, veh, ped);
            }
            if told && !last.is_some_and(|s| s.in_them) {
                tracing::info!(new = last.is_none(), "online: one of the host's cars came to stand in the player; it passes through them");
            }
        }
        seen.push(SeenHere { veh, number, at, ms: now_ms, new_until_ms, in_them });
    }
}

#[cfg(test)]
mod leonida_apart_tests {
    use super::fake_title::{BASE, Kind, has_state, set_model, set_place, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    static APART: AtomicU32 = AtomicU32::new(0);

    extern "system" fn apart(_: *const trainer::ScriptHandle, _: *const trainer::ScriptHandle, for_now: u8) {
        assert_eq!(for_now, 1);
        APART.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn a_car_put_in_the_player_passes_through_and_one_they_drive_into_does_not() {
        let mut t = title();
        t.table.fn_set_entity_no_collision_entity = apart as *const () as u64 - BASE;
        SEEN_HERE.lock().unwrap().clear();
        let ped = t.make(Kind::Ped, HERE);
        let bike = t.make(Kind::Vehicle, HERE);
        let car = t.make(Kind::Vehicle, [HERE[0], HERE[1] + 30.0, HERE[2]]);
        [ped, bike, car].into_iter().for_each(|one| set_model(one, 7));
        let mut now = 10_000;
        let mut update = |goes: [f32; 3]| {
            now += 16;
            APART.store(0, Ordering::SeqCst);
            keep_new_ones_apart(BASE, &t.table, &[(car, goes)], (ped, bike), now);
            APART.load(Ordering::SeqCst)
        };
        assert_eq!(update([0.0; 3]), 0, "it is new, and 30 m off");
        // Put on them all at once: neither the motorbike nor who rides it, for as long as it is there.
        set_place(car, [HERE[0], HERE[1] + 0.5, HERE[2]]);
        for _ in 0..200 {
            assert_eq!(update([0.0; 3]), 2);
        }
        // The title brings it to another state: it is left alone, and told of again when that is done.
        has_state(car, 4, 6);
        assert_eq!(update([0.0; 3]), 0);
        has_state(car, 4, 4);
        assert_eq!(update([0.0; 3]), 2);
        set_place(car, [HERE[0], HERE[1] + 30.0, HERE[2]]);
        (0..100).for_each(|_| assert_eq!(update([0.0; 3]), 0));
        // It comes along the road, step by step, and is hit as ever.
        for step in 0..60 {
            set_place(car, [HERE[0], HERE[1] + 30.0 - 0.5 * step as f32, HERE[2]]);
            assert_eq!(update([0.0, -30.0, 0.0]), 0, "at step {step}");
        }
        SEEN_HERE.lock().unwrap().clear();
    }
}
