// Which models of characters the session has asked the title for are let go again: included into `hook.rs`. Written for
// Leonida.
//
// A model that is not there is asked for, and held until who has it is made (`COOP_PED_PINS`); so many at a time. Once a
// second those are let go that nobody waits for: of a player who left, of a passer-by off the host's list. Who sits in the
// host's cars is on no such list, and was taken for gone: their model was let go again at the latest a second after it was
// asked for, and their place in the queue with it, so that the title began anew. What the host said of who drives was then
// given up for somebody of the guest's own street (`leonida_drivers.rs`).
//
// Between the asking for a character, or a vehicle, and its delivery nothing is held here, for the title does that itself: it
// takes a request of its own for the model when it is asked (a vehicle's and a character's alike, in the same place of its
// two queues), refuses at once if it gets none, and lets it go when it is done with the asking, however that ends.

/// A model is waited for at most so long, in updates; then it is asked for again.
const PIN_LASTS: u64 = 240;
/// One who sits in a car is waited for as long as they were asked for this many updates ago.
const RIDER_IS_AWAITED: u64 = 8;

/// Who was asked for to sit in a car of the host's and is not made yet: the key, and the update of the last asking.
static RIDERS_AWAITED: Mutex<std::collections::BTreeMap<u64, u64>> = Mutex::new(std::collections::BTreeMap::new());

fn riders_awaited() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<u64, u64>> {
    RIDERS_AWAITED.lock().unwrap_or_else(|e| e.into_inner())
}

/// `players`: their keys. `there`: what the host's list has, vehicles and people, by their keys.
fn let_go_of_ped_models(base: u64, rvas: &RvaTable, tick: u64, players: &[u64], there: &[(bool, u64)]) {
    let mut riders = riders_awaited();
    riders.retain(|_, last| tick.saturating_sub(*last) <= RIDER_IS_AWAITED);
    let wanted = |key: u64| match coop_is_world_sync_spawn_key(key) {
        true => riders.contains_key(&key) || there.contains(&(false, key)),
        false => players.contains(&key),
    };
    let Ok(pins) = COOP_PED_PINS.try_lock().map(|pins| pins.iter().map(|pin| (pin.0, pin.3)).collect::<Vec<_>>()) else { return };
    for (key, since) in pins {
        let over = coop_is_world_sync_spawn_key(key) && tick.saturating_sub(since) >= PIN_LASTS;
        if over || !wanted(key) {
            release_coop_ped_pin_for_peer(base, rvas, key);
        }
        // (Gone altogether, not only its time over: what it waits for in the queue goes too.)
        if !wanted(key) {
            crate::creation::cancel(key);
        }
    }
}

#[cfg(test)]
mod leonida_model_pins_tests {
    use super::fake_title::{self, BASE, title};
    use super::*;

    const PLAYER: u64 = 7;
    const MODEL: u64 = 0xBEEF;

    fn asks(t: &fake_title::Title, me: u64, key: u64, model: u64, tick: u64) {
        assert_eq!(spawn_coop_peer_ped(BASE, &t.table, me, key, model, [5.0, 0.0, 1.0], 0.0, tick), 0);
    }

    fn empty() {
        crate::creation::clear();
        riders_awaited().clear();
        COOP_PED_PINS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        COOP_PEER_PED_WAIT_SINCE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Whoever leaves, or goes off the list, lets their model go; and with the session all of them go, whoever waits.
    #[test]
    fn nothing_is_held_for_who_is_gone_nor_once_the_session_is_over() {
        let mut t = title();
        empty();
        t.makes_characters();
        t.has_models_to_come();
        let me = t.player([0.0; 3]);
        let walker = coop_world_sync_spawn_key(300);
        asks(&t, me, PLAYER, MODEL, 1);
        asks(&t, me, walker, MODEL + 1, 1);
        assert_eq!(fake_title::models_held(), 2);
        let_go_of_ped_models(BASE, &t.table, 60, &[PLAYER], &[(false, walker)]);
        assert_eq!((fake_title::models_held(), fake_title::models_let_go()), (2, 0), "both are waited for");
        let_go_of_ped_models(BASE, &t.table, 120, &[PLAYER], &[(true, walker)]);
        assert_eq!(fake_title::models_held(), 1, "a car of that number is not the passer-by");
        let_go_of_ped_models(BASE, &t.table, 180, &[], &[]);
        assert_eq!(fake_title::models_held(), 0);
        // The session ends while some are on their way.
        for i in 0..5 {
            asks(&t, me, coop_world_sync_spawn_key(400 + i), MODEL + 10 + u64::from(i), 200);
        }
        assert_eq!(fake_title::models_held(), 5);
        drain_and_clear_coop_veh_pins(BASE, &t.table);
        assert_eq!((fake_title::models_held(), crate::creation::busy()), (0, false));
        empty();
    }
}
