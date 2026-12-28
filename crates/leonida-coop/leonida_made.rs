// Whose a thing is: included into `hook.rs`. Written for Leonida.
//
// The engine takes a vehicle that already stands in this world for a player who drives one like it: this player's own car,
// which a friend borrows. It then counts as that friend's, and what is a friend's goes when they do. So what the title made
// for the session is written down here, and nothing else is ever taken away or emptied by the engine
// ([`despawn_coop_entities`]): a borrowed vehicle stays, with whoever sits in it, and is given back as it was.
//
// Everything is known by its address and the title's number of it: the title uses an address again.

/// A borrowed vehicle, and what kept it from harm before.
struct Lent {
    entity: u64,
    number: u32,
    proofs: u32,
}

/// The vehicles and characters the title made for the session.
static MADE_HERE: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());
/// This world's own vehicles a player is in.
static LENT: Mutex<Vec<Lent>> = Mutex::new(Vec::new());
static ANY_LENT: AtomicBool = AtomicBool::new(false);

/// The title made `entity` for the session: told before anything else is done with it.
pub(crate) fn leonida_note_made(entity: u64) {
    if let Some((_, rvas)) = leonida_attached() {
        note_made(&rvas, entity);
    }
}

fn note_made(rvas: &RvaTable, entity: u64) {
    let mut made = MADE_HERE.lock().unwrap_or_else(|e| e.into_inner());
    // (Those whose address another entity has since are of no use any more.)
    made.retain(|(e, number)| *e != entity && entity_number(rvas, *e) == *number);
    made.push((entity, entity_number(rvas, entity)));
}

/// Whether the title made this one for the session.
fn made_here(rvas: &RvaTable, entity: u64) -> bool {
    let made = MADE_HERE.lock().unwrap_or_else(|e| e.into_inner());
    made.iter().any(|(e, number)| *e == entity && entity_number(rvas, entity) == *number)
}

/// The character that was ordered, once it is made and all there. It is known by its number as well: one that went before
/// anybody took it left its address to another, and a passer-by of this game's own would have become the friend.
fn made_for(base: u64, rvas: &RvaTable, order: crate::creation::Order) -> crate::creation::Poll {
    use crate::creation::Fit;
    crate::creation::poll_when(order, |entity| {
        if !trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, entity) || !made_here(rvas, entity) {
            Fit::Gone
        } else if is_at_rest(base, rvas, entity) {
            Fit::Here
        } else {
            Fit::NotYet
        }
    })
}

/// Leaves of `ptrs`, which the engine is about to take away, only what the title made for the session. A vehicle of this
/// world among them is no longer borrowed.
fn keep_own(base: u64, rvas: &RvaTable, ptrs: &mut Vec<u64>) {
    ptrs.retain(|&ptr| {
        let ours_to_take = ptr <= 0x10000 || made_here(rvas, ptr);
        if !ours_to_take && trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, ptr) {
            tracing::debug!("online: a vehicle of this world stays: a player had borrowed it");
            give_back_vehicle(base, rvas, ptr);
        } else if !ours_to_take && trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ptr) {
            may_go_loose_again(base, rvas, ptr);
        }
        ours_to_take
    });
}

/// A player is in this vehicle: noted, unless the title made it for the session, before the engine changes what keeps it
/// from harm.
fn note_lent(base: u64, rvas: &RvaTable, entity: u64) {
    if made_here(rvas, entity) {
        return;
    }
    let number = entity_number(rvas, entity);
    let mut lent = LENT.lock().unwrap_or_else(|e| e.into_inner());
    if lent.iter().any(|l| (l.entity, l.number) == (entity, number)) {
        return;
    }
    lent.retain(|l| l.entity != entity);
    let proofs = proofs_of(base, rvas, number)
        .and_then(|comp| trainer::safe_read::<u32>((comp + 0x10) as usize))
        .unwrap_or(0);
    lent.push(Lent { entity, number, proofs });
    ANY_LENT.store(true, Ordering::Release);
}

/// What keeps the entity with this number from harm, if the title has anything.
fn proofs_of(base: u64, rvas: &RvaTable, number: u32) -> Option<u64> {
    if rvas.fn_get_damage_proof_comp == 0 || number == 0 {
        return None;
    }
    // SAFETY: the title's own look-up, by the number of an entity.
    let of: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_damage_proof_comp) as usize) };
    Some(of(number)).filter(|comp| *comp > 0x10000)
}

/// Nobody has borrowed it any more: what keeps it from harm is what did before.
fn give_back_vehicle(base: u64, rvas: &RvaTable, entity: u64) {
    let mut lent = LENT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(i) = lent.iter().position(|l| l.entity == entity) else { return };
    let was = lent.swap_remove(i);
    ANY_LENT.store(!lent.is_empty(), Ordering::Release);
    drop(lent);
    if let Ok(mut known) = COOP_PEER_VEH_FF_PROOF.try_lock() {
        known.retain(|k| k.1 != entity);
    }
    if entity_number(rvas, entity) != was.number || !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, entity) {
        return;
    }
    let _ = call_damage_proof(base, rvas, entity, false);
    if was.proofs != 0
        && rvas.fn_set_damage_proof_comp_flag != 0
        && let Some(comp) = proofs_of(base, rvas, was.number)
    {
        // SAFETY: the title's own call, as `call_damage_proof` makes it.
        let set: extern "system" fn(u64, u32, u8) =
            unsafe { std::mem::transmute((base + rvas.fn_set_damage_proof_comp_flag) as usize) };
        (0..32u32).filter(|bit| was.proofs & (1 << bit) != 0).for_each(|bit| set(comp, bit, 1));
    }
}

/// Gives back what no player is in any more: they got out, left, or the session is over.
fn step_lent(base: u64, rvas: &RvaTable) {
    if !ANY_LENT.load(Ordering::Acquire) {
        return;
    }
    let Some(players) = crate::coop::leonida_share_players() else { return };
    let lent: Vec<u64> = LENT.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|l| l.entity).collect();
    for entity in lent.into_iter().filter(|e| players.iter().all(|p| p.in_vehicle != *e)) {
        give_back_vehicle(base, rvas, entity);
    }
}

/// If `gone` has the vehicle the player is in, gets them out of it: before it goes, so that nothing of the title's holds
/// on to it. A borrowed one is not among them ([`keep_own`]). The vehicle they are in afterwards.
fn leave_what_goes(base: u64, rvas: &RvaTable, gone: &mut Vec<u64>, local_ped: u64, local_veh: u64) -> u64 {
    keep_own(base, rvas, gone);
    if local_veh <= 0x10000 || !gone.contains(&local_veh) {
        return local_veh;
    }
    if local_ped > 0x10000 {
        detach_ped_from_vehicle(base, rvas, local_ped);
    }
    crate::coop::set_ride_along_peer(0);
    0
}

/// A vehicle of this world an effect leaves alone: the player's own, the one they were in last or made with the F4 menu,
/// one a player has borrowed, a mission's. (The title marks those it is to keep like a mission's.)
fn is_somebodys(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    !made_here(rvas, veh)
        && (matches!(u32::from(read_entity_pop_type(veh, rvas)), 7 | VEH_POP_TYPE_PERMANENT)
            || veh == OWN_VEHICLE.load(Ordering::Acquire)
            || COOP_LAST_LOCAL_VEH.lock().unwrap_or_else(|e| e.into_inner()).0 == veh
            || LENT.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|l| l.entity == veh)
            || is_vehicle_owned_by_local_player(base, rvas, entity_number(rvas, veh)))
}

/// What stays in a guest's streets while they are the host's: what the players made appear, theirs and the others', what
/// the title keeps for this player, and the trains and trams (`leonida_removal.rs`).
fn stays_with_the_guest(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    crate::share::with(|s| s.theirs.has(entity))
        || OWN_PEOPLE.lock().unwrap_or_else(|e| e.into_inner()).contains(&entity)
        || trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, entity)
            && (goes_on_rails(rvas, entity) || is_somebodys(base, rvas, entity))
        || trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, entity)
            && (u32::from(read_entity_pop_type(entity, rvas)) == VEH_POP_TYPE_PERMANENT || stays_by_name(base, rvas, entity))
}

/// One of the guest's own streets: a car or somebody, where, and since which update they are around ([`note_seen`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Own {
    entity: u64,
    number: u32,
    car: bool,
    /// The title's kind of a vehicle, for the log.
    kind: u8,
    place: [f32; 3],
    since: u64,
}

/// One the title was asked to take away: when it was first, when it was last, and how many times.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Asked {
    own: Own,
    first: u64,
    at: u64,
    times: u8,
}

static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

/// Who and what is around in the guest's own streets: address, number, and the updates it was seen at first and last. One
/// that was there already when another was asked for is not that one made again, wherever it goes: the cars of a queue
/// come by the same place one after the other.
static SEEN: Mutex<std::collections::BTreeMap<(u64, u32), (u64, u64)>> = Mutex::new(std::collections::BTreeMap::new());
/// How long one is remembered that is not around any more, in updates.
const SEEN_FOR: u64 = 600;

fn note_seen(rvas: &RvaTable, around: impl Iterator<Item = u64>, tick: u64) {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.retain(|_, s| tick.saturating_sub(s.1) < SEEN_FOR);
    for entity in around {
        seen.entry((entity, entity_number(rvas, entity))).or_insert((tick, tick)).1 = tick;
    }
}

/// Since when `entity` is around; since now, if it was not seen before.
fn seen_since(entity: u64, number: u32, tick: u64) -> u64 {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.get(&(entity, number)).map_or(tick, |s| s.0)
}
/// In updates of the title: how long one asked for is waited for before it is asked again, after how many one that is still
/// there is kept out of sight meanwhile, and for how long the title is not asked again after [`ASK_TIMES`].
const ASK_AGAIN: u64 = 300;
const GONE_BY: u64 = 60;
const LET_BE: u64 = 3_600;
const ASK_TIMES: u8 = 3;
/// Another one this near to where one was taken away is that one, made again on the spot, in metres.
const ON_THE_SPOT_M: f32 = 3.0;

/// What to do with one of them now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Answer {
    ask: bool,
    hide: bool,
}

/// What to do with `own` at the update `tick`. The title takes a character away some updates later, and some it keeps, or
/// makes again on the spot: those are asked for three times, and what stays all the same is kept out of sight, not left
/// beside what the host has there. One and the same car is asked for once: the title does nothing more for a second time.
/// Known by itself and by its place, never by its address alone: the title gives an address to another soon, somewhere
/// else, and that one was never asked for. `stands`: whether that very one is still there.
fn may_ask(asked: &mut Vec<Asked>, own: Own, tick: u64, stands: impl Fn(&Own) -> bool) -> Answer {
    asked.retain(|a| tick.saturating_sub(a.at) < LET_BE);
    let itself = |a: &Asked| (a.own.entity, a.own.number) == (own.entity, own.number);
    if let Some(a) = asked.iter_mut().find(|a| itself(a)) {
        let ask = !own.car && a.times < ASK_TIMES && tick.saturating_sub(a.at) >= ASK_AGAIN;
        if ask {
            (a.at, a.times) = (tick, a.times + 1);
        }
        return Answer { ask, hide: tick.saturating_sub(a.first) >= GONE_BY };
    }
    let again = |a: &Asked| {
        a.own.car == own.car && own.since > a.at && near(a.own.place, own.place, ON_THE_SPOT_M) && !stands(&a.own)
    };
    // (Of several that stood there, the one asked for the most.)
    let Some(a) = asked.iter_mut().filter(|a| again(a)).max_by_key(|a| a.times) else {
        asked.push(Asked { own, first: tick, at: tick, times: 1 });
        return Answer { ask: true, hide: false };
    };
    let ask = a.times < ASK_TIMES;
    if ask {
        a.times += 1;
        if a.times == ASK_TIMES {
            let what = if own.car { format!("vehicle of kind {}", own.kind) } else { "passer-by".to_owned() };
            tracing::info!(target: "leonida_coop::proxy", "a {what} of this game's own streets is made again on the spot: out of sight if it comes back");
        }
    }
    (a.own, a.first, a.at) = (own, tick, tick);
    Answer { ask, hide: !ask }
}

/// Leaves in `goes` what the title may be asked to take away ([`may_ask`]). What is to be out of sight.
fn ask_once(base: u64, rvas: &RvaTable, goes: &mut Vec<u64>, tick: u64) -> Vec<u64> {
    let mut hide = Vec::new();
    if goes.is_empty() {
        return hide;
    }
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    goes.retain(|&e| {
        let car = trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, e);
        if !car
            && trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, e)
            && is_ped_destroying_or_missing_ecs_comp(base, rvas, e)
        {
            return false;
        }
        let Some((_, _, _, place)) = trainer::read_entity_basis_and_pos(e, rvas) else { return false };
        let number = entity_number(rvas, e);
        let is = match car {
            true => standing(base, rvas, e, number),
            false if is_at_rest(base, rvas, e) => Standing::Whole,
            false => Standing::Making,
        };
        // (The title is done with it but for its place in the tables; or not yet, and it is not asked for then.)
        if matches!(is, Standing::Gone | Standing::Making) {
            return false;
        }
        let kind = if car { vehicle_kind(rvas, e).unwrap_or(0) } else { 0 };
        let own = Own { entity: e, number, car, kind, place, since: seen_since(e, number, tick) };
        let answer = may_ask(&mut asked, own, tick, |o| still_stands(base, rvas, o.entity, o.number));
        if answer.hide {
            hide.push(e);
        }
        answer.ask && is == Standing::Whole
    });
    hide
}

/// The entities the engine kept from the update before, by address, with the title's number of each.
static KEPT: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// The look at them of one update.
struct Kept<'a> {
    rvas: &'a RvaTable,
    before: Vec<(u64, u32)>,
    now: Vec<(u64, u32)>,
}

impl Kept<'_> {
    /// Whether another entity has this address since the last update. `forget`: lets go of it, and says whether it could;
    /// it is asked again at the next update if not.
    fn another_has(&mut self, ptr: u64, forget: impl FnOnce() -> bool) -> bool {
        if ptr <= 0x10000 {
            return false;
        }
        let is = entity_number(self.rvas, ptr);
        let was = self.before.iter().find(|b| b.0 == ptr).map_or(is, |b| b.1);
        if was == is || !forget() {
            self.now.push((ptr, was));
        }
        was != is
    }
}

/// The engine knows the players' characters and vehicles and the host's traffic by their addresses alone. The title empties
/// and fills its tables while it loads a save or changes its world, and one of its own may have such an address after
/// that: the engine lets go of those before it does anything with them, and makes the session's again.
/// `peers`: each player's number, and their character, vehicle and parked vehicle.
fn forget_what_another_has<'p>(rvas: &RvaTable, peers: impl Iterator<Item = (u32, [&'p mut u64; 3])>) {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let mut look = Kept { rvas, before: std::mem::take(&mut *kept), now: Vec::new() };
    for (id, theirs) in peers {
        for (which, ptr) in theirs.into_iter().enumerate() {
            let [ped, veh, parked] = [0, 1, 2].map(|i| i != which);
            if look.another_has(*ptr, || crate::coop::reconcile_stale_peer_entity_ptrs(id, ped, veh, parked)) {
                *ptr = 0;
            }
        }
    }
    // The story's partners: the guest's own, kept out of sight, and the host's, whom a guest plays.
    let hidden = COOP_GUEST_SUPPRESSED_PARTNER_PED.load(Ordering::Acquire);
    if look.another_has(hidden, || true) {
        COOP_GUEST_SUPPRESSED_PARTNER_PED.store(0, Ordering::Release);
        *COOP_GUEST_SUPPRESSED_PARTNER_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    let played = COOP_STORY_PARTNER_BOUND_PED.load(Ordering::Acquire);
    if look.another_has(played, || true) {
        COOP_STORY_PARTNER_BOUND_PED.store(0, Ordering::Release);
        *STORY_PARTNER_BRIDGE.lock().unwrap_or_else(|e| e.into_inner()) = StoryPartnerBridgeState::default();
    }
    if let Ok(mut traffic) = COOP_WORLD_SYNC_ENTS.try_lock() {
        for one in traffic.iter_mut() {
            if look.another_has(one.ent_ptr, || true) {
                one.ent_ptr = 0;
            }
        }
    } else {
        // Not looked at: as before.
        let not_seen = |b: &&(u64, u32)| look.now.iter().all(|n| n.0 != b.0);
        let not_seen: Vec<_> = look.before.iter().filter(not_seen).copied().collect();
        look.now.extend(not_seen);
    }
    if let Ok(mut drivers) = COOP_WS_DRIVER_PEDS.try_lock() {
        drivers.retain(|&(_, _, driver)| !look.another_has(driver, || true));
    }
    passengers().retain(|p| !look.another_has(p.3, || true));
    *kept = look.now;
}

/// The player's character by number, and whether the title's loading screen was on, at the last look.
static WORLD_SEEN: Mutex<(u32, bool)> = Mutex::new((0, false));

/// Tells when the title has loaded another world under the session: its loading screen came and went, and the player's
/// character is another one. What the engine kept of the host's traffic is of the world before, and goes at the next
/// update ([`PENDING_COOP_SESSION_RESET_CLEANUP`]).
fn note_a_world_loaded(base: u64, rvas: &RvaTable) {
    let word = |at: u64| if at == 0 { 0 } else { trainer::safe_read::<u32>((base + at) as usize).unwrap_or(0) };
    let loads = word(rvas.g_loading_screen_ctx) != 0 || word(rvas.g_loading_screen_active) & 1 != 0;
    let character = read_local_ped(base, rvas).map_or(0, |ped| entity_number(rvas, ped));
    let mut seen = WORLD_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if loads || character == 0 {
        seen.1 |= loads;
        return;
    }
    let (before, loaded) = std::mem::replace(&mut *seen, (character, false));
    if loaded && before != 0 && before != character {
        tracing::info!("online: another world was loaded during the session; what was kept of the one before goes");
        PENDING_COOP_SESSION_RESET_CLEANUP.store(true, Ordering::Release);
        forget_own_of_the_world_before();
    }
}

#[cfg(test)]
mod leonida_made_tests {
    use super::fake_title::{BASE, Kind, proofs, set_proofs, sits_in, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    /// The host's own car, which a friend drives, and a car and the character the title made for that friend.
    fn a_friend_borrows(t: &fake_title::Title) -> [u64; 4] {
        let host = t.player(HERE);
        let own = t.make(Kind::Vehicle, HERE);
        let (friend, theirs) = (t.make(Kind::Ped, HERE), t.make(Kind::Vehicle, HERE));
        note_made(&t.table, friend);
        note_made(&t.table, theirs);
        t.sit(friend, own, 0);
        [host, own, friend, theirs]
    }

    #[test]
    fn a_friend_who_leaves_in_the_hosts_car_leaves_it_there() {
        let t = title();
        let [host, own, friend, theirs] = a_friend_borrows(&t);
        despawn_coop_entities(BASE, &t.table, &[friend, own, theirs], host, 0, &[]);
        let mut gone = t.deleted();
        gone.sort_unstable();
        let mut made = [friend, theirs];
        made.sort_unstable();
        assert_eq!(gone, made);
        assert!(t.live(own));
    }

    #[test]
    fn the_host_who_took_their_car_back_goes_on_driving_it() {
        let t = title();
        let [host, own, friend, theirs] = a_friend_borrows(&t);
        t.sit(friend, own, 1);
        t.sit(host, own, 0);
        let mut gone = vec![friend, own];
        let veh = leave_what_goes(BASE, &t.table, &mut gone, host, own);
        despawn_coop_entities(BASE, &t.table, &gone, host, veh, &[]);
        assert!(veh == own && gone == [friend]);
        assert_eq!((sits_in(host), t.live(own), t.deleted()), (Some(own), true, vec![friend]));
        // Out of a friend's, which goes.
        t.sit(host, theirs, 1);
        let mut gone = vec![theirs];
        assert_eq!(leave_what_goes(BASE, &t.table, &mut gone, host, theirs), 0);
        assert_eq!((sits_in(host), gone), (None, vec![theirs]));
    }

    #[test]
    fn the_host_riding_in_their_own_car_stays_in_it() {
        let t = title();
        let [host, own, friend, _] = a_friend_borrows(&t);
        t.sit(host, own, 1);
        // Even where the vehicle was not looked at first.
        despawn_coop_entities(BASE, &t.table, &[own, friend], host, 0, &[]);
        assert_eq!((sits_in(host), t.live(own)), (Some(own), true));
    }

    #[test]
    fn what_has_the_address_of_one_made_for_the_session_is_not_taken_for_it() {
        let t = title();
        let [host, _, _, theirs] = a_friend_borrows(&t);
        fake_title::remove(theirs);
        let new = t.make(Kind::Vehicle, HERE);
        assert_eq!(new, theirs, "the title has another there");
        despawn_coop_entities(BASE, &t.table, &[theirs], host, 0, &[]);
        assert!(t.live(new) && t.deleted().is_empty());
    }

    #[test]
    fn the_engine_lets_go_of_an_address_another_has_since() {
        let t = title();
        let [_, _, friend, theirs] = a_friend_borrows(&t);
        let look = |t: &fake_title::Title| {
            let [mut ped, mut veh, mut parked] = [friend, theirs, 0];
            forget_what_another_has(&t.table, [(5, [&mut ped, &mut veh, &mut parked])].into_iter());
            [ped, veh]
        };
        KEPT.lock().unwrap().clear();
        assert_eq!([look(&t), look(&t)], [[friend, theirs]; 2]);
        fake_title::remove(friend);
        assert_eq!(t.make(Kind::Ped, HERE), friend, "somebody of the title's own is there");
        // (No session holds that player here: nobody to be told, so it is asked again.)
        assert_eq!([look(&t), look(&t)], [[0, theirs]; 2]);
        // The host's traffic: a car, and one whose address the title gave away.
        let slot = |ent_ptr| CoopWorldSyncSlot { ent_ptr, ..traffic_slot() };
        let kept = t.make(Kind::Vehicle, HERE);
        let lost = t.make(Kind::Vehicle, HERE);
        *COOP_WORLD_SYNC_ENTS.lock().unwrap() = vec![slot(kept), slot(lost)];
        look(&t);
        fake_title::remove(lost);
        t.make(Kind::Vehicle, HERE);
        look(&t);
        let there: Vec<u64> = COOP_WORLD_SYNC_ENTS.lock().unwrap().drain(..).map(|s| s.ent_ptr).collect();
        assert_eq!(there, [kept, 0]);
        KEPT.lock().unwrap().clear();
    }

    /// A guest's partner was out of sight, a host's was played by a friend, and a save was loaded: whoever has their
    /// addresses since is neither hidden, nor moved, nor brought back beside the player.
    #[test]
    fn who_got_a_partners_address_is_left_alone() {
        let t = title();
        let me = t.player(HERE);
        let [hidden, played] = [(); 2].map(|()| t.make(Kind::Ped, [150.0, 100.0, 20.0]));
        COOP_GUEST_SUPPRESSED_PARTNER_PED.store(hidden, Ordering::SeqCst);
        *COOP_GUEST_SUPPRESSED_PARTNER_STATE.lock().unwrap() =
            Some(GuestSuppressedPartnerState { ped: hidden, saved_pcfs: SavedPartnerPcfs::default(), last_park_tick: 0 });
        COOP_STORY_PARTNER_BOUND_PED.store(played, Ordering::SeqCst);
        let look = || forget_what_another_has(&t.table, std::iter::empty());
        // (Another test may have left what was kept in its own world, at these very addresses.)
        KEPT.lock().unwrap().clear();
        (0..3).for_each(|_| look());
        assert_eq!(COOP_GUEST_SUPPRESSED_PARTNER_PED.load(Ordering::SeqCst), hidden, "still them");
        assert_eq!(COOP_STORY_PARTNER_BOUND_PED.load(Ordering::SeqCst), played);
        [hidden, played].into_iter().for_each(fake_title::renumber);
        look();
        t.did();
        restore_guest_suppressed_partner_ped(BASE, &t.table, me);
        release_story_partner_ped_control(BASE, &t.table);
        assert_eq!(t.did(), []);
        assert_eq!(fake_title::place(hidden)[0].round(), 150.0);
        assert!(COOP_GUEST_SUPPRESSED_PARTNER_STATE.lock().unwrap().is_none());
    }

    #[test]
    fn a_save_loaded_during_a_session_lets_go_of_the_world_before() {
        let t = title();
        t.player(HERE);
        let look = |t: &fake_title::Title| {
            note_a_world_loaded(BASE, &t.table);
            PENDING_COOP_SESSION_RESET_CLEANUP.swap(false, Ordering::SeqCst)
        };
        *WORLD_SEEN.lock().unwrap() = (0, false);
        assert!(!look(&t) && !look(&t));
        // A loading screen that leads back to the same world: a mission begins.
        t.loads(true);
        assert!(!look(&t));
        t.loads(false);
        assert!(!look(&t));
        // Another character without one: they changed who they play.
        t.player(HERE);
        assert!(!look(&t) && !look(&t));
        // A save.
        t.loads(true);
        assert!(!look(&t));
        t.player(HERE);
        assert!(!look(&t), "not before it is over");
        t.loads(false);
        assert!(look(&t));
        assert!(!look(&t), "once");
    }

    fn traffic_slot() -> CoopWorldSyncSlot {
        CoopWorldSyncSlot {
            net_id: 1,
            is_veh: true,
            model_hash: 1,
            is_mission: false,
            ent_ptr: 0,
            prev_pos: HERE,
            target_pos: HERE,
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

    #[test]
    fn an_effect_on_the_cars_around_leaves_what_is_the_players() {
        let t = title();
        let [_, own, _, theirs] = a_friend_borrows(&t);
        let [last, menus, kept, passing] = [(); 4].map(|()| t.make(Kind::Vehicle, HERE));
        note_lent(BASE, &t.table, own);
        COOP_LAST_LOCAL_VEH.lock().unwrap().0 = last;
        leonida_own_vehicle(menus);
        fake_title::set_kind(kept, 6);
        fake_title::set_kind(passing, 5);
        let left = [own, theirs, last, menus, kept, passing].map(|v| is_somebodys(BASE, &t.table, v));
        assert_eq!(left, [true, false, true, true, true, false]);
        // The host's streets take the place of this player's own: these stay.
        let [mine, passer] = [(); 2].map(|()| t.make(Kind::Ped, HERE));
        leonida_own_people(&[mine as usize]);
        let stay = [own, last, menus, kept, passing, mine, passer].map(|v| stays_with_the_guest(BASE, &t.table, v));
        assert_eq!(stay, [true, true, true, true, false, true, false]);
        leonida_own_people(&[]);
        COOP_LAST_LOCAL_VEH.lock().unwrap().0 = 0;
        leonida_own_vehicle(0);
    }

    /// The guest's streets empty for the host's, forty seconds long: with characters the title takes away late, some it
    /// keeps and some it makes again on the spot.
    #[test]
    fn a_guests_streets_are_not_asked_away_again_and_again() {
        let t = title();
        ASKED.lock().unwrap().clear();
        let me = t.player(HERE);
        let [slow, kept, anew] = [(); 3].map(|()| t.make(Kind::Ped, [HERE[0] + 20.0, HERE[1], HERE[2]]));
        t.keeps_all(true);
        let mut asks = std::collections::HashMap::<u64, u32>::new();
        for tick in 0..1_200 {
            let mut goes: Vec<u64> = [slow, kept, anew].into_iter().filter(|e| t.live(*e)).collect();
            if tick % 8 != 0 {
                continue;
            }
            ask_once(BASE, &t.table, &mut goes, tick);
            despawn_any_entities(BASE, &t.table, &goes, me, 0, &[]);
            for e in t.deleted() {
                *asks.entry(e).or_default() += 1;
                if e == anew {
                    fake_title::renumber(e);
                }
            }
            if tick == 16 {
                fake_title::remove(slow);
            }
        }
        assert_eq!([asks[&slow], asks[&kept], asks[&anew]], [1, 3, 3]);
        // Another one altogether at an address of before: somewhere else, and whatever was asked there.
        let own = Own { entity: 7, number: 1, car: false, kind: 0, place: HERE, since: 0 };
        let elsewhere = Own { number: 2, place: [HERE[0] + 40.0, HERE[1], HERE[2]], since: 200, ..own };
        let before = Asked { own, first: 0, at: 0, times: ASK_TIMES };
        assert_eq!(may_ask(&mut vec![before], elsewhere, 200, |_| false), Answer { ask: true, hide: false });
        ASKED.lock().unwrap().clear();
    }

    /// Five cars at a red light, taken away one after the other: each rolls up to where the one before it stood. None of
    /// them is that one made again; and one the title does make again there is.
    #[test]
    fn a_queue_of_cars_is_not_one_car_made_again() {
        let car = |n: u32, since| Own { entity: u64::from(n) * 0x1000, number: n, car: true, kind: 0, place: HERE, since };
        let mut asked = Vec::new();
        for n in 0..5 {
            let tick = 100 + u64::from(n) * 90;
            assert_eq!(may_ask(&mut asked, car(n, 100), tick, |_| false), Answer { ask: true, hide: false }, "car {n}");
        }
        assert!(asked.iter().all(|a| a.times == 1) && asked.len() == 5);
        for (n, ask) in [(9, true), (10, true), (11, false)] {
            let tick = 600 + u64::from(n) * 8;
            assert_eq!(may_ask(&mut asked, car(n, tick), tick, |_| false), Answer { ask, hide: !ask }, "car {n}");
        }
        // One the title leaves there is asked for once, and is out of sight a second later.
        let mut asked = Vec::new();
        let is: Vec<_> = [0, 8, 56, 60, 400, 900].map(|tick| may_ask(&mut asked, car(1, 0), tick, |_| true)).into();
        assert_eq!(is.iter().map(|a| a.ask).collect::<Vec<_>>(), [true, false, false, false, false, false]);
        assert_eq!(is.iter().map(|a| a.hide).collect::<Vec<_>>(), [false, false, false, true, true, true]);
    }

    #[test]
    fn a_borrowed_car_can_be_hurt_again_as_before() {
        let t = title();
        let [_, own, _, theirs] = a_friend_borrows(&t);
        set_proofs(own, 1 << 1);
        for car in [own, theirs] {
            note_lent(BASE, &t.table, car);
            call_damage_proof(BASE, &t.table, car, true);
        }
        note_lent(BASE, &t.table, own);
        assert_eq!(LENT.lock().unwrap().len(), 1, "the friend's own is not borrowed");
        // Nobody of the session is in it any more: there is none.
        step_lent(BASE, &t.table);
        assert_eq!(proofs(own), 1 << 1);
        assert_ne!(proofs(theirs), 0);
        assert!(!ANY_LENT.load(Ordering::SeqCst));
    }
}
