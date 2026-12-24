// Another bottle for the character of a friend who throws one after the other: included into `hook.rs`. Written for Leonida.
//
// A character that stands for a friend gets the weapon their player says they hold when that is another than before
// (`sync_coop_peer_weapon`), and is not looked at again. With a gun that is enough. A thing to throw leaves the hand, and
// their player, who has more of them, says they hold the same one still. The character has as many as there is room for in
// its pockets (999 are asked for, and the title puts in what goes in), and throws one each time: once they were used up, or
// it had put them away, it threw with an empty hand for good. So whoever says they hold one is looked at: a character that
// stands on its feet without one for a moment gets another. That it is one of the friend's is not said by it: what flies is shown from
// their word (`leonida_thrown.rs`), and what the character throws itself goes at once.

/// It has none for so long, in ms: the arm swings through after the last one left it.
const WITHOUT_MS: u64 = 500;
/// The title takes its time to give one: it is not asked again sooner, and each time later than before, up to so many times
/// as long. Where it gives none it is not asked for ever at that pace.
const GIVEN_AGAIN_MS: u64 = 1_500;
const LATER_MOST: u8 = 8;
/// One that has it by the title's word and nothing in its hand is given what to throw so often at the most: where the title
/// keeps the hands empty, in the water or on a ladder, nothing helps.
const FILLED_MOST: u8 = 3;

/// A character without what their player says they hold to throw.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Without {
    peer: u32,
    ped: u64,
    weapon: u32,
    lacks: Lacks,
    /// When it is given another, and how often it was.
    due_ms: u64,
    given: u8,
    /// How often it was given what to throw, of those: whatever was in vain before does not count for that.
    filled: u8,
}

static WITHOUT: Mutex<Vec<Without>> = Mutex::new(Vec::new());

/// What a character lacks of the weapon `weapon` it is to throw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lacks {
    Nothing,
    /// It has none left.
    One,
    /// It has one, and has chosen something else, or nothing.
    TheHand,
    /// It has chosen it, and there is nothing in its hand: what it has is empty.
    WhatToThrow,
}

fn lacks(base: u64, rvas: &RvaTable, ped: u64, weapon: u32) -> Lacks {
    if rvas.fn_has_ped_got_weapon == 0 || rvas.fn_get_selected_ped_weapon == 0 {
        return Lacks::Nothing;
    }
    if !has_ped_got_weapon_native(base, rvas, ped, weapon) {
        return Lacks::One;
    }
    // SAFETY: the title's own look-up, as the engine makes it for the weapon a friend is given.
    let chosen: extern "system" fn(u64) -> u32 = unsafe { std::mem::transmute((base + rvas.fn_get_selected_ped_weapon) as usize) };
    if chosen(ped) != weapon {
        Lacks::TheHand
    } else if rvas.fn_get_ped_held_weapon_obj != 0 && held_weapon_object(base, rvas, ped).is_none() {
        Lacks::WhatToThrow
    } else {
        Lacks::Nothing
    }
}

/// As many more of `weapon` as the title lets a character have.
fn fill_up(base: u64, rvas: &RvaTable, ped: u64, weapon: u32) {
    if rvas.fn_inv_add_weapon_ammo == 0 {
        return;
    }
    let reason = [rvas.give_loadout_reason, rvas.weapon_add_reason, rvas.add_item_reason].into_iter().find(|r| *r != 0).unwrap_or(0);
    for of in [rvas.fn_get_ped_inv_alt, rvas.fn_get_ped_inventory].into_iter().filter(|of| *of != 0) {
        // SAFETY: the title's own look-up of a character's pockets by its number, and its own way to put something in, as
        // `add_weapon_via_wep_inv` calls both.
        let (pockets, add): (extern "system" fn(u32) -> u64, extern "system" fn(u64, *mut u32, u32, i64, u32)) =
            unsafe { (std::mem::transmute((base + of) as usize), std::mem::transmute((base + rvas.fn_inv_add_weapon_ammo) as usize)) };
        let pockets = pockets(entity_number(rvas, ped));
        if pockets > 0x10000 {
            let mut told = 0u32;
            add(pockets + 0x190, &mut told, weapon, 999, reason);
            return;
        }
    }
}

/// Once an update for each friend who says they hold `weapon`, which their character `ped` was given: another one, if it is
/// something to throw and the character has none any more. `stands`: it is on its feet, and in no vehicle.
fn another_to_throw(base: u64, rvas: &RvaTable, (peer, ped): (u32, u64), weapon: u32, stands: bool, now_ms: u64) {
    let mut all = WITHOUT.lock().unwrap_or_else(|e| e.into_inner());
    let is_to_be_seen_to = stands && thrown_are_shared() && is_to_throw(base, rvas, weapon) && can_be_given_parts(base, rvas, ped);
    let lack = if is_to_be_seen_to { lacks(base, rvas, ped, weapon) } else { Lacks::Nothing };
    if lack == Lacks::Nothing || draws_one_back(base, rvas, ped) {
        all.retain(|w| w.peer != peer);
        return;
    }
    let Some(is) = all.iter_mut().find(|w| (w.peer, w.ped, w.weapon) == (peer, ped, weapon)) else {
        all.retain(|w| w.peer != peer);
        all.push(Without { peer, ped, weapon, lacks: lack, due_ms: now_ms + WITHOUT_MS, given: 0, filled: 0 });
        return;
    };
    // (The one that was asked for is there: it is taken in the hand at once.)
    let is_there = std::mem::replace(&mut is.lacks, lack) == Lacks::One && lack == Lacks::TheHand;
    if now_ms < is.due_ms && !is_there {
        return;
    }
    if lack == Lacks::WhatToThrow {
        if is.filled >= FILLED_MOST {
            return;
        }
        is.filled += 1;
    }
    is.given = is.given.saturating_add(1);
    is.due_ms = now_ms + GIVEN_AGAIN_MS * u64::from(is.given.min(LATER_MOST));
    let is_told = is.given.is_power_of_two();
    drop(all);
    if lack == Lacks::WhatToThrow {
        fill_up(base, rvas, ped, weapon);
    }
    // (That it was given this one a moment ago does not count: that one is thrown.)
    COOP_PEER_WEP_GRANT_SENT.lock().unwrap_or_else(|e| e.into_inner()).retain(|g| (g.0, g.1) != (ped, weapon));
    let took = sync_coop_peer_weapon(base, rvas, ped, weapon).is_some();
    if !is_told {
        return;
    }
    let why = match lack {
        Lacks::One => "it had none left",
        Lacks::WhatToThrow => "its hand was empty",
        _ if is_there => "the one it was given is there",
        _ => "it had put it away",
    };
    let how = if took { "in its hand at once" } else { "asked of the title" };
    tracing::info!(target: "leonida_coop::meter", "online: the character of player {peer} gets another {weapon:#x} to throw: {why}; {how}");
}

/// Whether its arm is drawn back with one: it is in the title's list by then, and no more what it holds.
fn draws_one_back(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    let me = title_word(base, rvas, rvas.ped_pool, ped);
    me.is_some() && all_that_is_thrown(base, rvas).iter().any(|(f, marks)| Some(f.by) == me && marks & (IS_OUT | IS_OVER) == 0)
}

/// The session is over.
fn forget_who_is_without() {
    WITHOUT.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod leonida_another_tests {
    use super::fake_air::{draws_back, is_over, sky};
    use super::fake_title::{BASE, Kind, Title, title};
    use super::leonida_thrown_tests::{BOTTLE, PISTOL, with_weapons};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const FRIEND: u32 = 7;

    /// What the character has: how many bottles, whether it has the gun, and what it has chosen. The title gives a weapon
    /// that was asked for a few looks later.
    struct Pockets {
        /// The title still says that it has the weapon, without one of them left.
        empty: bool,
        bottles: u32,
        gun: bool,
        chosen: u32,
        comes_in: u32,
        given: u32,
    }

    static POCKETS: Mutex<Pockets> = Mutex::new(Pockets { empty: false, bottles: 0, gun: false, chosen: 0, comes_in: 0, given: 0 });

    fn pockets() -> std::sync::MutexGuard<'static, Pockets> {
        POCKETS.lock().unwrap_or_else(|e| e.into_inner())
    }

    extern "system" fn has(_ped: u64, weapon: u32) -> u64 {
        let p = pockets();
        if weapon == BOTTLE && (p.bottles > 0 || p.empty) || weapon == PISTOL && p.gun { 0x20_0000 } else { 0 }
    }

    extern "system" fn chosen(_ped: u64) -> u32 {
        pockets().chosen
    }

    extern "system" fn takes_in_hand(_ped: u64, weapon: u32, _: u8, _: i32, _: u8, _: u8, _: u32) {
        let mut p = pockets();
        if weapon != BOTTLE || p.bottles > 0 {
            p.chosen = weapon;
        }
    }

    extern "system" fn pockets_of(_number: u32) -> u64 {
        static ALL: OnceLock<u64> = OnceLock::new();
        *ALL.get_or_init(|| Box::leak(vec![0u64; 0x800].into_boxed_slice()).as_ptr() as u64)
    }

    extern "system" fn gives(_: u64, told: *mut u32, _: *const trainer::WeaponAddDesc, _: *const trainer::InvZeroCallback) {
        // SAFETY: the engine's own word for it.
        unsafe { *told = 0x1_0000 | 0x100 };
        let mut p = pockets();
        (p.comes_in, p.given) = (4, p.given + 1);
    }

    extern "system" fn fills(_: u64, _: *mut u32, weapon: u32, _: i64, _: u32) {
        assert_eq!(weapon, BOTTLE);
        let mut p = pockets();
        (p.bottles, p.empty, p.given) = (p.bottles + 1, false, p.given + 1);
    }

    /// What is in the hand: with a bottle chosen, one if there is any.
    extern "system" fn in_the_hand(_: *const trainer::ScriptHandle) -> u64 {
        let p = pockets();
        if p.chosen == BOTTLE && p.bottles > 0 { 0x20_0000 } else { 0 }
    }

    /// The friend's character is there with a bottle in its hand.
    fn friend() -> (Title, RvaTable, u64) {
        let mut t = title();
        sky(&mut t);
        let mut table = with_weapons(&t.table);
        let of = |f: *const ()| f as u64 - BASE;
        table.fn_has_ped_got_weapon = of(has as *const ());
        table.fn_get_selected_ped_weapon = of(chosen as *const ());
        table.fn_equip_ped_weapon = of(takes_in_hand as *const ());
        table.fn_get_ped_inventory = of(pockets_of as *const ());
        table.fn_inv_add_weapon = of(gives as *const ());
        table.weapon_unarmed_human = 0xFA57;
        let ped = t.make(Kind::Ped, HERE);
        *pockets() = Pockets { empty: false, bottles: 1, gun: true, chosen: BOTTLE, comes_in: 0, given: 0 };
        forget_who_is_without();
        COOP_PEER_WEP_GRANT_SENT.lock().unwrap_or_else(|e| e.into_inner()).clear();
        (t, table, ped)
    }

    /// `for_ms` of a friend who says they hold `weapon`. When the character had it in its hand again.
    fn goes_on(table: &RvaTable, ped: u64, weapon: u32, stands: bool, from_ms: u64, for_ms: u64) -> Option<u64> {
        let mut since = None;
        for now_ms in (from_ms..from_ms + for_ms).step_by(16) {
            another_to_throw(BASE, table, (FRIEND, ped), weapon, stands, now_ms);
            let mut p = pockets();
            if p.comes_in > 0 {
                p.comes_in -= 1;
                p.bottles += u32::from(p.comes_in == 0);
            }
            let is = p.chosen == weapon && (weapon != BOTTLE || p.bottles > 0);
            since = if is { since.or(Some(now_ms - from_ms)) } else { None };
        }
        since
    }

    fn throws_the_last() {
        let mut p = pockets();
        (p.bottles, p.chosen) = (p.bottles - 1, 0xFA57);
    }

    /// Three throws one after the other, with the same bottle said all the time: the hand was empty from the second on.
    #[test]
    fn who_throws_one_after_the_other_has_another_in_their_hand_each_time() {
        let (_t, table, ped) = friend();
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 1_000, 2_000), Some(0));
        assert_eq!(pockets().given, 0, "it has one");
        for i in 1..=3u32 {
            throws_the_last();
            let again = goes_on(&table, ped, BOTTLE, true, 10_000 * u64::from(i), 4_000);
            assert!(again.is_some_and(|ms| (WITHOUT_MS..800).contains(&ms)), "throw {i}: {again:?} ms");
            assert_eq!(pockets().given, i, "one for each");
        }
        // One it has and put away is taken in the hand again, and none is given.
        pockets().chosen = 0xFA57;
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 50_000, 1_000), Some(WITHOUT_MS + 12));
        assert_eq!(pockets().given, 3);
    }

    /// The title says that it has the weapon, and its hand is empty: it is given what to throw. Where that does not help it is
    /// not tried for ever.
    #[test]
    fn an_empty_hand_is_filled() {
        let (t, mut table, ped) = friend();
        table.fn_get_ped_held_weapon_obj = in_the_hand as *const () as u64 - BASE;
        table.fn_get_script_handle_for_entity = t.table.fn_get_script_handle_for_entity;
        table.fn_inv_add_weapon_ammo = fills as *const () as u64 - BASE;
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 1_000, 2_000), Some(0));
        *pockets() = Pockets { empty: true, bottles: 0, gun: false, chosen: BOTTLE, comes_in: 0, given: 0 };
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 10_000, 2_000), Some(WITHOUT_MS + 12));
        assert_eq!(pockets().given, 1);
        extern "system" fn helps_not(_: u64, _: *mut u32, _: u32, _: i64, _: u32) {
            pockets().given += 1;
        }
        table.fn_inv_add_weapon_ammo = helps_not as *const () as u64 - BASE;
        *pockets() = Pockets { empty: true, bottles: 0, gun: false, chosen: BOTTLE, comes_in: 0, given: 0 };
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 20_000, 30_000), None);
        assert_eq!(pockets().given, u32::from(FILLED_MOST));
    }

    /// On a ladder it takes nothing in its hand, however often it is told to; on its feet again with an empty hand it is given
    /// what to throw all the same.
    #[test]
    fn a_hand_that_took_nothing_for_a_while_is_filled_after() {
        extern "system" fn takes_nothing(_ped: u64, _weapon: u32, _: u8, _: i32, _: u8, _: u8, _: u32) {}
        let (t, mut table, ped) = friend();
        table.fn_get_ped_held_weapon_obj = in_the_hand as *const () as u64 - BASE;
        table.fn_get_script_handle_for_entity = t.table.fn_get_script_handle_for_entity;
        table.fn_inv_add_weapon_ammo = fills as *const () as u64 - BASE;
        table.fn_equip_ped_weapon = takes_nothing as *const () as u64 - BASE;
        *pockets() = Pockets { empty: true, bottles: 0, gun: false, chosen: 0xFA57, comes_in: 0, given: 0 };
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 1_000, 15_000), None);
        let tried = WITHOUT.lock().unwrap()[0];
        assert!(tried.given >= FILLED_MOST && tried.lacks == Lacks::TheHand && pockets().given == 0, "{tried:?}");
        pockets().chosen = BOTTLE;
        assert!(goes_on(&table, ped, BOTTLE, true, 16_000, 15_000).is_some());
        assert_eq!(pockets().given, 1);
        forget_who_is_without();
    }

    /// The title gives none, for whatever reason: it is asked now and then, and not at each look for the rest of the session.
    #[test]
    fn a_title_that_gives_none_is_asked_less_and_less() {
        extern "system" fn gives_none(_: u64, _: *mut u32, _: *const trainer::WeaponAddDesc, _: *const trainer::InvZeroCallback) {
            pockets().given += 1;
        }
        let (_t, mut table, ped) = friend();
        table.fn_inv_add_weapon = gives_none as *const () as u64 - BASE;
        throws_the_last();
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 1_000, 60_000), None);
        // (It is asked in two ways each time.)
        let asked = pockets().given / 2;
        assert!((5..=10).contains(&asked), "{asked}");
        forget_who_is_without();
    }

    /// Not to one who sits, lies there or draws the arm back, and nothing is given that is not to throw.
    #[test]
    fn nobody_else_is_given_anything() {
        let (t, table, ped) = friend();
        throws_the_last();
        assert_eq!(goes_on(&table, ped, BOTTLE, false, 1_000, 5_000), None, "in a car");
        let arm = draws_back(t.make(Kind::Object, HERE), title_word(BASE, &table, table.ped_pool, ped).unwrap(), BOTTLE);
        assert_eq!(goes_on(&table, ped, BOTTLE, true, 10_000, 5_000), None, "the arm is drawn back");
        assert_eq!(pockets().given, 0);
        is_over(arm);
        assert!(goes_on(&table, ped, BOTTLE, true, 20_000, 3_000).is_some());
        // The gun goes the way it always did.
        *pockets() = Pockets { empty: false, bottles: 0, gun: false, chosen: 0xFA57, comes_in: 0, given: 0 };
        assert_eq!(goes_on(&table, ped, PISTOL, true, 30_000, 5_000), None);
        assert_eq!(pockets().given, 0);
        forget_who_is_without();
    }
}
