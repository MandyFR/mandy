// Those of the title's own characters a guest keeps while the streets are the host's: included into `hook.rs`. Written for
// Leonida.
//
// The title knows some people by name, wherever they are: who stands behind the counter of a shop, for one. It makes them
// itself by their hours, calls them persistent characters, and its scripts ask for them by that name: without this one there
// is nobody to buy from. They belong to no script and have the sort (4) of whoever sits on a bench. So a guest's game took
// them for passers-by of its own streets, had them taken away three times and kept them out of sight and frozen from then on
// (`leonida_made.rs`), and set the host's copy of the same one in their place, whom no script here knows.
//
// - A persistent character on foot stays, seen and left to the title ([`stays_by_name`]).
// - The host's copy of one who is here by the title's own doing is not made, and one that is there goes
//   ([`is_here_by_name`], [`make_way_for_the_named`]): there is one behind the counter, and it is the one that sells.
//
// Each game has its own then, as each has its own money and its own shops: what is done to one here is not told.
// `LEONIDA_ONLINE_OWN_CHARACTERS=0`: they go with the guest's streets, as before.

/// `(an entity's number)`: the persistent character it stands for, 0 if none. Of a number that is nobody's it says 0.
const CHARACTER_OF: PrologueKey<34> = PrologueKey::new("persistent_character_of", 0x63ea_221e_7fff_071e);

/// The host's copy of one of ours is within this of it: they go up and down behind their counter. One that is here already
/// goes at the same distance; it comes again only when ours went or is farther than the second.
const THE_SAME_ONE_M: [f32; 2] = [8.0, 12.0];
const NAMED_SAID_MS: u64 = 10_000;

/// One who stays: the entity, its number and its model.
type Named = (u64, u32, u64);

#[derive(Debug, Default)]
struct NamedHere {
    all: Vec<Named>,
    /// The host's, by their number, for whom one of ours is here.
    instead: std::collections::BTreeSet<u32>,
    said: (usize, u64),
}

static NAMED_HERE: Mutex<Option<NamedHere>> = Mutex::new(None);

fn named_here() -> std::sync::MutexGuard<'static, Option<NamedHere>> {
    NAMED_HERE.lock().unwrap_or_else(|e| e.into_inner())
}

fn own_characters_stay() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_OWN_CHARACTERS")
}

fn character_of(base: u64, rvas: &RvaTable, number: u32) -> u64 {
    type CharacterOf = extern "system" fn(u32) -> u64;
    let find = || {
        let at = (base + Some(rvas.leonida_rva(CHARACTER_OF.name)).filter(|rva| *rva != 0)?) as usize;
        let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| CHARACTER_OF.matches(&code));
        if !known {
            tracing::warn!("online: {}: other code there; who stands in a shop goes with the guest's own streets", CHARACTER_OF.name);
        }
        // SAFETY: the title's own look-up, its first bytes just compared; or a function of the tests.
        known.then(|| unsafe { std::mem::transmute::<usize, CharacterOf>(at) })
    };
    #[cfg(not(test))]
    let of = {
        static FOUND: OnceLock<Option<CharacterOf>> = OnceLock::new();
        *FOUND.get_or_init(find)
    };
    #[cfg(test)]
    let of = find();
    of.filter(|_| number != 0).map_or(0, |of| of(number))
}

/// Whether somebody of this game's own streets stays, for the title has them by name. (Not who rides: they would sit in
/// nothing once their car is gone.)
fn stays_by_name(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    own_characters_stay()
        && !made_here(rvas, ped)
        && character_of(base, rvas, entity_number(rvas, ped)) > 0x10000
        && read_ped_vehicle_ptr(base, rvas, ped).is_none()
        // (Dead, they sell nothing: the host's is there instead.)
        && !is_ped_dead_safe(base, rvas, ped)
}

/// Now and then, while the streets are the host's: who of `around` stays.
fn note_the_named(base: u64, rvas: &RvaTable, around: impl Iterator<Item = u64>, now_ms: u64) {
    let all: Vec<Named> = around
        .filter(|ped| stays_by_name(base, rvas, *ped))
        .map(|ped| (ped, entity_number(rvas, ped), read_entity_model_hash64(ped)))
        .collect();
    let mut here = named_here();
    let here = here.get_or_insert_default();
    let (said, ms) = here.said;
    if said != all.len() && now_ms.saturating_sub(ms) >= NAMED_SAID_MS {
        tracing::info!("online: {} of this game's own characters around stay here, as who keeps a shop does", all.len());
        here.said = (all.len(), now_ms);
    }
    here.all = all;
}

/// The streets are the guest's own again, or the session is over.
fn forget_the_named() {
    *named_here() = None;
}

/// Whether the host's `slot` is somebody who is here by the title's own doing.
fn is_here_by_name(slot: &CoopWorldSyncSlot) -> bool {
    !slot.is_veh && !slot.is_mission && named_here().as_ref().is_some_and(|here| here.instead.contains(&slot.net_id))
}

/// Now and then: which of the host's are here by name, each of ours for one of them, the nearest. Those of the host's copies
/// that go for it.
fn make_way_for_the_named(base: u64, rvas: &RvaTable, slots: &mut [CoopWorldSyncSlot]) -> Vec<u64> {
    let mut here = named_here();
    let Some(here) = here.as_mut() else { return Vec::new() };
    let before = std::mem::take(&mut here.instead);
    for (ped, number, model) in &here.all {
        if !still_stands(base, rvas, *ped, *number) {
            continue;
        }
        let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(*ped, rvas) else { continue };
        let is = |s: &&CoopWorldSyncSlot| {
            let within = THE_SAME_ONE_M[usize::from(before.contains(&s.net_id))];
            !s.is_veh && !s.is_mission && s.model_hash == *model && !here.instead.contains(&s.net_id) && near(s.target_pos, at, within)
        };
        // (Who was it stays it, though another one of that model comes by.)
        let one = slots.iter().filter(is).min_by(|a, b| {
            let off = |s: &CoopWorldSyncSlot| (!before.contains(&s.net_id), dist3m(s.target_pos, at));
            let (a, b) = (off(a), off(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        if let Some(one) = one {
            here.instead.insert(one.net_id);
        }
    }
    // (Nor is one made that was asked for already.)
    here.instead.difference(&before).for_each(|net_id| crate::creation::cancel(coop_world_sync_spawn_key(*net_id)));
    let goes = |s: &&mut CoopWorldSyncSlot| {
        s.ent_ptr > 0x10000 && !s.is_veh && here.instead.contains(&s.net_id) && !is_held(s.ent_ptr)
    };
    slots
        .iter_mut()
        .filter(goes)
        .map(|s| {
            host_thing_went(false, s.net_id, crate::meter::Why::Anew);
            std::mem::take(&mut s.ent_ptr)
        })
        .collect()
}

#[cfg(test)]
mod leonida_own_characters_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const CLERK: u64 = 0x77;

    static NAMED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    extern "system" fn of(number: u32) -> u64 {
        if NAMED.lock().unwrap().contains(&number) { 0x20_0000 } else { 0 }
    }

    fn at(x: f32) -> [f32; 3] {
        [HERE[0] + x, HERE[1], HERE[2]]
    }

    fn said(net_id: u32, x: f32, model: u64) -> CoopWorldSyncSlot {
        CoopWorldSyncSlot { is_veh: false, model_hash: model, ..leonida_streets_tests::slot(net_id, at(x)) }
    }

    /// `LEONIDA_TITLE_EXE`: the title's own program, whose code is compared and not kept.
    #[test]
    fn the_title_has_the_look_up_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let code = place_hook_tests::bytes_in_file::<34>(&file, RvaTable::leonida_embedded().leonida_rva(CHARACTER_OF.name));
        assert!(code.is_some_and(|code| CHARACTER_OF.matches(&code)));
    }

    /// A guest in a shop, the host beside them: who stands behind the counter stays in sight, and a passer-by goes. As it was
    /// both went.
    #[test]
    fn who_keeps_a_shop_stays_while_the_streets_are_the_hosts() {
        let mut t = title();
        t.table.leonida_set_rva(CHARACTER_OF.name, of as *const () as u64 - BASE);
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        let me = t.player(HERE);
        let goes = |stays: bool| {
            if !stays {
                SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_OWN_CHARACTERS"));
            }
            let [clerk, passer_by] = [6.0, 9.0].map(|x| t.make(Kind::Ped, at(x)));
            [clerk, passer_by].iter().for_each(|ped| fake_title::set_kind(*ped, 4));
            *NAMED.lock().unwrap() = vec![fake_title::number(clerk)];
            t.did();
            take_own_streets_away(BASE, &t.table, 8, me, 0, 0, HERE, &[], 0);
            let gone = t.deleted();
            SAY_NO.with_borrow_mut(Vec::clear);
            [clerk, passer_by].iter().filter(|p| t.live(**p)).for_each(|ped| fake_title::remove(*ped));
            ASKED.lock().unwrap().clear();
            [gone.contains(&clerk), gone.contains(&passer_by)]
        };
        assert_eq!(goes(true), [false, true]);
        assert_eq!(goes(false), [true, true], "as it was");
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        forget_the_named();
    }

    /// The host's copy of the same one is not beside them, a customer who looks the same is, and it is the host's again once
    /// ours is gone.
    #[test]
    fn there_is_one_behind_the_counter() {
        let mut t = title();
        t.table.leonida_set_rva(CHARACTER_OF.name, of as *const () as u64 - BASE);
        let clerk = t.make(Kind::Ped, at(6.0));
        fake_title::set_model(clerk, CLERK);
        let model = read_entity_model_hash64(clerk);
        *NAMED.lock().unwrap() = vec![fake_title::number(clerk)];
        let copy = t.make(Kind::Ped, at(6.5));
        let mut slots = [said(1, 6.5, model), said(2, 9.0, model), said(3, 6.0, model + 1), said(4, 40.0, model)];
        slots[0].ent_ptr = copy;
        note_the_named(BASE, &t.table, [clerk].into_iter(), 20_000);
        assert_eq!(make_way_for_the_named(BASE, &t.table, &mut slots), vec![copy]);
        assert_eq!(slots[0].ent_ptr, 0);
        assert_eq!([0, 1, 2, 3].map(|i| is_here_by_name(&slots[i])), [true, false, false, false]);
        // It goes along the counter; the other one is nearer by then, and is still somebody else.
        slots[0].target_pos = at(16.0);
        assert!(make_way_for_the_named(BASE, &t.table, &mut slots).is_empty());
        assert!(is_here_by_name(&slots[0]) && !is_here_by_name(&slots[1]));
        // Dead here, they make room for the host's, who lives.
        note_the_named(BASE, &t.table, [clerk].into_iter(), 40_000);
        make_way_for_the_named(BASE, &t.table, &mut slots);
        assert!(is_here_by_name(&slots[0]));
        let had = fake_title::health(clerk);
        fake_title::set_health_to(clerk, 0.0);
        note_the_named(BASE, &t.table, [clerk].into_iter(), 60_000);
        make_way_for_the_named(BASE, &t.table, &mut slots);
        assert!(slots.iter().all(|s| !is_here_by_name(s)));
        fake_title::set_health_to(clerk, had);
        note_the_named(BASE, &t.table, [clerk].into_iter(), 80_000);
        make_way_for_the_named(BASE, &t.table, &mut slots);
        fake_title::remove(clerk);
        make_way_for_the_named(BASE, &t.table, &mut slots);
        assert!(slots.iter().all(|s| !is_here_by_name(s)));
        forget_the_named();
    }
}
