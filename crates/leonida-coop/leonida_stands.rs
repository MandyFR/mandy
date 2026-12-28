// One of the host's that comes to stand is there when it is left to itself: included into `hook.rs`. Written for Leonida.
//
// What stands is brought to its place at one update in four, or in twelve from forty metres on ([`rests_now`]), for it is
// there. Whether it stands was read from the host's last word; but it is shown a tenth or two of a second later than that
// (`leonida_path.rs`), and was still on its way. So a car that braked for a light kept the speed it had for up to twelve
// updates, went past where it stops, and was fetched back in a dozen jerks, seven a second; and so was whoever stopped on the
// pavement. Now it is seen to at each update until it has stood for a while ([`comes_to_stand`]).
//
// And a car that stands does so on its own springs: how high that is differs from one game to the other by what is loaded of
// the ground and the wheels, and by the waves under a boat. It was put at the host's height each time it was two centimetres
// off, against the title's own weight and springs, for as long as it stood ([`at_its_own_height`]).
//
// `LEONIDA_ONLINE_COMES_TO_STAND=0`: as before.

/// It is seen to for so long after it last went: how late it may be shown, and what is off then to be made good.
const STANDS_AFTER_MS: u64 = 1_500;
/// Slower than this, in metres a second, one stands. (As [`rests_now`] has it.)
const RESTS_BELOW_MPS: f32 = 0.3;
/// A car's own height counts if it is no farther than this from the host's, and a boat's.
const OWN_HEIGHT_M: f32 = 0.15;
const OWN_HEIGHT_AFLOAT_M: f32 = 0.8;
/// One that is not at its place yet is put there, height and all.
const AT_ITS_PLACE_M: f32 = 1.0;
const WENT_KEPT: usize = 2_048;

/// When each of the host's went last, by its sort and number.
static WENT: Mutex<std::collections::BTreeMap<(bool, u32), u64>> = Mutex::new(std::collections::BTreeMap::new());

fn stopping_is_followed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_COMES_TO_STAND")
}

/// Whether one that `goes`, by the host's last word, or went a moment ago, is still to be seen to as one that goes.
fn comes_to_stand(slot: &CoopWorldSyncSlot, goes: bool, now_ms: u64) -> bool {
    if !stopping_is_followed() {
        return goes;
    }
    let mut went = WENT.lock().unwrap_or_else(|e| e.into_inner());
    let key = (slot.is_veh, slot.net_id);
    if goes {
        if went.len() >= WENT_KEPT {
            went.retain(|_, ms| now_ms.saturating_sub(*ms) < STANDS_AFTER_MS);
        }
        went.insert(key, now_ms);
        return true;
    }
    let lately = went.get(&key).is_some_and(|ms| now_ms.saturating_sub(*ms) < STANDS_AFTER_MS);
    if !lately {
        went.remove(&key);
    }
    lately
}

/// The session is over.
pub(crate) fn leonida_forget_who_went() {
    WENT.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Where one of the host's vehicles that goes at `goes` and is to be at `to` is put: at the height this game has it stand, if
/// that is about the same.
fn at_its_own_height(rvas: &RvaTable, slot: &CoopWorldSyncSlot, to: [f32; 3], goes: [f32; 3]) -> [f32; 3] {
    let veh = slot.ent_ptr;
    if !slot.is_veh || slot.is_mission || !stopping_is_followed() || !near(goes, [0.0; 3], HARDLY_GOES) || !is_in_the_physics(rvas, veh) {
        return to;
    }
    let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(veh, rvas) else { return to };
    let afloat = matches!(read_vehicle_type(veh, rvas), Some(9..=11));
    let most = if afloat { OWN_HEIGHT_AFLOAT_M } else { OWN_HEIGHT_M };
    let own = on_the_map(at, to) <= AT_ITS_PLACE_M && (at[2] - to[2]).abs() <= most;
    if own { [to[0], to[1], at[2]] } else { to }
}

#[cfg(test)]
mod leonida_stands_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;
    use menyoo_mp_proto::path::{Place, TruePath};

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    /// A car at 12 m/s, `away` metres from the player, that brakes at 7 m/s² and stands: how far it goes past where it stops,
    /// and how many times it is fetched back by more than a centimetre at once. By the engine's own code for it, at 30
    /// updates a second, in a title whose cars go on at the speed they have.
    fn brakes(away: f32) -> (f32, usize) {
        let t = title();
        leonida_forget_who_went();
        crate::coop::leonida_named_for_tests(&[9], &[]);
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        let way = |s: f32| -> (f32, f32) {
            let s = (s - 1.0).max(0.0);
            let took = 12.0 / 7.0;
            let b = s.min(took);
            (12.0 * b - 3.5 * b * b, (12.0 - 7.0 * b).max(0.0))
        };
        let place = |s: f32| {
            let (x, v) = way(s);
            // (Before it brakes it goes evenly.)
            let x = if s < 1.0 { 12.0 * (s - 1.0) } else { x };
            ([HERE[0] + away, HERE[1] + x, HERE[2]], [0.0, v, 0.0])
        };
        let car = t.make(Kind::Vehicle, place(0.0).0);
        let mut slot = CoopWorldSyncSlot { ent_ptr: car, ..leonida_streets_tests::slot(9, place(0.0).0) };
        let (mut path, dt) = (TruePath::new(), 1.0f32 / 30.0);
        let (mut last, mut past, mut back) = (place(0.0).0, 0.0f32, 0);
        let stops = place(9.0).0[1];
        for i in 1..240u64 {
            let (s, now_ms) = (i as f32 * dt, 10_000 + (i as f32 * dt * 1_000.0) as u64);
            let (pos, vel) = place(s);
            // The host's word of it, 40 ms on the way.
            path.hear(Place { stamp_ms: now_ms as u32 - 40, pos: place(s - 0.04).0, vel: place(s - 0.04).1, yaw_deg: 0.0 }, now_ms as u32);
            (slot.target_pos, slot.last_vel) = (pos, vel);
            if !rests_now(&slot, HERE, 100 + i, now_ms)
                && let Some(seen) = path.look(now_ms as u32, false)
                && !keeps_to_its_path(BASE, &t.table, car, &seen, None, dt, now_ms)
            {
                let to = at_its_own_height(&t.table, &slot, seen.pos, seen.vel);
                move_coop_entity_smooth_3d(BASE, &t.table, car, t.table.vehicle_pool, to, 0.0, 0.0, 0.0, seen.vel, dt);
            }
            let (is, goes) = (fake_title::place(car), fake_title::speed(car));
            fake_title::set_place(car, std::array::from_fn(|c| is[c] + goes[c] * dt));
            let is = fake_title::place(car);
            if s > 1.5 {
                past = past.max(is[1] - stops);
                back += usize::from(last[1] - is[1] > 0.01);
            }
            last = is;
        }
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_forget_named_for_tests();
        (past, back)
    }

    #[test]
    fn a_car_that_brakes_stops_where_it_does_and_is_not_fetched_back() {
        for away in [15.0, 60.0] {
            let is = brakes(away);
            SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_COMES_TO_STAND"));
            let was = brakes(away);
            SAY_NO.with_borrow_mut(Vec::clear);
            println!("{away} m off: {:.2} m past it, {} times back; before {:.2} m, {} times", is.0, is.1, was.0, was.1);
            assert!(is.0 < 0.06 && is.1 <= 2, "{away} m off: {is:?}");
            if away > 40.0 {
                assert!(was.0 > 0.2 && was.1 > is.1, "{away} m off, as it was: {was:?}");
            }
        }
    }

    #[test]
    fn one_that_stood_for_a_while_rests() {
        leonida_forget_who_went();
        let slot = leonida_streets_tests::slot(5, HERE);
        assert!(!comes_to_stand(&slot, false, 1_000));
        assert!(comes_to_stand(&slot, true, 2_000) && comes_to_stand(&slot, false, 3_400));
        assert!(!comes_to_stand(&slot, false, 3_500) && !comes_to_stand(&slot, false, 3_600));
        let person = CoopWorldSyncSlot { is_veh: false, ..slot };
        assert!(comes_to_stand(&person, true, 4_000) && !comes_to_stand(&slot, false, 4_010), "another one by the same number");
    }

    /// Two centimetres and more over or under the host's it stays on its own wheels; half a metre off it is put there.
    #[test]
    fn a_car_that_stands_does_so_on_its_own_springs() {
        let t = title();
        let car = t.make(Kind::Vehicle, HERE);
        let slot = CoopWorldSyncSlot { ent_ptr: car, ..leonida_streets_tests::slot(9, HERE) };
        let to = |up: f32, goes: f32| at_its_own_height(&t.table, &slot, [HERE[0] + 0.1, HERE[1], HERE[2] + up], [0.0, goes, 0.0])[2] - HERE[2];
        assert_eq!([to(0.05, 0.0), to(-0.1, 0.0)], [0.0; 2]);
        assert!(to(0.5, 0.0) > 0.4 && to(0.05, 3.0) > 0.04, "another floor; one that goes");
        fake_title::leaves_the_physics(car);
        assert!(to(0.05, 0.0) > 0.04, "nothing holds it up");
    }
}
