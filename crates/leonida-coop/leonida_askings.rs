// What the title was asked for and has not made yet: included into `hook.rs`. Written for Leonida.
//
// The title makes what it is asked for when it can, in the order it was asked, where it was asked for. The engine asked again
// after 180 updates, and forgot that it had asked before. So once the title had no place left (`leonida_places.rs`) the same
// parked cars waited in its queue over and over; when there was a place again a car was made that the host had no more, or a
// second one of one that was there, which then went before the player's eyes for the new one; and cars came in the player's
// own streets after the session was over, and went again.
//
// The title asks for each, before it makes it, whether it is still wanted (`0x3b4b844`), and drops it if not. Here it is told.
// One of the host's vehicles is asked for once, and not again while the title has that asking; it is not wanted any more when
// the host names the vehicle no more, or when the session is over. One that is made all the same is taken away again.

/// One asking: for whom, and which it is of all there were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asking {
    key: u64,
    n: u64,
    /// The update at which it was asked.
    tick: u64,
    /// And when.
    ms: u64,
}

static ASKINGS: Mutex<Vec<Asking>> = Mutex::new(Vec::new());
static ASKINGS_MADE: AtomicU64 = AtomicU64::new(0);
/// After so many updates it is taken for lost, and asked for anew.
const ASKING_LASTS: u64 = 1_800;
/// And after so long it has no place kept for it: a title that empties its queue as it loads may not say so.
const ASKING_COUNTS_MS: u64 = 60_000;

fn askings() -> std::sync::MutexGuard<'static, Vec<Asking>> {
    ASKINGS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_ASKED_ONCE=0`: asked for again after three seconds, and made whatever became of it, as before.
fn is_asked_for_once() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_ASKED_ONCE")
}

/// Whether the title still has the asking for `key`: it is not asked again.
fn is_asked_for(key: u64, tick: u64) -> bool {
    is_asked_for_once() && askings().iter().any(|one| one.key == key && tick.saturating_sub(one.tick) < ASKING_LASTS)
}

/// How many the title was asked for, and has neither made nor dropped: those there is a place kept for.
fn askings_open() -> usize {
    askings_open_at(hook_monotonic_ms())
}

fn askings_open_at(now_ms: u64) -> usize {
    askings().iter().filter(|one| now_ms.saturating_sub(one.ms) < ASKING_COUNTS_MS).count()
}

/// The title is asked for the vehicle of `key` now: what it is to give back with it.
fn asks_for(key: u64, tick: u64) -> [u64; 2] {
    let n = ASKINGS_MADE.fetch_add(1, Ordering::Relaxed) + 1;
    let mut all = askings();
    all.retain(|one| one.key != key);
    all.push(Asking { key, n, tick, ms: hook_monotonic_ms() });
    [key, n]
}

/// It is not wanted any more: the host names it no more, or the title did not take the asking.
fn asks_no_more_for(key: u64) {
    askings().retain(|one| one.key != key);
}

/// Whether the title made `veh` for one of the host's that is here by another already: that one stays, and this one goes.
fn is_there_already(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, veh: u64) -> bool {
    is_asked_for_once()
        && slot.ent_ptr > 0x10000
        && slot.ent_ptr != veh
        && trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, slot.ent_ptr)
}

/// None is, for the session is over.
fn asks_for_nothing() {
    askings().clear();
}

/// The asking is answered: whether it was still wanted.
fn is_answered([key, n]: [u64; 2]) -> bool {
    let mut all = askings();
    let before = all.len();
    all.retain(|one| (one.key, one.n) != (key, n));
    all.len() < before
}

/// What the title gives back with an answer, if it is what it was given.
fn given_back(state: *const u64) -> Option<[u64; 2]> {
    let at = state as usize;
    // SAFETY: the title's copy of the two words it was given ([`copy_asking`]).
    (0x10000..0x0000_7FFF_FFFF_FFFF).contains(&at).then(|| unsafe { state.cast::<[u64; 2]>().read_unaligned() })
}

/// The title keeps what it is given: its room for it is 128 bytes and more.
extern "system" fn copy_asking(to: *mut u64, from: *const u64) {
    if let Some(asking) = given_back(from)
        && to as usize > 0x10000
    {
        // SAFETY: as above.
        unsafe { to.cast::<[u64; 2]>().write_unaligned(asking) };
    }
}

/// The title made it. One that is not wanted any more is none of the session's cars: it goes, after the session too.
extern "system" fn asking_is_made(state: *const u64, id: u64, veh: u64) {
    let Some(asking) = given_back(state) else { return };
    if is_answered(asking) {
        coop_on_veh_spawned(state, id, veh);
    } else if leonida_points_somewhere(veh) {
        leonida_note_made(veh);
        crate::coop::queue_pending_despawns(vec![veh]);
    }
}

/// The title dropped it.
extern "system" fn asking_is_dropped(state: *const u64, a: u64, b: u64) {
    // (Of one that was not wanted there is nothing to undo: whoever asked for the same since goes on waiting.)
    if given_back(state).is_some_and(is_answered) {
        coop_on_veh_failed(state, a, b);
    }
}

/// The title asks before it makes it, at each update while it waits. (It may be on any of its threads: if the session is
/// just at it, it is wanted for this time.)
extern "system" fn asking_is_wanted(state: *const u64, _id: u64) -> u8 {
    let Some([key, n]) = given_back(state) else { return 0 };
    ASKINGS.try_lock().map_or(1, |all| u8::from(all.iter().any(|one| (one.key, one.n) == (key, n))))
}

/// Whom the title calls when it made it, when it dropped it, and to ask whether it is wanted. `asking` has to be there until
/// it was asked.
fn asking_calls(asking: &[u64; 2]) -> [TitleCallback; 3] {
    let of = |call: *const ()| {
        AlignedZero32([asking.as_ptr() as u64, call as u64, copy_asking as *const () as u64, coop_noop_cb as *const () as u64])
    };
    [of(asking_is_made as *const ()), of(asking_is_dropped as *const ()), of(asking_is_wanted as *const ())]
}

#[cfg(test)]
mod leonida_askings_tests {
    use super::fake_title::{self, BASE, title};
    use super::*;

    const HERE: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    fn street(t: &mut fake_title::Title) {
        t.makes_vehicles();
        t.has_places(150, 150);
        COOP_SPAWNED_VEHS.lock().unwrap().clear();
        COOP_VEH_INFLIGHT_MAP.lock().unwrap().clear();
        asks_for_nothing();
        let _ = crate::coop::drain_pending_despawns();
    }

    fn asks(t: &fake_title::Title, net_id: u32, tick: u64) -> bool {
        let at = [HERE[0] + 10.0 * net_id as f32, HERE[1], HERE[2]];
        request_coop_peer_vehicle_spawn(BASE, &t.table, coop_world_sync_spawn_key(net_id), 77, at, 0.0, 0.0, 0.0, tick)
    }

    /// Which of the host's were made since this was asked last.
    fn made() -> Vec<u32> {
        fake_title::finishes_vehicles();
        COOP_SPAWNED_VEHS.lock().unwrap().drain(..).map(|(key, _)| coop_spawn_key_id32(key)).collect()
    }

    /// The title has no place for a minute, and the engine wants three cars all that time; the host has one of them no more.
    /// Each waits in the title's queue once, and when there are places again each of the other two is made once.
    #[test]
    fn a_car_waits_once_and_is_made_once_if_the_host_still_has_it() {
        for once in [true, false] {
            let mut t = title();
            street(&mut t);
            SAY_NO.with_borrow_mut(|no| *no = if once { vec![] } else { vec!["LEONIDA_ONLINE_ASKED_ONCE"] });
            fake_title::set_places(0, 0, 10);
            for tick in (0..1_500).step_by(6) {
                (1..=3).for_each(|car| _ = asks(&t, car, tick));
                // (As the engine does with one it has waited for three seconds for.)
                COOP_VEH_INFLIGHT_MAP.lock().unwrap().retain(|one| tick - one.2 < 180);
                assert_eq!(made(), []);
            }
            let waited = fake_title::vehicles_asked_for();
            asks_no_more_for(coop_world_sync_spawn_key(2));
            fake_title::set_places(0, 0, 150);
            let made = made();
            SAY_NO.with_borrow_mut(Vec::clear);
            if once {
                assert_eq!((waited, made), (3, vec![1, 3]));
            } else {
                assert!(waited >= 24 && made.len() == waited, "before: {waited} waited, {made:?} were made");
            }
        }
    }

    /// One the title never answered for keeps no place for good: it is counted for a minute.
    #[test]
    fn an_asking_that_is_never_answered_keeps_no_place_for_good() {
        let _t = title();
        asks_for_nothing();
        let asked = hook_monotonic_ms();
        (1..=60).for_each(|car| _ = asks_for(coop_world_sync_spawn_key(car), 1));
        assert_eq!([askings_open(), askings_open_at(asked + ASKING_COUNTS_MS + 5_000)], [60, 0]);
        asks_for_nothing();
    }

    /// The session ends while some wait: none is made after it. One the title was just making goes again, and a car that was
    /// asked for anew is not given up for the old asking's sake.
    #[test]
    fn what_is_not_wanted_any_more_is_dropped_or_taken_away() {
        let mut t = title();
        street(&mut t);
        fake_title::set_places(0, 0, 10);
        assert!(asks(&t, 1, 1) && asks(&t, 2, 1) && !asks(&t, 2, 200), "asked for once");
        let _ = drain_and_clear_coop_veh_pins(BASE, &t.table);
        fake_title::set_places(0, 0, 150);
        assert_eq!((made(), fake_title::vehicles_asked_for()), (vec![], 0));
        // Made all the same, for it was too late to say no.
        let old = asks_for(coop_world_sync_spawn_key(5), 1);
        let new = asks_for(coop_world_sync_spawn_key(5), 5_000);
        let veh = t.make(fake_title::Kind::Vehicle, HERE);
        asking_is_made(old.as_ptr(), 0, veh);
        assert!(COOP_SPAWNED_VEHS.lock().unwrap().is_empty() && crate::coop::drain_pending_despawns() == [veh]);
        asking_is_dropped(old.as_ptr(), 0, 0);
        assert_eq!((asking_is_wanted(old.as_ptr(), 0), asking_is_wanted(new.as_ptr(), 0)), (0, 1));
        asking_is_made(new.as_ptr(), 0, veh);
        assert_eq!(COOP_SPAWNED_VEHS.lock().unwrap().drain(..).map(|one| one.1).collect::<Vec<_>>(), [veh]);
        assert_eq!(askings_open(), 0);
        // One that came for a car that is there goes, and not the one that is there.
        let there = CoopWorldSyncSlot { ent_ptr: veh, ..leonida_streets_tests::slot(5, HERE) };
        let another = t.make(fake_title::Kind::Vehicle, HERE);
        let already = |slot: &CoopWorldSyncSlot, veh| is_there_already(BASE, &t.table, slot, veh);
        assert_eq!([already(&there, another), already(&there, veh)], [true, false]);
        fake_title::remove(veh);
        assert!(!already(&there, another), "that one is gone");
        // One that is lost is asked for anew after a while.
        fake_title::set_places(0, 0, 10);
        assert!(asks(&t, 7, 10_000) && !asks(&t, 7, 11_799) && asks(&t, 7, 11_800));
        asks_for_nothing();
    }
}
