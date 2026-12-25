// Whom and what a player has to do with comes before everything else: included into `hook.rs`. Written for Leonida.
//
// The host struck a passer-by, the guest stood beside them and saw blows at nothing: that passer-by was one of four hundred
// things the guest was told of, and not made yet. The streets are told and made by how near everything is, as much of it as
// there is room and time for, and nothing said that one of them mattered more.
//
// Now each game finds out whom its player strikes, aims at, shoots, carries or runs into, who is after a player, and which
// car a player touches ([`find_pinned`]), and says it to the others (`leonida_pins_net.rs`). Whoever is on one of these lists
// - is on every guest's list, whatever there is room for and however far they are, and is told first ([`is_pinned`], asked
//   by `Views::choose` and `Views::news`, with which whoever stands within 25 metres of a player is on it as well);
// - is made before the others at a guest's, though the game is about full;
// - is not taken away as long as it lasts and ten seconds more: not for want of room, not for want of a word, and not by the
//   host's title either, which gives up who is far from its own player though a guest fights them ([`hold_for_the_guests`]).

/// So long after the last sign of it somebody still counts.
const PINNED_FOR_MS: u64 = 10_000;
/// This near to a player on foot, or to one who drives, a car is one they touch; and it is looked where who drives will be so
/// much later.
const TOUCHES_M: [f32; 2] = [4.5, 7.5];
const TOUCHES_IN_S: f32 = 0.7;
/// Whoever is this near may be after a player; each is asked at one update of so many, for it takes some calls of the title.
const AFTER_THEM_M: f32 = 60.0;
const ASKED_ONE_OF: u32 = 5;
/// The cars are looked through at one update of so many, and no more of them around a player than so many.
const CARS_ONE_OF: u32 = 3;
const CARS_AROUND: usize = 48;
/// How far beside the line of a sight somebody is aimed at: at its beginning, and more by this part of the way.
const AIMED_BESIDE_M: f32 = 0.9;
const AIMED_WIDENS: f32 = 0.02;
/// An aim is that of this update or the last few.
const AIM_LASTS_MS: u64 = 150;
/// Somebody is made though scripts hold this many entities, of 400 there is room for.
const HELD_FOR_PINNED: u32 = 370;

#[derive(Debug, Default)]
struct Pinned {
    /// This player's: until when each counts.
    own: std::collections::BTreeMap<u32, u64>,
    /// The other players', and all of them, sorted.
    theirs: Vec<u32>,
    all: Vec<u32>,
    /// What this player aims along, and when they did.
    aim: Option<([f32; 3], [f32; 3], u64)>,
    turn: u32,
    /// At a guest's: since when the host's list has one of them no more.
    unnamed: std::collections::BTreeMap<u32, u64>,
    /// How long it took lately, and what the log is to say.
    took_us: f32,
    said: PinnedSaid,
}

#[derive(Debug, Default)]
struct PinnedSaid {
    ms: u64,
    most: usize,
    made: u32,
}

static PINNED: Mutex<Pinned> = Mutex::new(Pinned {
    own: std::collections::BTreeMap::new(),
    theirs: Vec::new(),
    all: Vec::new(),
    aim: None,
    turn: 0,
    unnamed: std::collections::BTreeMap::new(),
    took_us: 0.0,
    said: PinnedSaid { ms: 0, most: 0, made: 0 },
});

fn pinned() -> std::sync::MutexGuard<'static, Pinned> {
    PINNED.lock().unwrap_or_else(|e| e.into_inner())
}

/// All that count now, by the host's numbers, sorted.
fn pinned_now() -> Vec<u32> {
    pinned().all.clone()
}

/// Whether somebody or something comes before all others, on whatever thread that is asked: whom a player strikes, aims at,
/// runs into or carries, who is after them, and the car they touch.
fn is_pinned(net_id: u32) -> bool {
    pinned().all.binary_search(&net_id).is_ok()
}

/// The session is over.
pub(crate) fn leonida_forget_pinned() {
    // (Whom the title was told to keep is told otherwise by it: `let_go_of_the_guests`.)
    *pinned() = Pinned::default();
}

/// At each update at which this player aims or shoots: from the muzzle to what is under their sight.
fn note_aim(from: [f32; 3], to: [f32; 3], now_ms: u64) {
    pinned().aim = Some((from, to, now_ms));
}

/// Whether what is at `at` is on the line of a sight from `from` to `to`, or just beyond it.
fn is_aimed_at(from: [f32; 3], to: [f32; 3], at: [f32; 3]) -> bool {
    let way = minus(to, from);
    let Some(ahead) = unit(way) else { return false };
    let on = minus(at, from);
    let far = (on[0] * ahead[0] + on[1] * ahead[1] + on[2] * ahead[2]).clamp(0.0, length(way) + 1.5);
    near(along(from, ahead, far), at, AIMED_BESIDE_M + AIMED_WIDENS * far)
}

/// Who of the streets has to do with a player at this update, `here` being who there is. `slots`: at a guest's, what stands
/// for the host's things.
fn find_pinned(base: u64, rvas: &RvaTable, here: &Here, slots: Option<&[CoopWorldSyncSlot]>, now_ms: u64) {
    if !crate::coop::leonida_pins_are_on() {
        return;
    }
    let began = Instant::now();
    let (turn, aim) = {
        let mut all = pinned();
        all.turn = all.turn.wrapping_add(1);
        (all.turn, all.aim.filter(|a| now_ms.saturating_sub(a.2) < AIM_LASTS_MS))
    };
    let mut now: Vec<u32> = Vec::new();
    let street = |is: Fighter| if let Fighter::Street(net_id) = is { Some(net_id) } else { None };
    // Whom the players fight, their characters here included.
    let against = |ped: u64| has_a_body(rvas, ped).then(|| fights_against(base, rvas, ped)).flatten();
    now.extend(here.players.iter().filter_map(|p| against(p.ped)).filter_map(|n| here.by_number(n)).filter_map(street));
    let players: Vec<u32> = here.players.iter().map(|p| p.number).collect();
    let goes_for_a_player = |o: &OneHere| {
        let is_near = here.players.iter().any(|p| near(p.at, o.at, AFTER_THEM_M));
        is_near && has_a_body(rvas, o.ped) && {
            let (shoots, aims, _) = read_ped_live_combat_flags(base, rvas, o.ped);
            shoots || aims || fights_against(base, rvas, o.ped).is_some_and(|n| players.contains(&n))
        }
    };
    for one in &here.people {
        let Some(net_id) = street(one.is) else { continue };
        let aimed = || aim.is_some_and(|(from, to, _)| is_aimed_at(from, to, one.at));
        let asked = one.number.wrapping_add(turn) % ASKED_ONE_OF == 0;
        if is_held(one.ped)
            || was_struck(one.ped, now_ms)
            || deeds().did(one.at, 1.2, now_ms).is_some()
            || aimed()
            || asked && goes_for_a_player(one)
        {
            now.push(net_id);
        }
    }
    if turn % CARS_ONE_OF == 0 {
        now.extend(cars_they_touch(base, rvas, here, slots, now_ms));
    }
    let theirs = crate::coop::leonida_pins_of_the_others();
    let mut all = pinned();
    now.into_iter().for_each(|net_id| _ = all.own.insert(net_id, now_ms + PINNED_FOR_MS));
    all.own.retain(|_, until| *until > now_ms);
    while all.own.len() > crate::coop::PINS_MOST {
        let first = all.own.iter().min_by_key(|(_, until)| **until).map(|(net_id, _)| *net_id);
        first.into_iter().for_each(|net_id| _ = all.own.remove(&net_id));
    }
    let own: Vec<u32> = all.own.keys().copied().collect();
    let mut both = [&own[..], &theirs[..]].concat();
    both.sort_unstable();
    both.dedup();
    (all.theirs, all.all) = (theirs, both);
    all.said.most = all.said.most.max(all.all.len());
    all.took_us = all.took_us * 0.98 + began.elapsed().as_micros() as f32 * 0.02;
    drop(all);
    crate::coop::leonida_say_pins(own);
}

/// The host's cars that a player touches, is about to run into, struck or shot at.
fn cars_they_touch(base: u64, rvas: &RvaTable, here: &Here, slots: Option<&[CoopWorldSyncSlot]>, now_ms: u64) -> Vec<u32> {
    let players: Vec<([f32; 3], [f32; 3], f32)> = here
        .players
        .iter()
        .map(|p| {
            let drives = read_ped_vehicle_ptr(base, rvas, p.ped);
            let goes = drives.and_then(|veh| read_entity_velocity_direct(base, rvas, veh)).unwrap_or([0.0; 3]);
            (p.at, std::array::from_fn(|i| p.at[i] + goes[i] * TOUCHES_IN_S), TOUCHES_M[usize::from(drives.is_some())])
        })
        .collect();
    let deed = deeds().did_lately(now_ms);
    let cars: Vec<(u32, u64, [f32; 3])> = match slots {
        Some(slots) => slots.iter().filter(|s| s.is_veh && s.ent_ptr > 0x10000).map(|s| (s.net_id, s.ent_ptr, s.target_pos)).collect(),
        // (The host's own, looked for around each player: no farther than what was done just now may reach.)
        None => {
            let reach = |soon: f32| if deed { AFTER_THEM_M } else { soon + TOUCHES_M[1] };
            let around = |p: &([f32; 3], [f32; 3], f32)| {
                trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, p.0, reach(dist3m(p.0, p.1)), &[], CARS_AROUND)
            };
            let all = players.iter().flat_map(around).filter(|one| !made_here(rvas, one.1));
            all.filter_map(|one| Some((entity_number(rvas, one.1), one.1, trainer::read_entity_basis_and_pos(one.1, rvas)?.3))).collect()
        }
    };
    let touched = |at: [f32; 3]| players.iter().any(|(is, soon, reach)| near(*is, at, *reach) || near(*soon, at, *reach));
    let harmed = |veh: u64, at: [f32; 3]| {
        // (A car they pass is not one they ran into: by the wheel only what they touch counts.)
        let is_near = deed && players.iter().any(|p| near(p.0, at, AFTER_THEM_M));
        let there = || trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh);
        is_near && there() && matches!(deeds().did(at, half_length(veh) + 0.5, now_ms), Some(Deed::Round | Deed::Blow))
    };
    cars.into_iter().filter(|c| touched(c.2) || harmed(c.1, c.2)).map(|c| c.0).collect()
}

// ---- The host's side ----

/// What the host's game has around it by the number it goes by: whether it is a vehicle, the entity, and the title's number.
fn the_hosts_own(number: u32) -> Option<(bool, u64)> {
    let map = COOP_WS_HOST_NET_MAP.lock().unwrap_or_else(|e| e.into_inner());
    map.as_ref()?.get(&number).filter(|one| one.2 == number).map(|one| (one.0, one.1))
}

/// Of the host's own world, held for a guest who has to do with them: the entity, the title's number, whether it is a
/// vehicle, and what the title had it for before.
static HELD_FOR_GUESTS: Mutex<Vec<(u64, u32, bool, u8)>> = Mutex::new(Vec::new());
/// Nearer to the host than this the title keeps them by itself.
const HELD_FROM_M: f32 = 45.0;
const HELD_AT_MOST: usize = 16;

/// Has the title take somebody, or a vehicle, for one of that sort: whom it may take away when their player is far, or not.
fn set_sort_of(base: u64, rvas: &RvaTable, entity: u64, is_veh: bool, sort: u32) {
    if is_veh {
        let _ = set_vehicle_pop_type_safe(base, rvas, entity, sort);
    } else if rvas.fn_ped_set_mission_owner != 0 {
        // SAFETY: the title's own call, for a character of its table that is there, as the engine makes it for its own.
        let set: extern "system" fn(u64, u32) = unsafe { std::mem::transmute((base + rvas.fn_ped_set_mission_owner) as usize) };
        set(entity, sort);
    }
}

/// The session is over: nobody is held any more.
fn let_go_of_the_guests(base: u64, rvas: &RvaTable) {
    forget_what_is_seen();
    *THEIRS_LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let held = std::mem::take(&mut *HELD_FOR_GUESTS.lock().unwrap_or_else(|e| e.into_inner()));
    for (entity, number, is_veh, was) in held {
        if entity_is_all_there(base, rvas, entity, number, is_veh) && u32::from(read_entity_pop_type(entity, rvas)) == VEH_POP_TYPE_PERMANENT {
            set_sort_of(base, rvas, entity, is_veh, u32::from(was));
        }
    }
}

/// As a host, at each update: whom the guests have to do with, and what they see (`leonida_seen_by.rs`), is not given up by the
/// title for being far from its own player, and is what it was before once it is over.
///
/// Not at each: all of them are looked through for that, a hundred and fifty as a rule, and each is asked of the title. Only when
/// the guests have to do with others than before, at once, and when it was looked for whom they see, four times a second.
fn hold_for_the_guests(base: u64, rvas: &RvaTable, host: [f32; 3]) {
    let began = Instant::now();
    let theirs = pinned().theirs.clone();
    let (seen, looked) = held_for_they_are_seen(base, rvas, host, hook_monotonic_ms());
    let others = {
        let mut last = THEIRS_LAST.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::replace(&mut *last, Some(theirs.clone())).as_ref() != Some(&theirs)
    };
    if !looked && !others {
        return;
    }
    hold_these(base, rvas, host, &theirs, &seen);
    if looked {
        note_a_look_took(began.elapsed());
    }
}

/// Whom the guests had to do with when they were held last.
static THEIRS_LAST: Mutex<Option<Vec<u32>>> = Mutex::new(None);

/// `theirs`: whom the guests have to do with, by number; `seen`: what they see.
fn hold_these(base: u64, rvas: &RvaTable, host: [f32; 3], theirs: &[u32], seen: &[OneOfTheHosts]) {
    let mut held = HELD_FOR_GUESTS.lock().unwrap_or_else(|e| e.into_inner());
    // (They come in turns, one of each player's after the other: no player has all the places. Whom two of them name takes one,
    // and who is not to be held, or needs it not beside the host, takes none.)
    let to_hold = |(is_veh, entity, number): OneOfTheHosts| {
        if !entity_is_all_there(base, rvas, entity, number, is_veh) {
            return None;
        }
        let (_, _, _, at) = trainer::read_entity_basis_and_pos(entity, rvas)?;
        let was = read_entity_pop_type(entity, rvas);
        let is_kept = made_here(rvas, entity) || u32::from(was) >= VEH_POP_TYPE_PERMANENT || is_mission_entity(base, rvas, entity);
        (!is_kept && !near(at, host, HELD_FROM_M)).then_some((entity, number, is_veh, was))
    };
    let (mut named, mut new) = (std::collections::BTreeSet::new(), Vec::new());
    let mut places = 0;
    for &number in theirs {
        if places == HELD_AT_MOST {
            break;
        }
        if !named.insert(number) {
            continue;
        }
        if held.iter().any(|h| h.1 == number) {
            places += 1;
        } else if let Some(one) = the_hosts_own(number).and_then(|(is_veh, entity)| to_hold((is_veh, entity, number))) {
            places += 1;
            new.push(one);
        } else {
            named.remove(&number);
        }
    }
    let before: std::collections::HashSet<u32> = held.iter().map(|h| h.1).collect();
    for one in seen.iter().filter(|one| named.insert(one.2)).filter(|one| !before.contains(&one.2)) {
        new.extend(to_hold(*one));
    }
    held.retain(|&(entity, number, is_veh, was)| {
        // (One the title takes away all the same is its own. Nothing is asked of one that stays held but whether it is there.)
        if named.contains(&number) {
            return is_in_its_table(base, rvas, (is_veh, entity, number));
        }
        // (What a mission or a player took meanwhile is theirs.)
        if entity_is_all_there(base, rvas, entity, number, is_veh)
            && u32::from(read_entity_pop_type(entity, rvas)) == VEH_POP_TYPE_PERMANENT
        {
            set_sort_of(base, rvas, entity, is_veh, u32::from(was));
        }
        false
    });
    for (entity, number, is_veh, was) in new {
        set_sort_of(base, rvas, entity, is_veh, VEH_POP_TYPE_PERMANENT);
        held.push((entity, number, is_veh, was));
    }
}

// ---- A guest's side ----

/// At each list of the host's: whether one that is not on it stays all the same. `named`: it is on it.
fn stays_though_unnamed(net_id: u32, named: bool, now_ms: u64) -> bool {
    let mut all = pinned();
    if named || all.all.binary_search(&net_id).is_err() {
        all.unnamed.remove(&net_id);
        return false;
    }
    let since = *all.unnamed.entry(net_id).or_insert(now_ms);
    now_ms.saturating_sub(since) < PINNED_FOR_MS
}

/// How old the last word on one that counts seems at the most: too fresh to go or not to be made, and no fresher, for how fast
/// somebody goes is told by the time between two words.
const WORD_SEEMS: Duration = Duration::from_secs(1);

/// At each update: those that count do not go for want of a word, as when the host's game stands still.
fn keep_the_pinned(slots: &mut [CoopWorldSyncSlot], now: Instant, now_ms: u64) {
    let all = pinned();
    if all.all.is_empty() {
        return;
    }
    for slot in slots.iter_mut().filter(|s| all.all.binary_search(&s.net_id).is_ok()) {
        if all.unnamed.get(&slot.net_id).is_none_or(|since| now_ms.saturating_sub(*since) < PINNED_FOR_MS) {
            slot.last_rx_instant = slot.last_rx_instant.max(now.checked_sub(WORD_SEEMS).unwrap_or(now));
        }
    }
}

/// Whether one that counts is made though there is no more room for others: as long as there is any at all.
fn is_made_all_the_same(base: u64, rvas: &RvaTable) -> bool {
    held_by_scripts(base, rvas).unwrap_or(0) < HELD_FOR_PINNED
}

/// Whether what was asked of the title as `key` stands for one that counts.
fn is_pinned_key(key: u64) -> bool {
    coop_is_world_sync_spawn_key(key) && is_pinned(coop_spawn_key_id32(key))
}

/// One of the host's is here: for the log.
fn note_pinned_made(net_id: u32) {
    let mut all = pinned();
    if all.all.binary_search(&net_id).is_ok() {
        all.said.made += 1;
    }
}

/// A line every ten seconds while there is anybody.
fn say_pinned(slots: Option<&[CoopWorldSyncSlot]>, now_ms: u64) {
    let mut all = pinned();
    if now_ms.saturating_sub(all.said.ms) < WORLD_SAID_MS || all.said.most == 0 {
        return;
    }
    let missing = slots.map_or(0, |slots| slots.iter().filter(|s| s.ent_ptr <= 0x10000 && all.all.binary_search(&s.net_id).is_ok()).count());
    let held = HELD_FOR_GUESTS.lock().unwrap_or_else(|e| e.into_inner()).len();
    tracing::info!(
        "online, who the players have to do with: {} now ({} of this player's, {} of the others'), {} at most; {} made before \
         the others, {missing} not here yet, {held} held for the guests; {:.0} us an update",
        all.all.len(), all.own.len(), all.theirs.len(), all.said.most, all.said.made, all.took_us,
    );
    all.said = PinnedSaid { ms: now_ms, ..PinnedSaid::default() };
}

#[cfg(test)]
mod leonida_pinned_tests {
    use super::fake_title::{self, BASE, Kind, Title, title};
    use super::leonida_blows_tests::{FRIEND, JAB, fights, slot, street};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(x: f32) -> [f32; 3] {
        [HERE[0] + x, HERE[1], HERE[2]]
    }

    fn afresh() {
        crate::coop::leonida_forget_pins_for_tests();
        HELD_FOR_GUESTS.lock().unwrap().clear();
        *THEIRS_LAST.lock().unwrap() = None;
        *deeds() = Deeds::NONE;
        // (The tests before leave some in somebody's arms, and the memory of those is given again.)
        *HELD_BY_ME.lock().unwrap() = None;
        held_here().clear();
    }

    /// As a guest, with somebody of the host's (77) five metres away and a friend beside them.
    fn look(t: &Title, [me, friend, _]: [u64; 3], slots: &[CoopWorldSyncSlot], ms: u64) -> Vec<u32> {
        let here = who_is_here(BASE, &t.table, me, &[(FRIEND, friend)], Some(slots));
        find_pinned(BASE, &t.table, &here, Some(slots), ms);
        crate::coop::leonida_own_pins()
    }

    /// Whom this player fights, shoots at or aims at counts as long as they do and ten seconds more; who only stands there
    /// does not.
    #[test]
    fn whom_a_player_has_to_do_with_counts_for_ten_seconds_more() {
        let (t, who) = street();
        afresh();
        let slots = [slot(who[2])];
        let ends = |t: &Title, from: u64| {
            assert_eq!(look(t, who, &slots, from + PINNED_FOR_MS - 1), [77]);
            assert!(look(t, who, &slots, from + PINNED_FOR_MS).is_empty() && !is_pinned(77));
        };
        assert!(look(&t, who, &slots, 1_000).is_empty());
        fights(fake_title::number(who[0]), JAB, fake_title::number(who[2]));
        assert_eq!(look(&t, who, &slots, 2_000), [77]);
        assert!(is_pinned(77));
        fights(fake_title::number(who[0]), 0, 0);
        ends(&t, 2_000);
        // A round that hit them.
        deeds().round(20_000, HERE, at(9.0));
        assert_eq!(look(&t, who, &slots, 20_050), [77]);
        ends(&t, 20_050);
        // Under the sight, and beside it.
        note_aim(HERE, [HERE[0] + 30.0, HERE[1] + 9.0, HERE[2]], 40_000);
        assert!(look(&t, who, &slots, 40_010).is_empty());
        note_aim(HERE, at(30.0), 40_100);
        assert_eq!(look(&t, who, &slots, 40_110), [77]);
        afresh();
    }

    /// Somebody of the host's streets goes for a friend's character there: found within a few updates, for each is asked at
    /// one of five. And whom another player says counts, whether they are here or not.
    #[test]
    fn who_is_after_a_player_counts_and_whom_the_others_say() {
        let (t, who) = street();
        afresh();
        let slots = [slot(who[2])];
        fights(fake_title::number(who[2]), JAB, fake_title::number(who[1]));
        let found = (1..=5).position(|i| look(&t, who, &slots, i * 30) == [77]);
        assert!(found.is_some());
        crate::coop::leonida_heard_pins(FRIEND, &[901, 77]);
        assert_eq!(look(&t, who, &slots, 200), [77], "what the others say is not said again as this player's");
        assert_eq!(pinned_now(), [77, 901]);
        afresh();
    }

    /// The car a player walks up to, the one they are about to drive into, and none that is only near.
    #[test]
    fn the_car_a_player_touches_counts() {
        let (t, who) = street();
        afresh();
        let cars: Vec<CoopWorldSyncSlot> = [(1, 3.0), (2, 13.0), (3, 40.0)]
            .map(|(id, x)| {
                let mut car = leonida_streets_tests::slot(id, at(-x));
                car.ent_ptr = t.make(Kind::Vehicle, at(-x));
                car
            })
            .into();
        let all = |ms: u64| (0..3).map(|i| look(&t, who, &cars, ms + i)).last().unwrap();
        assert_eq!(all(1_000), [1]);
        // They drive towards the second one: 13 metres are less than a second's way.
        let mine = t.make(Kind::Vehicle, HERE);
        t.sit(who[0], mine, 0);
        fake_title::set_speed_of(mine, [-14.0, 0.0, 0.0]);
        assert_eq!(all(2_000), [1, 2]);
        // At the host's the title's own are looked through, not what stands for another's.
        let here = who_is_here(BASE, &t.table, who[0], &[], Some(&[]));
        fake_title::set_speed_of(mine, [0.0; 3]);
        note_made(&t.table, mine);
        let mut found = cars_they_touch(BASE, &t.table, &here, None, 3_000);
        assert_eq!(found, [fake_title::number(cars[0].ent_ptr)]);
        // One they shoot at from forty metres.
        deeds().round(3_000, HERE, at(-41.0));
        found = cars_they_touch(BASE, &t.table, &here, None, 3_010);
        assert!(found.contains(&fake_title::number(cars[2].ent_ptr)), "{found:?}");
        afresh();
    }

    /// A guest whose game has room for four people is told of whom a player shoots at across the street, and first of all;
    /// and no more once that is over.
    #[test]
    fn who_counts_is_on_the_list_whatever_room_there_is() {
        let t = title();
        afresh();
        t.player(HERE);
        let people: Vec<u64> = (1..=40).map(|i| t.make(Kind::Ped, at(30.0 + 3.0 * i as f32))).collect();
        people.iter().for_each(|ped| fake_title::set_model(*ped, 14));
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let guest = crate::coop::FarGuest { id: 9, at: HERE, room: 900, all: Some((4, 4)) };
        let mut side = HostSide::new();
        let mut on_the_list = |from: u64| {
            let mut told: Vec<u32> = Vec::new();
            for ms in (from..from + 3_000).step_by(33) {
                told.extend(side.picture(&t.table, HERE, &not, &[guest], ms).remove(0).people.iter().map(|p| p.net_id));
            }
            (told, side.views.of[0].told.keys().copied().collect::<Vec<_>>())
        };
        let far = fake_title::number(people[29]);
        let (_, list) = on_the_list(1_000);
        assert!(list.len() == 4 && !list.contains(&far), "{list:?}");
        pinned().all = vec![far];
        let (told, list) = on_the_list(4_000);
        assert!(list.contains(&far) && list.len() == 4 && told.contains(&far), "{list:?} {told:?}");
        pinned().all.clear();
        assert!(!on_the_list(7_000).1.contains(&far));
        // Of a whole street that is new to a guest they are the first that are told.
        pinned().all = vec![far];
        let all = crate::coop::FarGuest { id: 8, all: Some((400, 400)), ..guest };
        let mut side = HostSide::new();
        let first = (1_000..3_000).step_by(33).map(|ms| side.picture(&t.table, HERE, &not, &[all], ms).remove(0).people);
        let first: Vec<u32> = first.into_iter().find(|people| !people.is_empty()).unwrap().iter().map(|p| p.net_id).collect();
        assert!(first.contains(&far) || first.len() < 5, "{first:?}");
        afresh();
    }

    /// The host's title gives up whoever is far from its own player. It keeps whom a guest fights a street away, takes them
    /// for what they were afterwards, and whoever is beside the host is left alone.
    #[test]
    fn whom_a_guest_fights_far_from_the_host_is_not_given_up() {
        extern "system" fn set_kind(ped: u64, kind: u32) {
            fake_title::set_kind(ped, kind);
        }
        let mut t = title();
        afresh();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        let people = [120.0, 130.0, 6.0].map(|x| t.make(Kind::Ped, at(x)));
        people.iter().for_each(|ped| (fake_title::set_kind(*ped, 4), fake_title::set_model(*ped, 14)).0);
        let [fought, other, beside] = people;
        let map = people.map(|ped| (fake_title::number(ped), (false, ped, fake_title::number(ped))));
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(map.into_iter().collect());
        let kinds = || people.map(|ped| read_entity_pop_type(ped, &t.table));
        pinned().theirs = vec![fake_title::number(fought), fake_title::number(beside)];
        (0..3).for_each(|_| hold_for_the_guests(BASE, &t.table, HERE));
        assert_eq!(kinds(), [6, 4, 4]);
        pinned().theirs.clear();
        hold_for_the_guests(BASE, &t.table, HERE);
        assert_eq!(kinds(), [4, 4, 4]);
        // The session ends in the middle of it.
        pinned().theirs = vec![fake_title::number(other)];
        hold_for_the_guests(BASE, &t.table, HERE);
        assert_eq!(kinds(), [4, 6, 4]);
        let_go_of_the_guests(BASE, &t.table);
        assert_eq!(kinds(), [4, 4, 4]);
        // One the title is still making, or takes away, is not touched, neither to be held nor to be let go.
        pinned().theirs = vec![fake_title::number(fought), fake_title::number(other)];
        fake_title::take_parts(fought);
        hold_for_the_guests(BASE, &t.table, HERE);
        assert_eq!(kinds(), [4, 6, 4]);
        fake_title::mark_going(other);
        let_go_of_the_guests(BASE, &t.table);
        assert_eq!(kinds(), [4, 6, 4]);
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        afresh();
    }

    /// One guest has a whole crowd after them, and another a single one: he is held too, though he comes last.
    #[test]
    fn no_guest_takes_all_the_places() {
        extern "system" fn set_kind(ped: u64, kind: u32) {
            fake_title::set_kind(ped, kind);
        }
        let mut t = title();
        afresh();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        let people: Vec<u64> = (0..30).map(|i| t.make(Kind::Ped, at(100.0 + i as f32))).collect();
        people.iter().for_each(|ped| (fake_title::set_kind(*ped, 4), fake_title::set_model(*ped, 14)).0);
        let map = people.iter().map(|ped| (fake_title::number(*ped), (false, *ped, fake_title::number(*ped))));
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(map.collect());
        let numbers: Vec<u32> = people.iter().map(|ped| fake_title::number(*ped)).collect();
        let hold = || {
            pinned().theirs = crate::coop::leonida_pins_of_the_others();
            hold_for_the_guests(BASE, &t.table, HERE);
            people.iter().map(|ped| read_entity_pop_type(*ped, &t.table) == 6).collect::<Vec<bool>>()
        };
        crate::coop::leonida_heard_pins(FRIEND, &numbers[..25]);
        let held = hold();
        assert_eq!(held.iter().filter(|is| **is).count(), HELD_AT_MOST);
        crate::coop::leonida_heard_pins(FRIEND + 1, &numbers[28..]);
        let held = hold();
        assert!(held[28] && held[29], "{held:?}");
        assert_eq!(held.iter().filter(|is| **is).count(), HELD_AT_MOST, "and as many of the crowd less");
        let_go_of_the_guests(BASE, &t.table);
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        afresh();
    }

    /// Two guests in the same fight name the same people, and some of those are nobody that can be held: each place is for
    /// one that can, and for one alone.
    #[test]
    fn two_guests_in_one_fight_do_not_take_two_places_for_each() {
        extern "system" fn set_kind(ped: u64, kind: u32) {
            fake_title::set_kind(ped, kind);
        }
        let mut t = title();
        afresh();
        t.table.fn_ped_set_mission_owner = set_kind as *const () as u64 - BASE;
        t.table.entity_pop_type_flags_off = 0xE8;
        t.player(HERE);
        let people: Vec<u64> = (0..HELD_AT_MOST + 4).map(|i| t.make(Kind::Ped, at(100.0 + i as f32))).collect();
        people.iter().for_each(|ped| (fake_title::set_kind(*ped, 4), fake_title::set_model(*ped, 14)).0);
        // The first four are not to be held: two are kept by the title already, two it is still making.
        people[..2].iter().for_each(|ped| fake_title::set_kind(*ped, 7));
        people[2..4].iter().for_each(|ped| fake_title::take_parts(*ped));
        let map = people.iter().map(|ped| (fake_title::number(*ped), (false, *ped, fake_title::number(*ped))));
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(map.collect());
        let numbers: Vec<u32> = people.iter().map(|ped| fake_title::number(*ped)).collect();
        crate::coop::leonida_heard_pins(FRIEND, &numbers);
        crate::coop::leonida_heard_pins(FRIEND + 1, &numbers);
        pinned().theirs = crate::coop::leonida_pins_of_the_others();
        hold_for_the_guests(BASE, &t.table, HERE);
        let kinds: Vec<u32> = people.iter().map(|ped| u32::from(read_entity_pop_type(*ped, &t.table))).collect();
        assert_eq!(kinds[..4], [7, 7, 4, 4], "left as they are");
        assert_eq!(kinds[4..].iter().filter(|kind| **kind == 6).count(), HELD_AT_MOST, "{kinds:?}");
        let_go_of_the_guests(BASE, &t.table);
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        afresh();
    }

    /// Not a test: how long it takes with two hundred people around and three hundred vehicles, in the tests' build.
    #[test]
    #[ignore = "a measure"]
    fn how_long_it_takes_with_a_street_around() {
        let (t, who) = street();
        afresh();
        let mut slots: Vec<CoopWorldSyncSlot> = Vec::new();
        for i in 0..500u32 {
            let place = [HERE[0] + (i % 20) as f32 * 3.0, HERE[1] + (i / 20) as f32 * 2.0, HERE[2]];
            let mut one = leonida_streets_tests::slot(100 + i, place);
            one.is_veh = i >= 200;
            one.ent_ptr = t.make(if one.is_veh { Kind::Vehicle } else { Kind::Ped }, place);
            slots.push(one);
        }
        let here = who_is_here(BASE, &t.table, who[0], &[(FRIEND, who[1])], Some(&slots));
        note_aim(HERE, at(30.0), 1_000);
        let took = |turns: u64| {
            let began = Instant::now();
            (0..turns).for_each(|i| find_pinned(BASE, &t.table, &here, Some(&slots), 1_000 + i));
            began.elapsed().as_micros() / u128::from(turns)
        };
        println!("{} people within 60 m, 300 vehicles: {} us an update", here.people.len(), took(120));
        afresh();
    }

    /// The host's list has them no more: who counts stays for ten seconds, the others go at once.
    #[test]
    fn who_counts_does_not_go_with_the_next_list() {
        let _t = title();
        afresh();
        let now = Instant::now();
        let mut slots = [slot(0x20_0000), slot(0x20_0200)];
        slots[1].net_id = 78;
        let goes = |s: &CoopWorldSyncSlot| !should_keep_world_sync_slot(now.saturating_duration_since(s.last_rx_instant).as_secs_f32());
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        pinned().all = vec![77];
        crate::coop::leonida_named_for_tests(&[], &[]);
        keep_what_is_named(&mut slots, now);
        assert_eq!([goes(&slots[0]), goes(&slots[1])], [false, true]);
        assert!(!stays_though_unnamed(77, false, hook_monotonic_ms() + PINNED_FOR_MS));
        assert!(stays_though_unnamed(77, false, hook_monotonic_ms()));
        // Named again, and unnamed: ten seconds more.
        assert!(!stays_though_unnamed(77, true, 0) && stays_though_unnamed(77, false, hook_monotonic_ms() + 50_000));
        // The host's game stands still: nothing comes at all.
        pinned().unnamed.clear();
        slots.iter_mut().for_each(|s| s.last_rx_instant = now.checked_sub(Duration::from_secs(60)).unwrap());
        keep_the_pinned(&mut slots, now, 1_000);
        assert_eq!([goes(&slots[0]), goes(&slots[1])], [false, true]);
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_forget_named_for_tests();
        afresh();
    }
}
