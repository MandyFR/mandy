// Who gets out of the host's cars: included into `hook.rs`. Written for Leonida.
//
// A driver of the host's who got out - to run from a shot, or because somebody pulled them out - was gone from their seat at
// a guest's at once, and a second later somebody who looks like them was made beside the car. And one whom a guest pulled out
// themselves went up in smoke as the guest sat down.
//
// The host does tell of them: as somebody on foot, with a number of their own, as soon as they stand. So who loses their seat
// for that near the player gets out here ([`lets_out`]), by the title's own way where the car stands, and is the one the host
// then tells of ([`one_who_got_out`]): the same looks, a few metres away, a moment later. Whom it does not tell of within
// [`TOLD_WITHIN_MS`] goes, as all of them did.

/// One of them.
#[derive(Clone, Copy, Debug)]
struct GotOut {
    ped: u64,
    /// The title's number of them.
    number: u32,
    model: u64,
    since_ms: u64,
    /// They stand for somebody of the host's on foot by now.
    is_told_of: bool,
}

static GOT_OUT: Mutex<Vec<GotOut>> = Mutex::new(Vec::new());
/// Farther than this from the player nobody sees who gets out.
const GETS_OUT_WITHIN_M: f32 = 80.0;
const GOT_OUT_MOST: usize = 24;
/// The host tells of somebody new on foot within a second, as a rule.
const TOLD_WITHIN_MS: u64 = 4_000;
/// Who got out here and whom the host tells of are no farther apart: they run.
const SAME_ONE_WITHIN_M: f32 = 15.0;

fn got_out() -> std::sync::MutexGuard<'static, Vec<GotOut>> {
    GOT_OUT.lock().unwrap_or_else(|e| e.into_inner())
}

/// All who are not told of yet, to be taken away with the session.
fn take_who_got_out() -> Vec<u64> {
    got_out().drain(..).filter(|one| !one.is_told_of).map(|one| one.ped).collect()
}

/// Somebody in one of the host's cars here has no seat there any more, for they got out at the host's, or were pulled out
/// here: they get out, and are nobody's driver. False: they are to be taken away, for they are dead, or nobody sees it.
fn lets_out(base: u64, rvas: &RvaTable, ped: u64, player: [f32; 3], now_ms: u64) -> bool {
    let number = entity_number(rvas, ped);
    let there = still_stands(base, rvas, ped, number) && !is_ped_dead_safe(base, rvas, ped) && !is_going(ped) && is_at_rest(base, rvas, ped);
    let is_near = || trainer::read_entity_basis_and_pos(ped, rvas).is_some_and(|(_, _, _, at)| near(at, player, GETS_OUT_WITHIN_M));
    let model = read_entity_model_hash64(ped);
    if !there || model == 0 || !is_near() || got_out().len() >= GOT_OUT_MOST || !crate::coop::leonida_named_by_the_host() {
        return false;
    }
    drivers_here().retain(|d| d.2 != ped);
    passengers().retain(|p| p.3 != ped);
    COOP_WS_DRIVER_HP.lock().unwrap_or_else(|e| e.into_inner()).retain(|d| d.1 != ped);
    call_damage_proof(base, rvas, ped, false);
    if let Some(veh) = read_ped_vehicle_ptr(base, rvas, ped) {
        let_through_doors(base, rvas, ped);
        // (Out of one that drives nobody steps.)
        if !try_task_leave_vehicle_natural(base, rvas, ped, veh) {
            detach_ped_from_vehicle(base, rvas, ped);
        }
    }
    let mut all = got_out();
    all.retain(|one| one.ped != ped);
    all.push(GotOut { ped, number, model, since_ms: now_ms, is_told_of: false });
    true
}

/// The same for who drove the host's car `veh` here, that a player has now.
fn hands_over_who_drove(base: u64, rvas: &RvaTable, veh: u64, player: [f32; 3], now_ms: u64) -> bool {
    let driver = drivers_here().iter().find(|d| d.1 == veh).map(|d| d.2);
    driver.is_some_and(|ped| lets_out(base, rvas, ped, player, now_ms))
}

fn is_waiting_to_be_told_of(ped: u64) -> bool {
    got_out().iter().any(|one| one.ped == ped)
}

/// The host tells of somebody on foot, of `model` and at `at`, whom nobody stands for here yet: one who got out of a car here
/// a moment ago, if one is that. They stand for them from now on.
fn one_who_got_out(base: u64, rvas: &RvaTable, model: u64, at: [f32; 3]) -> Option<u64> {
    let mut all = got_out();
    let away = |one: &GotOut| {
        let is = still_stands(base, rvas, one.ped, one.number).then(|| trainer::read_entity_basis_and_pos(one.ped, rvas)).flatten()?;
        Some(dist3m(is.3, at)).filter(|m| *m <= SAME_ONE_WITHIN_M)
    };
    let may = all.iter_mut().filter(|one| !one.is_told_of && one.model == model);
    let (_, one) = may.filter_map(|one| Some((away(one)?, one))).min_by(|a, b| a.0.total_cmp(&b.0))?;
    one.is_told_of = true;
    Some(one.ped)
}

/// Once an update: who took too long at the door is put out of it, and who is out and told of is somebody of the street like
/// any other. Whom the host did not tell of, to be taken away.
fn step_who_got_out(base: u64, rvas: &RvaTable, now_ms: u64) -> Vec<u64> {
    let mut gone = Vec::new();
    let mut all = std::mem::take(&mut *got_out());
    all.retain(|one| {
        if !still_stands(base, rvas, one.ped, one.number) {
            return false;
        }
        let (sits, passed) = (read_ped_vehicle_ptr(base, rvas, one.ped).is_some(), now_ms.saturating_sub(one.since_ms));
        if sits && passed >= LEAVES_MS {
            detach_ped_from_vehicle(base, rvas, one.ped);
        }
        if one.is_told_of && !sits {
            if !is_ped_dead_safe(base, rvas, one.ped) {
                lockdown_coop_proxy_ped_ai(base, rvas, one.ped);
            }
            return false;
        }
        if !one.is_told_of && passed >= TOLD_WITHIN_MS {
            gone.push(one.ped);
            return false;
        }
        true
    });
    got_out().extend(all);
    gone
}

#[cfg(test)]
mod leonida_riders_out_tests {
    use super::fake_title::{self, BASE, Did, Kind};
    use super::leonida_drivers_tests::{HERE, Street};
    use super::*;
    use crate::coop::{Rider, leonida_named_for_tests as named, leonida_riders_for_tests as say};

    struct Named(Street);

    impl Named {
        fn new() -> Self {
            let s = Street::new();
            take_who_got_out();
            crate::coop::leonida_the_hosts_streets_for_tests(true);
            named(&[1], &[]);
            Self(s)
        }
    }

    impl Drop for Named {
        fn drop(&mut self) {
            take_who_got_out();
            crate::coop::leonida_forget_named_for_tests();
            crate::coop::leonida_the_hosts_streets_for_tests(false);
        }
    }

    /// The host's driver runs from their car: the one here gets out of it and is the one the host tells of, a second later
    /// and some metres on. Nobody vanishes and nobody is made.
    #[test]
    fn who_gets_out_at_the_hosts_gets_out_here_and_is_the_same() {
        let mut n = Named::new();
        let s = &mut n.0;
        let car = s.car(40.0);
        say(1, vec![Rider { seat: 0, model: 0xE0, outfit: 0 }, Rider { seat: 1, model: 0xE1, outfit: 0 }]);
        s.updates(20);
        let [driver, beside] = [0, 1].map(|seat| s.sits(car, seat).unwrap());
        s.slots[0].veh_flags = 0;
        say(1, vec![]);
        let asked = s.asked.len();
        s.updates(1);
        assert_eq!([0, 1].map(|seat| s.sits(car, seat)), [None, None]);
        let did = s.t.did();
        assert!([driver, beside].iter().all(|ped| s.t.live(*ped) && did.contains(&Did::Out(*ped))), "{did:?}");
        assert!(drivers_here().is_empty() && passengers().is_empty());
        s.updates(25);
        let of = |model, x: f32| one_who_got_out(BASE, &s.t.table, model, [HERE[0] + x, HERE[1], HERE[2]]);
        assert_eq!([of(0xE7, 42.0), of(0xE0, 90.0)], [None, None], "somebody else, and one far off");
        assert_eq!((of(0xE0, 46.0), of(0xE0, 46.0)), (Some(driver), None));
        // Whom the host does not tell of goes after a while.
        s.updates(150);
        assert_eq!(([driver, beside].map(|ped| s.t.live(ped)), s.asked.len()), ([true, false], asked));
        assert!(got_out().is_empty());
    }

    /// The driver alone gets out, and whoever sat beside them sits there still, as at the host's.
    #[test]
    fn who_sat_beside_stays_when_the_driver_runs() {
        let mut n = Named::new();
        let s = &mut n.0;
        let car = s.car(40.0);
        let of = |seat| Rider { seat, model: 0xE0 + u64::from(seat), outfit: 0 };
        say(1, vec![of(0), of(1)]);
        s.updates(20);
        let [driver, beside] = [0, 1].map(|seat| s.sits(car, seat).unwrap());
        s.slots[0].veh_flags = 0;
        say(1, vec![of(1)]);
        s.updates(140);
        assert_eq!([0, 1].map(|seat| s.sits(car, seat)), [None, Some(beside)]);
        assert!(!s.t.live(driver), "of whom the host said nothing more");
    }

    /// One who died in the seat, one out of sight, and with a host whose streets these are not: as before.
    #[test]
    fn who_is_dead_or_far_off_is_taken_away_as_before() {
        let mut n = Named::new();
        let s = &mut n.0;
        let (near, far) = (s.car(40.0), s.car(300.0));
        s.updates(20);
        let who = [near, far].map(|car| s.sits(car, 0).unwrap());
        fake_title::set_health_to(who[0], 0.0);
        s.slots.iter_mut().for_each(|slot| slot.veh_flags = 0);
        s.updates(2);
        assert_eq!(who.map(|ped| s.t.live(ped)), [false, false]);
        let other = s.car(50.0);
        s.updates(20);
        let driver = s.sits(other, 0).unwrap();
        crate::coop::leonida_forget_named_for_tests();
        s.slots[2].veh_flags = 0;
        s.updates(2);
        assert!(!s.t.live(driver));
    }

    /// The player pulled the driver out, and drives off: the driver stays where they stand.
    #[test]
    fn whom_the_player_pulled_out_stands_there() {
        let mut n = Named::new();
        let s = &mut n.0;
        let car = s.car(4.0);
        s.updates(20);
        let driver = s.sits(car, 0).unwrap();
        fake_title::is_out(driver);
        assert!(hands_over_who_drove(BASE, &s.t.table, car, HERE, 1_000));
        s.slots.clear();
        s.updates(5);
        assert!(s.t.live(driver) && drivers_here().is_empty());
        assert!(!hands_over_who_drove(BASE, &s.t.table, car, HERE, 1_000), "nobody any more");
        let stands = s.t.make(Kind::Ped, HERE);
        assert!(!is_waiting_to_be_told_of(stands) && is_waiting_to_be_told_of(driver));
    }
}
