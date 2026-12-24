// A vehicle just made here for somebody else, included into `hook.rs`. Written for Leonida.
//
// The title makes it in a colour of its own and takes some updates to give it the part its paint is kept in; the engine
// then waited for its finest model as well, so that a friend's car was white for four seconds. It is not shown now before
// it has its paint, for half a second at the most, and its paint is asked for as soon as it can take any.

/// Not shown for longer than this, painted or not.
const UNSEEN_AT_MOST_MS: u64 = 500;
/// Its paint is tried at each update for this long; after that the engine does it, now and then.
const PAINTED_WITHIN_MS: u64 = 10_000;

/// One just made.
#[derive(Clone, Copy, Debug)]
struct FreshCar {
    veh: u64,
    number: u32,
    made_ms: u64,
    updates: u32,
    painted: bool,
    seen: bool,
}

static FRESH_CARS: Mutex<Vec<FreshCar>> = Mutex::new(Vec::new());

fn fresh_cars() -> std::sync::MutexGuard<'static, Vec<FreshCar>> {
    FRESH_CARS.lock().unwrap_or_else(|e| e.into_inner())
}

impl FreshCar {
    /// Whether it is to be shown from now on.
    fn comes_into_sight(&mut self, now_ms: u64) -> bool {
        !self.seen
            && (self.painted || now_ms.saturating_sub(self.made_ms) >= UNSEEN_AT_MOST_MS)
            && {
                self.seen = true;
                true
            }
    }

    fn is_done(&self, now_ms: u64) -> bool {
        self.seen && (self.painted || now_ms.saturating_sub(self.made_ms) >= PAINTED_WITHIN_MS)
    }
}

/// `veh` was made for another player: it is not seen before it has its paint.
fn made_unpainted(base: u64, rvas: &RvaTable, veh: u64) {
    let car = FreshCar {
        veh,
        number: entity_number(rvas, veh),
        made_ms: hook_monotonic_ms(),
        updates: 0,
        painted: false,
        seen: false,
    };
    apply_entity_visible_native(base, rvas, veh, false);
    let mut all = fresh_cars();
    all.retain(|c| c.veh != veh);
    all.push(car);
}

/// Whether `veh` is kept out of sight for its paint.
fn is_unpainted(veh: u64) -> bool {
    fresh_cars().iter().any(|c| c.veh == veh && !c.seen)
}

/// `veh` has its paint.
fn has_its_paint(veh: u64) {
    fresh_cars()
        .iter_mut()
        .filter(|c| c.veh == veh)
        .for_each(|c| c.painted = true);
}

/// Whether the title has the list of this vehicle's own colours by now. The engine keeps the list it finds for a model for
/// good, and takes another's when there is none yet.
fn has_its_colours(base: u64, rvas: &RvaTable, number: u32) -> bool {
    !collect_paint_swatches_for_category(base, rvas, number, rvas.veh_paint_cat_primary).is_empty()
}

/// The colour a player says their vehicle has, on the one just made for them, as soon as the title takes it. The engine
/// puts it on again once the finest model is there, as it did.
fn paint_fresh(base: u64, rvas: &RvaTable, veh: u64, rgb: [u8; 3]) {
    let waits = {
        let mut all = fresh_cars();
        let Some(car) = all.iter_mut().find(|c| c.veh == veh && !c.painted) else {
            return;
        };
        car.updates += 1;
        car.updates < PAINT_WAITS
    };
    let number = entity_number(rvas, veh);
    if waits || !takes_paint(base, rvas, number) || !has_its_colours(base, rvas, number) || friends_parts(base, rvas, veh) != FriendsParts::GoOn {
        return;
    }
    let (on, item, ..) = apply_coop_proxy_paint_rgb_fast_ex(base, rvas, veh, 0, rgb, false);
    if on {
        if item != 0 {
            let _ = commit_vehicle_color_state_to_shader(base, rvas, veh, number);
        }
        has_its_paint(veh);
    }
}

/// Shows those that are to be seen by now, after all else of an update.
fn step_fresh(base: u64, rvas: &RvaTable) {
    let now_ms = hook_monotonic_ms();
    let mut shown = Vec::new();
    fresh_cars().retain_mut(|car| {
        if !still_stands(base, rvas, car.veh, car.number) {
            return false;
        }
        if car.comes_into_sight(now_ms) {
            shown.push((car.veh, car.painted, now_ms.saturating_sub(car.made_ms)));
        }
        !car.is_done(now_ms)
    });
    // (Nor before its driver sits in it: `leonida_drivers.rs`.)
    for (veh, painted, after_ms) in shown.into_iter().filter(|car| !waits_for_its_driver(car.0)) {
        apply_entity_visible_native(base, rvas, veh, true);
        let how = if painted {
            "in its paint"
        } else {
            "without its paint yet"
        };
        tracing::debug!(target: PROXY_LOG, "another player's vehicle is seen {after_ms} ms after it was made, {how}");
    }
}

#[cfg(test)]
mod leonida_fresh_tests {
    use super::fake_title::{BASE, Kind, title};
    use super::*;

    #[test]
    fn a_car_is_seen_in_its_paint_or_after_half_a_second() {
        let new = FreshCar {
            veh: 1,
            number: 1,
            made_ms: 1_000,
            updates: 0,
            painted: false,
            seen: false,
        };
        let mut car = new;
        assert!(!car.comes_into_sight(1_000) && !car.comes_into_sight(1_499));
        assert!(
            car.comes_into_sight(1_500) && !car.comes_into_sight(1_536),
            "once"
        );
        assert!(
            !car.is_done(1_536) && car.is_done(11_000),
            "its paint is still asked for"
        );
        let mut car = FreshCar {
            painted: true,
            ..new
        };
        assert!(car.comes_into_sight(1_180) && car.is_done(1_180));
    }

    /// Whether the title shows it, by its calls.
    static SHOWN: Mutex<Vec<(u64, bool)>> = Mutex::new(Vec::new());

    extern "system" fn show(of: *const trainer::ScriptHandle, seen: u8) {
        // SAFETY: what the engine gives the title.
        SHOWN
            .lock()
            .unwrap()
            .push((unsafe { (*of).0[0] }, seen != 0));
    }

    extern "system" fn handle_of(entity: u64, to: *mut trainer::ScriptHandle, _: u32) {
        // SAFETY: as above.
        unsafe { *to = trainer::ScriptHandle([entity, 0]) };
    }

    #[test]
    fn it_is_hidden_when_it_is_made_and_shown_once() {
        let mut t = title();
        t.table.fn_entity_set_visible = show as *const () as u64 - BASE;
        t.table.fn_get_script_handle_for_entity = handle_of as *const () as u64 - BASE;
        let car = t.make(Kind::Vehicle, [100.0, 100.0, 20.0]);
        let seen = || std::mem::take(&mut *SHOWN.lock().unwrap());
        seen();
        made_unpainted(BASE, &t.table, car);
        step_fresh(BASE, &t.table);
        assert_eq!(seen(), [(car, false)]);
        assert!(is_unpainted(car));
        // No colour can be put on it: the title has not given it the part; then it has no list of its colours yet, and
        // nothing is asked of the engine, which would keep another vehicle's.
        extern "system" fn a_part(_: u32) -> u64 {
            0x5_0000
        }
        let model = read_ped_model_hash64(car).unwrap_or(0);
        for part in [0, a_part as *const () as u64 - BASE] {
            t.table.fn_get_veh_mod_comp = part;
            (0..20).for_each(|_| paint_fresh(BASE, &t.table, car, [200, 0, 0]));
            assert!(is_unpainted(car));
            let kept = VEH_PAINT_ITEM_CACHE
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            assert!(
                kept.as_ref().is_none_or(|k| !k.contains_key(&(model, 0))),
                "part {part:#x}"
            );
        }
        t.table.fn_get_veh_mod_comp = 0;
        has_its_paint(car);
        (0..3).for_each(|_| step_fresh(BASE, &t.table));
        assert_eq!(seen(), [(car, true)]);
        assert!(!is_unpainted(car) && fresh_cars().iter().all(|c| c.veh != car));
        // Another vehicle where that one was: left alone.
        made_unpainted(BASE, &t.table, car);
        fresh_cars().iter_mut().for_each(|c| c.number += 1);
        seen();
        step_fresh(BASE, &t.table);
        assert!(seen().is_empty() && fresh_cars().is_empty());
    }
}
