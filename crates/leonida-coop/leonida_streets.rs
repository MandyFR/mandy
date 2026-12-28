// A guest's streets while they are the host's, included into `hook.rs`: one car in one place. Written for Leonida.
//
// A guest is shown the host's cars and passers-by, and their own game's have to go meanwhile. Three things left both
// there, side by side:
// - what the title puts back on the spot each time it is taken away (a parked car, somebody on a bench) was asked away
//   three times and then left in sight for a minute or more: now it is kept out of sight, with nothing to run into, for as
//   long as the streets are the host's ([`put_out_of_sight`]), and is as it was once they are the guest's again;
// - a car of the guest's own within 26 m was never taken away: now 8 m, and not even that where one of the host's is to
//   stand ([`own_car_goes`]);
// - a car a player gets out of was forgotten, and the host's traffic, which has it from then on, was given another at its
//   place: now it takes that very car ([`Left`]).

/// How near the player a car of their own streets is left alone, so that none goes from under their hand: those in reach.
/// (With `LEONIDA_ONLINE_PARKED=1` further, but not where one of the host's is to stand.)
const OWN_CAR_NEAR_M: f32 = 8.0;
const OWN_CAR_IN_REACH_M: f32 = 3.0;
/// Two cars whose middles are nearer than this are in one place: side by side in a car park they are 2.6 m apart.
const ONE_PLACE_M: f32 = 2.4;

/// How many more of the host's cars, and of its passers-by, stand here than it may name at once: those it has just stopped
/// naming go by their time, not because another came.
const ROOM_FOR_THE_LAST: usize = 6;
/// How old the host's last word of one may be for it to be made here. It speaks of each at least every 0.6 s.
const WORD_IS_FRESH: Duration = Duration::from_millis(1_500);

/// The line is cut: the host's things are not older for that, by so many ms (`leonida_cut.rs`).
fn hold_what_is_not_heard_of(slots: &mut [CoopWorldSyncSlot], by_ms: u64) {
    if by_ms > 0 {
        slots.iter_mut().for_each(|slot| slot.last_rx_instant += Duration::from_millis(by_ms));
    }
}

fn near(a: [f32; 3], b: [f32; 3], metres: f32) -> bool {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>() <= metres * metres
}

/// Whether a car of the guest's own streets goes: it is `dist` metres from them, and `wanted` are the places of the host's.
fn own_car_goes(dist: f32, at: [f32; 3], wanted: &[[f32; 3]]) -> bool {
    let near_m = match (crate::coop::effective_empty_world(), parked_cars_stay()) {
        (true, _) => 4.5,
        (false, true) => OWN_CAR_NEAR_M,
        (false, false) => OWN_CAR_IN_REACH_M,
    };
    dist >= near_m || dist >= OWN_CAR_IN_REACH_M && wanted.iter().any(|w| near(*w, at, ONE_PLACE_M))
}

// ---- Out of sight ----

/// Those of the guest's own streets kept out of sight, with the title's number of each.
static OUT_OF_SIGHT: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// Whether the title still has this very one, a vehicle or a character.
fn still_stands(base: u64, rvas: &RvaTable, entity: u64, number: u32) -> bool {
    [rvas.vehicle_pool, rvas.ped_pool].into_iter().any(|pool| trainer::is_entity_live_in_pool(base, rvas, pool, entity))
        && entity_number(rvas, entity) == number
}

/// Whether an entity has a body. One that is being made or taken away has none, or what leads nowhere: whoever moves it,
/// hits it or takes hold of it leaves it alone, for the title follows the body there without looking at it.
fn has_a_body(rvas: &RvaTable, entity: u64) -> bool {
    rvas.entity_ph_inst == 0
        || trainer::safe_read::<u64>((entity + rvas.entity_ph_inst) as usize).is_some_and(leonida_points_somewhere)
}

/// Whether what an entity has for a body leads nowhere: that of one the title is making or taking apart. None at all is no
/// hindrance to be put somewhere or out of sight, where the title looks for that itself; this it follows without a look.
fn its_body_leads_nowhere(rvas: &RvaTable, entity: u64) -> bool {
    let body = || trainer::safe_read::<u64>((entity + rvas.entity_ph_inst) as usize);
    rvas.entity_ph_inst != 0 && !body().is_some_and(|body| body == 0 || leonida_points_somewhere(body))
}

/// Whether the title can have a vehicle or a character out of sight and out of the way, or back, right now; if not it is
/// left as it is, and looked at again later. The one question before either, for whoever is hidden: they are nobody the
/// title is still making or already taking away, and no wagon it cannot follow. (No body at all is no hindrance here: these
/// calls look for that. What leads nowhere is.)
fn can_go_out_of_sight(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    if !is_at_rest(base, rvas, entity) {
        return false;
    }
    if its_body_leads_nowhere(rvas, entity) {
        return false;
    }
    if trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, entity) {
        let is = standing(base, rvas, entity, entity_number(rvas, entity));
        return !matches!(is, Standing::Going | Standing::Gone) && sight_can_change(base, rvas, entity);
    }
    trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, entity)
        && !is_ped_destroying_or_missing_ecs_comp(base, rvas, entity)
}

fn set_in_sight(base: u64, rvas: &RvaTable, entity: u64, seen: bool) {
    keep_what_was_asked(rvas, if seen { "seen again" } else { "out of sight" }, entity);
    let hold = if seen { rvas.fn_phys_unfreeze } else { rvas.fn_phys_freeze };
    if !seen {
        apply_entity_collision_native(base, rvas, entity, false);
    }
    if hold != 0 {
        // SAFETY: the title's own call, as the engine makes it for a partner it hides.
        let hold: extern "system" fn(u64) = unsafe { std::mem::transmute((base + hold) as usize) };
        hold(entity);
    }
    if seen {
        apply_entity_collision_native(base, rvas, entity, true);
    }
    apply_entity_visible_native(base, rvas, entity, seen);
}

/// One the title keeps, or puts back each time, stays there unseen and in nobody's way; who sits in it as well.
fn put_out_of_sight(base: u64, rvas: &RvaTable, entity: u64) {
    let mut all = vec![entity];
    if trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, entity) {
        all.extend((0..4).filter_map(|seat| read_veh_seat_ped_safe(base, rvas, entity, seat)));
    }
    let me = read_local_ped(base, rvas).unwrap_or(0);
    if all.contains(&me) {
        return;
    }
    for one in all {
        // (The title has something unseen by a script's handle: with none left, it stays as it is.)
        if !can_go_out_of_sight(base, rvas, one) || get_entity_script_handle(base, rvas, one).is_none() {
            continue;
        }
        let known = (one, entity_number(rvas, one));
        let mut hidden = OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner());
        if hidden.contains(&known) {
            continue;
        }
        hidden.push(known);
        drop(hidden);
        set_in_sight(base, rvas, one, false);
    }
}

/// Those out of sight that are still there. One the player got into all the same is shown again.
fn out_of_sight(base: u64, rvas: &RvaTable, local_veh: u64) -> Vec<u64> {
    let mut hidden = OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner());
    let entered = hidden.iter().any(|h| h.0 == local_veh);
    hidden.retain(|h| h.0 != local_veh && still_stands(base, rvas, h.0, h.1));
    let there = hidden.iter().map(|h| h.0).collect();
    drop(hidden);
    if entered {
        set_in_sight(base, rvas, local_veh, true);
    }
    there
}

/// The streets are the guest's own again, or the session is over: what was out of sight is as it was.
fn show_own_streets(base: u64, rvas: &RvaTable) {
    SHARED_SINCE_MS.store(0, Ordering::Relaxed);
    *OWN_REACH.lock().unwrap_or_else(|e| e.into_inner()) = None;
    show_own_trains(base, rvas);
    cars_park_again(base, rvas);
    forget_the_named();
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).clear();
    show_what_was_hidden(base, rvas);
}

/// Those that cannot be shown right now are at an update after this (`leonida_rails.rs`).
fn show_what_was_hidden(base: u64, rvas: &RvaTable) {
    let mut hidden = std::mem::take(&mut *OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()));
    hidden.retain(|h| still_stands(base, rvas, h.0, h.1));
    let (now, later): (Vec<_>, Vec<_>) = hidden.into_iter().partition(|h| can_go_out_of_sight(base, rvas, h.0));
    now.iter().for_each(|h| set_in_sight(base, rvas, h.0, true));
    stays_unseen(!later.is_empty());
    OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).extend(later);
}

// ---- The cars that are left ----

/// A car a player got out of, which the host's traffic is about to have: the guest's, taken from that traffic, or the one
/// the title made here for the host. It waits for the host's word of it, and is then that car.
#[derive(Clone, Copy, Debug)]
struct Left {
    veh: u64,
    number: u32,
    /// The host's number of it in their traffic; 0 while it is not known: then the model and the place say.
    net_id: u32,
    until: Instant,
}

static LEFT: Mutex<Vec<Left>> = Mutex::new(Vec::new());
/// How long the host's word is waited for, and how far from where it was left the host may say it is.
const LEFT_FOR: Duration = Duration::from_secs(10);
const LEFT_NEAR_M: f32 = 6.0;
/// How near a car the player just got out of nothing moves it.
const LET_ALONE_M: f32 = 6.0;

fn note_left(rvas: &RvaTable, veh: u64, net_id: u32) {
    let one = Left { veh, number: entity_number(rvas, veh), net_id, until: Instant::now() + LEFT_FOR };
    let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    left.retain(|l| l.veh != veh && (net_id == 0 || l.net_id != net_id));
    left.push(one);
}

/// The host got into another car than the one that stands here for theirs: it is not taken away at once, their traffic
/// has it in a moment. False: there is no title here, or nothing of the host's traffic comes.
pub(crate) fn leonida_host_left_car(veh: u64) -> bool {
    let Some((_, rvas)) = leonida_attached().filter(|_| crate::coop::leonida_streets_are_the_hosts()) else { return false };
    note_left(&rvas, veh, 0);
    true
}

/// What there is for one of the host's cars that has to stand here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ForIt {
    /// The very car, left by a player.
    This(u64),
    /// It is there, and the player only just got out of it; or another car is in its place.
    NotYet,
    /// Nothing: one is to be made.
    Nothing,
}

/// `at`: where the host says it is; `last`: the vehicle the player was in last; `around`: the cars here that stand for
/// none of the host's.
fn for_the_hosts_car(
    base: u64,
    rvas: &RvaTable,
    (net_id, model, at): (u32, u64, [f32; 3]),
    (player, last): ([f32; 3], u64),
    around: &[(u64, [f32; 3])],
) -> ForIt {
    let place = |veh: u64| trainer::read_entity_basis_and_pos(veh, rvas).map(|(_, _, _, p)| p);
    let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    left.retain(|l| still_stands(base, rvas, l.veh, l.number));
    let its = |l: &&Left| {
        read_entity_model_hash64(l.veh) == model
            && if l.net_id != 0 { l.net_id == net_id } else { place(l.veh).is_some_and(|p| near(p, at, LEFT_NEAR_M)) }
    };
    if let Some(l) = left.iter().find(its).copied() {
        let me = read_local_ped(base, rvas).unwrap_or(0);
        let mine = me > 0x10000 && read_ped_vehicle_ptr(base, rvas, me) == Some(l.veh);
        if mine || l.veh == last && place(l.veh).is_some_and(|p| near(p, player, LET_ALONE_M)) {
            return ForIt::NotYet;
        }
        left.retain(|o| o.veh != l.veh);
        return ForIt::This(l.veh);
    }
    if around.iter().any(|(_, p)| near(*p, at, ONE_PLACE_M)) { ForIt::NotYet } else { ForIt::Nothing }
}

/// Those left that wait still. `last`, the vehicle the player was in last, waits for as long as it is.
fn left_cars(base: u64, rvas: &RvaTable, last: u64) -> Vec<u64> {
    let now = Instant::now();
    let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    left.iter_mut().filter(|l| l.veh == last).for_each(|l| l.until = now + LEFT_FOR);
    left.iter().map(|l| l.veh).collect()
}

/// Those the host said nothing of in time. What stood for the host's own car is to be taken away; one the guest left is a
/// car of their own streets from then on.
fn left_too_long(base: u64, rvas: &RvaTable, local_veh: u64) -> Vec<u64> {
    let now = Instant::now();
    let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    let mut gone = Vec::new();
    left.retain(|l| {
        let stays = now < l.until;
        if !stays && l.net_id == 0 && l.veh != local_veh && still_stands(base, rvas, l.veh, l.number) {
            gone.push(l.veh);
        }
        stays
    });
    gone
}

/// `veh`, left by a player, is from now on this one of the host's traffic.
fn becomes_traffic(base: u64, rvas: &RvaTable, slot: &mut CoopWorldSyncSlot, veh: u64, tick: u64) {
    if let Ok(mut adopted) = COOP_ADOPTED_VEHS.try_lock() {
        adopted.retain(|v| *v != veh);
    }
    if let Ok(mut proof) = COOP_PEER_VEH_FF_PROOF.try_lock() {
        proof.retain(|p| p.1 != veh);
    }
    no_longer_theirs(base, rvas, veh);
    let _ = call_damage_proof(base, rvas, veh, false);
    if made_here(rvas, veh) {
        let _ = set_vehicle_pop_type_safe(base, rvas, veh, VEH_POP_TYPE_PERMANENT);
    }
    ensure_coop_vehicle_visible_and_lod0_ex(base, rvas, veh, false, true);
    (slot.ent_ptr, slot.spawned_at_tick, slot.applied_veh_flags) = (veh, tick, 0);
    slot.applied_dmg = crate::coop::VehDamageSnapshot::default();
    slot.repair_latched = false;
}

/// The cars here, up to `metres` from `center`, that stand for none of the host's: this game's own, the players'. Not
/// those out of sight.
fn cars_of_others(base: u64, rvas: &RvaTable, center: [f32; 3], metres: f32, traffic: &[u64]) -> Vec<(u64, [f32; 3])> {
    let mut not = traffic.to_vec();
    not.extend(OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|h| h.0));
    trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, center, metres, &not, 128)
        .into_iter()
        .filter_map(|(_, veh)| Some((veh, trainer::read_entity_basis_and_pos(veh, rvas)?.3)))
        .collect()
}

/// Whether nobody is in this car but the driver made here for the host's traffic, and passengers made with them: a player who
/// takes it on the host's side has it here too, with those gone.
fn only_traffics_driver_in(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    let driver = COOP_WS_DRIVER_PEDS.try_lock().ok().and_then(|d| d.iter().find(|d| d.1 == veh).map(|d| d.2));
    let theirs = |d: u64| {
        let sits = |seat| read_veh_seat_ped_safe(base, rvas, veh, seat);
        (0..read_veh_max_seats(base, rvas, veh)).filter_map(sits).all(|ped| ped == d || is_a_passenger(ped))
    };
    driver.is_some_and(|d| d > 0x10000 && theirs(d))
}

#[cfg(test)]
mod leonida_streets_tests {
    use super::fake_title::{self, BASE, Did, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const CAR: u64 = 0xCA2;

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    /// What one has for a body that the title takes apart: it leads nowhere, for a moment.
    const NOWHERE: [u64; 3] = [0x20, 0x6666_0000_0000, u64::MAX - 7];

    #[test]
    fn what_has_a_body_that_leads_nowhere_is_not_set_going() {
        let t = title();
        t.player(HERE);
        for kind in [Kind::Ped, Kind::Vehicle] {
            let one = t.make(kind, at(20.0));
            for nowhere in NOWHERE {
                fake_title::set_instance(one, nowhere);
                set_entity_velocity_native(BASE, &t.table, one, [5.0, 0.0, 0.0]);
            }
        }
    }

    /// One without any body is put where it is to be, as before.
    #[test]
    fn what_has_a_body_that_leads_nowhere_is_put_nowhere_else() {
        let t = title();
        t.player(HERE);
        for (kind, pool) in [(Kind::Ped, t.table.ped_pool), (Kind::Vehicle, t.table.vehicle_pool)] {
            let one = t.make(kind, at(20.0));
            let put = || move_coop_entity_smooth_3d(BASE, &t.table, one, pool, at(22.0), 0.0, 0.0, 0.0, [1.0, 0.0, 0.0], 0.05);
            for nowhere in NOWHERE {
                fake_title::set_instance(one, nowhere);
                assert!(!put() && !teleport_entity_native(BASE, &t.table, one, at(22.0), None, true));
            }
            assert_eq!((fake_title::place(one), t.did()), (at(20.0), vec![]));
            fake_title::set_instance(one, 0);
            assert!(put() && fake_title::place(one) != at(20.0), "{kind:?}");
            t.did();
        }
    }

    pub(super) fn slot(net_id: u32, target_pos: [f32; 3]) -> CoopWorldSyncSlot {
        CoopWorldSyncSlot {
            net_id,
            is_veh: true,
            model_hash: CAR,
            is_mission: false,
            ent_ptr: 0,
            prev_pos: target_pos,
            target_pos,
            last_vel: [0.0; 3],
            last_disp_speed: 0.0,
            last_hdg: 0.0,
            last_rx_instant: Instant::now(),
            last_spawn_try_tick: 0,
            spawned_at_tick: 0,
            last_hp: 0.0,
            last_veh_hp: 0.0,
            last_weapon_hash: 0,
            last_dead: false,
            outfit_hash: 0,
            applied_outfit_hash: 0,
            veh_flags: 0,
            applied_veh_flags: 0,
            dead_at: None,
            pending_dead: false,
            applied_dmg: crate::coop::VehDamageSnapshot::default(),
            repair_latched: false,
        }
    }

    /// The line is cut for fifteen seconds: a person, and a car, that were heard of half a second before are kept.
    #[test]
    fn what_is_not_heard_of_while_the_line_is_cut_is_no_older() {
        let heard = Instant::now();
        let mut slots = vec![slot(1, at(100.0)), slot(2, at(100.0))];
        slots.iter_mut().for_each(|s| s.last_rx_instant = heard);
        let kept = |slots: &[CoopWorldSyncSlot], after_ms: u64| {
            let age = |s: &CoopWorldSyncSlot| (heard + Duration::from_millis(after_ms)).saturating_duration_since(s.last_rx_instant);
            slots.iter().filter(|s| should_keep_world_sync_veh_slot(age(s).as_secs_f32(), 100.0)).count()
        };
        assert_eq!((kept(&slots, 2_000), kept(&slots, 15_500)), (2, 0), "without that");
        // (From one second on, at every picture.)
        (0..435).for_each(|_| hold_what_is_not_heard_of(&mut slots, 33));
        assert_eq!(kept(&slots, 15_500), 2);
        assert_eq!(kept(&slots, 18_500), 0, "and then their time goes on");
    }

    /// What the title says a car is, where the engine reads it.
    fn set_model(car: u64, model: u64) {
        fake_title::set_model(car, model);
    }

    /// A guest's world, whose streets have just become the host's.
    fn guest() -> (fake_title::Title, u64) {
        let t = title();
        ASKED.lock().unwrap().clear();
        OUT_OF_SIGHT.lock().unwrap().clear();
        LEFT.lock().unwrap().clear();
        COOP_WORLD_SYNC_ENTS.lock().unwrap().clear();
        COOP_WS_DRIVER_PEDS.lock().unwrap().clear();
        let me = t.player(HERE);
        (t, me)
    }

    fn look(t: &fake_title::Title, me: u64, last: u64, tick: u64) {
        take_own_streets_away(BASE, &t.table, tick, me, 0, last, HERE, &[me], 0);
    }

    /// The parked car the title puts back each time it is taken away, for two minutes: the guest saw it beside the host's
    /// for most of them.
    #[test]
    fn a_car_the_title_puts_back_each_time_is_out_of_sight() {
        let (t, me) = guest();
        let mut car = t.make(Kind::Vehicle, at(20.0));
        let (mut away, mut seen) = (0, 0);
        for tick in (0..7_200).step_by(8) {
            look(&t, me, 0, tick);
            let did = t.did();
            away += did.iter().filter(|d| matches!(d, Did::Deleted(_))).count();
            if !t.live(car) {
                car = t.make(Kind::Vehicle, at(20.0));
            }
            let hidden = OUT_OF_SIGHT.lock().unwrap().iter().any(|h| *h == (car, entity_number(&t.table, car)));
            assert_eq!(hidden, seen_frozen(&did, car) || hidden, "said to be out of sight, and is");
            seen += usize::from(!hidden);
        }
        assert_eq!(away, 3, "the title is not asked again and again");
        assert!(seen <= 4, "beside the host's at {seen} looks of 900");
        // The streets are the guest's own again: it is there as before.
        show_own_streets(BASE, &t.table);
        assert_eq!(t.did(), [Did::Freed(car)]);
        assert!(OUT_OF_SIGHT.lock().unwrap().is_empty() && ASKED.lock().unwrap().is_empty());
    }

    fn seen_frozen(did: &[Did], car: u64) -> bool {
        did.contains(&Did::Froze(car))
    }

    /// The title gives the address of a car it took away to another, down the street: that one was never asked for.
    #[test]
    fn another_car_at_the_address_of_one_let_be_goes_like_any_other() {
        let (t, me) = guest();
        let first = t.make(Kind::Vehicle, at(20.0));
        for tick in [0, 8, 16, 24] {
            look(&t, me, 0, tick);
            if !t.live(first) {
                assert_eq!(t.make(Kind::Vehicle, at(20.0)), first);
            }
        }
        fake_title::remove(first);
        t.did();
        assert_eq!(t.make(Kind::Vehicle, at(60.0)), first, "the same address");
        look(&t, me, 0, 32);
        assert_eq!(t.deleted(), [first]);
    }

    /// One the title is asked for and keeps: not in sight for the 20 s it may be asked again in.
    #[test]
    fn a_car_the_title_keeps_is_out_of_sight_with_who_sits_in_it() {
        let (t, me) = guest();
        let car = t.make(Kind::Vehicle, at(20.0));
        let driver = t.make(Kind::Ped, at(20.0));
        t.sit(driver, car, 0);
        t.keeps_all(true);
        look(&t, me, 0, 0);
        // (Taken away, its people get out first.)
        t.sit(driver, car, 0);
        t.did();
        (8..=64).step_by(8).for_each(|tick| look(&t, me, 0, tick));
        let did = t.did();
        assert!(seen_frozen(&did, car) && seen_frozen(&did, driver), "{did:?}");
        // The player gets into it all the same.
        out_of_sight(BASE, &t.table, car);
        assert_eq!(t.did(), [Did::Freed(car)]);
    }

    #[test]
    fn a_guests_own_cars_go_but_what_is_theirs_or_in_their_hand() {
        let (t, me) = guest();
        let [near_by, in_the_way, in_reach, far, last, theirs, a_missions] =
            [-5.0, 6.5, 2.0, 12.0, 14.0, 16.0, 18.0].map(|m| t.make(Kind::Vehicle, at(m)));
        fake_title::set_kind(theirs, 6);
        fake_title::set_kind(a_missions, 7);
        let mine = t.make(Kind::Vehicle, at(20.0));
        leonida_own_vehicle(mine);
        // The host has a car where one of them stands, and one where the guest could touch it.
        *COOP_WORLD_SYNC_ENTS.lock().unwrap() = vec![slot(1, at(6.0)), slot(2, at(2.5))];
        for tick in (0..240).step_by(8) {
            look(&t, me, last, tick);
        }
        leonida_own_vehicle(0);
        COOP_WORLD_SYNC_ENTS.lock().unwrap().clear();
        assert_eq!([near_by, in_the_way, in_reach, far].map(|c| t.live(c)), [false, false, true, false]);
        assert_eq!([last, theirs, a_missions, mine].map(|c| t.live(c)), [true; 4]);
    }

    /// A car of the host's streets the guest drove and left: the host names it again, and it is that very one.
    #[test]
    fn a_car_the_guest_left_is_the_hosts_again_and_not_a_second_one() {
        let (t, me) = guest();
        let car = t.make(Kind::Vehicle, at(3.0));
        note_made(&t.table, car);
        set_model(car, CAR);
        note_left(&t.table, car, 77);
        let ask = |player: [f32; 3], last| for_the_hosts_car(BASE, &t.table, (77, CAR, at(9.0)), (player, last), &[]);
        assert_eq!(ask(HERE, car), ForIt::NotYet, "they stand beside it");
        t.sit(me, car, 0);
        assert_eq!(ask(at(50.0), 0), ForIt::NotYet, "they are in it");
        assert_eq!(left_cars(BASE, &t.table, 0), [car], "and it is not taken away meanwhile");
        t.sit(me, t.make(Kind::Vehicle, at(50.0)), 0);
        assert_eq!(ask(at(50.0), 0), ForIt::This(car));
        assert_eq!(ask(at(50.0), 0), ForIt::Nothing, "once");
        let mut its = slot(77, at(9.0));
        becomes_traffic(BASE, &t.table, &mut its, car, 5);
        assert_eq!((its.ent_ptr, its.spawned_at_tick), (car, 5));
        // Another model by the same number: the title gave the number to another car.
        note_left(&t.table, car, 77);
        assert_eq!(for_the_hosts_car(BASE, &t.table, (77, 5, at(9.0)), (at(50.0), 0), &[]), ForIt::Nothing);
    }

    /// The host gets out of their car and into another: the first stays where it is, as part of their streets.
    #[test]
    fn the_hosts_car_stays_when_they_take_another() {
        let (t, me) = guest();
        let car = t.make(Kind::Vehicle, at(30.0));
        note_made(&t.table, car);
        set_model(car, CAR);
        note_left(&t.table, car, 0);
        // The cull of the guest's own leaves it alone meanwhile.
        look(&t, me, 0, 0);
        assert!(t.live(car));
        let word = |net_id, model, m: f32| for_the_hosts_car(BASE, &t.table, (net_id, model, at(m)), (HERE, 0), &[]);
        assert_eq!([word(1, 5, 30.0), word(1, CAR, 60.0)], [ForIt::Nothing; 2], "another model; another place");
        assert_eq!(word(1, CAR, 32.0), ForIt::This(car));
        // Never named: it goes, and one the guest is in does not.
        for (in_it, gone) in [(0, vec![car]), (car, vec![])] {
            note_left(&t.table, car, 0);
            assert!(left_too_long(BASE, &t.table, in_it).is_empty(), "not at once");
            LEFT.lock().unwrap()[0].until = Instant::now();
            assert_eq!(left_too_long(BASE, &t.table, in_it), gone);
            assert!(LEFT.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn one_car_in_one_place() {
        let (t, _) = guest();
        let [own, hosts, hidden] = [10.0, 20.0, 30.0].map(|m| t.make(Kind::Vehicle, at(m)));
        put_out_of_sight(BASE, &t.table, hidden);
        let others = cars_of_others(BASE, &t.table, HERE, 100.0, &[hosts]);
        assert_eq!(others.iter().map(|o| o.0).collect::<Vec<_>>(), [own]);
        let word = |m: f32| for_the_hosts_car(BASE, &t.table, (1, CAR, at(m)), (HERE, 0), &others);
        // Where one of the guest's own stands none is made; beside it, in the next place of a car park, one is.
        assert_eq!([word(10.5), word(12.6), word(20.0), word(30.0)], [ForIt::NotYet, ForIt::Nothing, ForIt::Nothing, ForIt::Nothing]);
    }

    /// The host takes a car of their streets with somebody at the wheel: that somebody was made here for it.
    #[test]
    fn a_driver_made_for_the_traffic_does_not_keep_a_player_out() {
        let (t, _) = guest();
        let car = t.make(Kind::Vehicle, at(10.0));
        let [driver, passenger] = [(); 2].map(|()| t.make(Kind::Ped, at(10.0)));
        t.sit(driver, car, 0);
        assert!(!only_traffics_driver_in(BASE, &t.table, car), "a driver of this game's own");
        COOP_WS_DRIVER_PEDS.lock().unwrap().push((1, car, driver));
        assert!(only_traffics_driver_in(BASE, &t.table, car));
        // (How far the title looks for somebody in it.)
        // SAFETY: the pretend title's own call.
        let seats_of: extern "system" fn(u32) -> u64 =
            unsafe { std::mem::transmute((BASE + t.table.fn_get_veh_seat_mgr) as usize) };
        assert!(trainer::safe_write::<i8>((seats_of(entity_number(&t.table, car)) + 0x42) as usize, 3));
        t.sit(passenger, car, 1);
        assert!(!only_traffics_driver_in(BASE, &t.table, car));
        COOP_WS_DRIVER_PEDS.lock().unwrap().clear();
    }
}
