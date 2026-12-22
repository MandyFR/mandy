// After a teleport: included into `hook.rs`. Written for Leonida.
//
// A teleport ([`apply_teleport_safe_ex`]) keeps the player from harm for a few seconds and, far away or where no ground
// was found, holds them, or their vehicle, still until the ground is there. The original engine takes both off again in a
// step of its main loop that is not among what was taken over of it, so both stayed on for good. This is that step, from
// what the teleport leaves in [`PENDING_WP_SETTLE`] and in the shield's marks. It goes on after a session, and after the
// engine failed: whoever left a moment after a teleport is let go as well.

/// The title's number of the character the shield is on: another one may have its address since.
static TELEPORT_FALL_SHIELD_NUMBER: AtomicU32 = AtomicU32::new(0);

/// The updates between two looks for the ground.
const SETTLE_LOOKS: u32 = 3;
/// Ground this near under where the player is held is theirs; further down only once half the time is over: what they
/// are to stand on, a floor or a bridge, may still be on its way.
const SETTLE_NEAR_M: f32 = 2.5;
/// One held who is further than this off their place fell: put back.
const SETTLE_OFF_M: f32 = 0.75;
/// How long the shield stays after the hold ended, and the most while the player still falls.
const LANDS_FOR_US: u64 = 1_500_000;
const FALLS_FOR_US: u64 = 3_000_000;
/// Faster down than this, in metres a second, is a fall.
const FALLS_M_S: f32 = -4.0;

/// Whether a teleport's hold or its shield is still on. Lock-free.
fn settle_waits() -> bool {
    HAS_PENDING_WP_SETTLE.load(Ordering::Acquire)
        || TELEPORT_FALL_SHIELD_UNTIL_US.load(Ordering::Acquire) != 0
        || WP_SETTLE_FROZEN_ENT.load(Ordering::Acquire) != 0
        || WP_SETTLE_RAGDOLL_PED.load(Ordering::Acquire) != 0
}

/// The hold and the shield at an update of the title.
fn step_settle(base: u64, rvas: &RvaTable, now_us: u64) {
    if !settle_waits() {
        return;
    }
    if hold_ends(base, rvas, now_us) {
        *PENDING_WP_SETTLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if HAS_PENDING_WP_SETTLE.swap(false, Ordering::AcqRel) && TELEPORT_FALL_SHIELD_UNTIL_US.load(Ordering::Acquire) != 0 {
            TELEPORT_FALL_SHIELD_UNTIL_US.fetch_max(now_us + LANDS_FOR_US, Ordering::AcqRel);
            TELEPORT_FALL_SHIELD_HARD_CAP_US.fetch_max(now_us + FALLS_FOR_US, Ordering::AcqRel);
        }
        release_wp_settle_freeze(base, rvas);
    }
    let until = TELEPORT_FALL_SHIELD_UNTIL_US.load(Ordering::Acquire);
    if until == 0 || now_us < until || HAS_PENDING_WP_SETTLE.load(Ordering::Acquire) {
        return;
    }
    let ped = TELEPORT_FALL_SHIELD_PED.load(Ordering::Acquire);
    let falls = || {
        let at = read_ped_vehicle_ptr(base, rvas, ped).unwrap_or(ped);
        read_entity_velocity_direct(base, rvas, at).is_some_and(|v| v[2] < FALLS_M_S)
    };
    if now_us < TELEPORT_FALL_SHIELD_HARD_CAP_US.load(Ordering::Acquire) && shielded_is_there(base, rvas) && falls() {
        return;
    }
    lift_teleport_shield(base, rvas);
}

/// Whether what is held is to be let go now: the ground is there and they are on it, there is no more time, or they are
/// no longer who, or where, was held.
fn hold_ends(base: u64, rvas: &RvaTable, now_us: u64) -> bool {
    let mut pending = PENDING_WP_SETTLE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = pending.as_mut() else { return true };
    let Some(ped) = read_local_ped(base, rvas) else { return now_us >= p.deadline_us };
    let held = p.settle_veh.unwrap_or(ped);
    let there = trainer::is_entity_live_in_pool(base, rvas, if p.settle_veh.is_some() { rvas.vehicle_pool } else { rvas.ped_pool }, held);
    if !there || WP_SETTLE_FROZEN_ENT.load(Ordering::Acquire) != held || read_current_vehicle(base, rvas) != p.settle_veh {
        return true;
    }
    p.tick_count += 1;
    let late = now_us >= p.deadline_us;
    if !late && p.tick_count % SETTLE_LOOKS != 0 {
        return false;
    }
    let (is_veh, [x, y, z]) = (p.settle_veh.is_some(), p.target);
    let floor = if p.is_explicit_3d {
        probe_explicit_3d_local_floor(base, rvas, held, x, y, z)
            .or_else(|| probe_explicit_3d_fallback_floor(base, rvas, held, x, y, z))
    } else {
        probe_ground_surface_smart(base, rvas, held, x, y, z)
    };
    let half = p.started_us + p.deadline_us.saturating_sub(p.started_us) / 2;
    if let Some(floor) = floor.filter(|f| z - f <= SETTLE_NEAR_M || now_us >= half) {
        // (This also lets a vehicle go.)
        write_settle_entity_pos(base, rvas, held, is_veh, [x, y, floor + teleport_ground_clearance_m(is_veh).min(0.95)], false);
        return true;
    }
    if !late && let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(held, rvas) {
        let off = (0..3).map(|i| (at[i] - p.target[i]).powi(2)).sum::<f32>().sqrt();
        if off > SETTLE_OFF_M {
            write_settle_entity_pos(base, rvas, held, is_veh, p.target, true);
            engage_wp_settle_freeze(base, rvas, held, ped, is_veh);
        }
    }
    late
}

/// Whether the character with the shield is still there.
fn shielded_is_there(base: u64, rvas: &RvaTable) -> bool {
    let ped = TELEPORT_FALL_SHIELD_PED.load(Ordering::Acquire);
    trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped)
        && entity_number(rvas, ped) == TELEPORT_FALL_SHIELD_NUMBER.load(Ordering::Acquire)
}

/// Takes off what the teleport put on, and nothing that was on before it.
fn lift_teleport_shield(base: u64, rvas: &RvaTable) {
    let there = shielded_is_there(base, rvas);
    let (ped, number) = (TELEPORT_FALL_SHIELD_PED.swap(0, Ordering::AcqRel), TELEPORT_FALL_SHIELD_NUMBER.swap(0, Ordering::AcqRel));
    let added = TELEPORT_FALL_SHIELD_ADDED_MASK.swap(0, Ordering::AcqRel);
    TELEPORT_FALL_SHIELD_HARD_CAP_US.store(0, Ordering::Release);
    TELEPORT_FALL_SHIELD_UNTIL_US.store(0, Ordering::Release);
    if !there || added == 0 {
        return;
    }
    let bits = (0..32u32).filter(|bit| added & (1 << bit) != 0);
    if rvas.fn_get_or_create_damage_proof_comp != 0 && rvas.fn_set_damage_proof_comp_flag != 0 {
        // SAFETY: the two calls the shield was put on with.
        let (get_or_create, set_flag): (extern "system" fn(u64) -> u64, extern "system" fn(u64, u32, u8)) = unsafe {
            (
                std::mem::transmute((base + rvas.fn_get_or_create_damage_proof_comp) as usize),
                std::mem::transmute((base + rvas.fn_set_damage_proof_comp_flag) as usize),
            )
        };
        let comp = get_or_create(ped);
        if comp > 0x10000 {
            bits.for_each(|bit| set_flag(comp, bit, 0));
        }
    } else if rvas.fn_set_entity_damage_proof != 0 {
        // SAFETY: as above.
        let set: extern "system" fn(u64, u32, u8) =
            unsafe { std::mem::transmute((base + rvas.fn_set_entity_damage_proof) as usize) };
        bits.for_each(|bit| set(ped, bit, 0));
    }
    tracing::debug!(number, "online: the player can be hurt again after the teleport");
}

/// The title's own number of an entity: another one at the same address has another. 0 if it cannot be read.
fn entity_number(rvas: &RvaTable, entity: u64) -> u32 {
    if entity <= 0x10000 {
        return 0;
    }
    trainer::safe_read::<u32>((entity + rvas.ped_entity_id) as usize).unwrap_or(0)
}

#[cfg(test)]
mod leonida_settle_tests {
    use super::fake_title::{Did, Kind, place, proofs, set_proofs, title};
    use super::*;

    const HOST: [f32; 3] = [900.0, 100.0, 30.0];
    const SHIELD: u32 = 1 << 2 | 1 << 4;

    /// The updates of the title from now on, one each 33 ms, until `ms` after the teleport.
    fn go_on(t: &fake_title::Title, from_us: u64, ms: std::ops::Range<u64>, mut look: impl FnMut(u64)) {
        for at in ms.step_by(33) {
            step_settle(fake_title::BASE, &t.table, from_us + at * 1_000);
            look(at);
        }
    }

    #[test]
    fn a_guest_far_from_the_host_is_held_until_the_ground_is_there_and_can_be_hurt_again() {
        let t = title();
        let ped = t.player([100.0, 100.0, 20.0]);
        let from = hook_monotonic_us();
        apply_teleport_safe_ex(fake_title::BASE, &t.table, HOST, false, true);
        assert_eq!(proofs(ped), SHIELD, "nothing hurts them on the way down");
        assert!(leonida_needs_tick() && WP_SETTLE_FROZEN_ENT.load(Ordering::SeqCst) == ped);
        // No ground yet; what they fall meanwhile is taken back.
        fake_title::set_place(ped, [900.0, 100.0, 21.0]);
        go_on(&t, from, 0..1_000, |_| {});
        assert_eq!(place(ped), HOST);
        assert!(!t.did().contains(&Did::Freed(ped)));
        t.ground(Some(28.9));
        go_on(&t, from, 1_000..1_200, |_| {});
        assert!((place(ped)[2] - 29.75).abs() < 0.01, "on it: {:?}", place(ped));
        assert!(t.did().contains(&Did::Freed(ped)) && WP_SETTLE_FROZEN_ENT.load(Ordering::SeqCst) == 0);
        assert_eq!(proofs(ped), SHIELD, "for a moment still");
        go_on(&t, from, 1_200..4_100, |_| {});
        assert_eq!(proofs(ped), 0, "a grenade ten seconds later counts");
        assert!(!settle_waits(), "nothing is left to do");
    }

    #[test]
    fn a_car_is_let_go_and_what_kept_its_driver_from_harm_before_stays() {
        let t = title();
        let (ped, car) = (t.player([100.0, 100.0, 20.0]), t.make(Kind::Vehicle, [100.0, 100.0, 20.0]));
        t.sit(ped, car, 0);
        // A mission's own word on collisions: not the teleport's to take away.
        set_proofs(ped, 1 << 2 | 1 << 9);
        let from = hook_monotonic_us();
        apply_teleport_safe_ex(fake_title::BASE, &t.table, HOST, false, true);
        assert_eq!(proofs(ped), 1 << 9 | SHIELD);
        t.did();
        // The ground never comes: let go when the time is over all the same.
        let mut free_at = None;
        go_on(&t, from, 0..12_000, |at| {
            if free_at.is_none() && t.did().contains(&Did::Freed(car)) {
                free_at = Some(at);
            }
        });
        assert!(free_at.is_some_and(|at| (6_400..6_700).contains(&at)), "{free_at:?}");
        assert_eq!(proofs(ped), 1 << 2 | 1 << 9);
        assert!(!settle_waits());
    }

    #[test]
    fn a_floor_far_down_is_taken_only_late_and_one_who_got_out_is_let_go() {
        let t = title();
        let ped = t.player([100.0, 100.0, 20.0]);
        let from = hook_monotonic_us();
        apply_teleport_safe_ex(fake_title::BASE, &t.table, HOST, false, true);
        // The street under the roof the host stands on is there first.
        t.ground(Some(10.0));
        go_on(&t, from, 0..1_900, |_| {});
        assert_eq!(place(ped), HOST);
        go_on(&t, from, 1_900..2_200, |_| {});
        assert!((place(ped)[2] - 10.85).abs() < 0.01, "{:?}", place(ped));
        go_on(&t, from, 2_200..9_000, |_| {});
        // Held in a car, and out of it.
        let car = t.make(Kind::Vehicle, [100.0, 100.0, 20.0]);
        t.ground(None);
        t.sit(ped, car, 0);
        let from = hook_monotonic_us();
        apply_teleport_safe_ex(fake_title::BASE, &t.table, [100.0, 900.0, 30.0], false, true);
        t.did();
        detach_ped_from_vehicle(fake_title::BASE, &t.table, ped);
        go_on(&t, from, 0..40, |_| {});
        assert!(t.did().contains(&Did::Freed(car)));
    }

    #[test]
    fn another_character_at_the_same_address_is_left_as_they_are() {
        let t = title();
        let ped = t.player([100.0, 100.0, 20.0]);
        let from = hook_monotonic_us();
        apply_teleport_safe_ex(fake_title::BASE, &t.table, HOST, false, true);
        // They died, and the title made somebody whom nothing hurts in their place.
        fake_title::remove(ped);
        let other = t.player([0.0, 50.0, 10.0]);
        assert_eq!(other, ped);
        set_proofs(other, SHIELD);
        go_on(&t, from, 0..9_000, |_| {});
        assert_eq!(proofs(other), SHIELD);
        assert!(!settle_waits());
    }

    #[test]
    fn a_short_way_leaves_no_shield_either() {
        let t = title();
        t.ground(Some(18.8));
        let ped = t.player([100.0, 100.0, 20.0]);
        let from = hook_monotonic_us();
        apply_teleport_safe_ex(fake_title::BASE, &t.table, [110.0, 100.0, 20.0], false, true);
        assert!(proofs(ped) == SHIELD && !HAS_PENDING_WP_SETTLE.load(Ordering::SeqCst));
        go_on(&t, from, 0..3_700, |_| {});
        assert_eq!(proofs(ped), SHIELD);
        go_on(&t, from, 3_700..4_000, |_| {});
        assert_eq!(proofs(ped), 0);
    }
}
