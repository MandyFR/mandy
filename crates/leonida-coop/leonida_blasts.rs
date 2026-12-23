// Explosions, fire and smoke between two players: who is hurt by them, and where that is found. Included into `hook.rs`.
// Written for Leonida.
//
// What a player throws bursts and burns in each game, at the same place. The thrower's PC used to find the harm on the
// character that stands there for the friend, and sent it as a hit: who stood in flames there burned at home, where
// there may have been none, or where they had long stepped out of them. A round is found on the shooter's PC, for they
// aim; nobody aims a fire. So with these a player is hurt by what is there in their own game, where they truly are, by
// their own title, once:
// - what stands here for a friend is spared by all of it, and nothing of it is sent ([`spare_from_blasts`],
//   [`is_theirs_to_find`]);
// - a friend's explosion here hurts this player, and a friend's rounds here still do not ([`may_blast_between_players`]).
//
// `LEONIDA_ONLINE_BLASTS=0`: as before.

/// Whether each player finds on their own PC what an explosion or a fire does to them.
fn blasts_are_found_at_home() -> bool {
    static AT_HOME: OnceLock<bool> = OnceLock::new();
    *AT_HOME.get_or_init(|| std::env::var("LEONIDA_ONLINE_BLASTS").map_or(true, |v| !matches!(v.trim(), "0" | "off")))
}

/// The title's kinds of harm that come of an explosion, of fire, and of smoke or gas.
const BY_BLAST: [u32; 3] = [7, 8, 15];

/// Whether a weapon hurts by exploding, burning or its smoke. `weapon_info`: as the title keeps it.
fn hurts_by_blast(weapon_info: u64) -> bool {
    read_weapon_info_damage_type(weapon_info).is_some_and(|kind| BY_BLAST.contains(&kind))
}

/// [`may_hurt_between_players`] for such a weapon; `None` for every other.
fn may_blast_between_players(attacker: u64, weapon_info: u64, victim: u64, local_ped: u64, proxies: &[u64]) -> Option<bool> {
    let by_a_round = may_hurt_between_players(attacker, victim, local_ped, proxies)?;
    (blasts_are_found_at_home() && hurts_by_blast(weapon_info)).then_some(!by_a_round)
}

/// Whether what a player loses by `weapon` is theirs to find, on their own PC: it explodes, burns or smokes. Of this
/// player's own weapon: a friend's character lost it here, and it is not sent. Of a friend's: this player has lost it
/// here already, by the same explosion.
fn is_theirs_to_find(base: u64, rvas: &RvaTable, weapon: u32) -> bool {
    if !blasts_are_found_at_home() || weapon == 0 || rvas.fn_get_weapon_info == 0 {
        return false;
    }
    // SAFETY: the title's own look-up by hash, as the engine calls it each update.
    let info: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_weapon_info) as usize) };
    hurts_by_blast(info(weapon))
}

/// The title's ways to be spared: by flames, by explosions, by smoke.
const SPARED_BY_BLASTS: u32 = 1 << 1 | 1 << 6 | 1 << 9;

/// The character that stands for a friend is spared by explosions and fire here, while this player's rounds do hurt it.
/// Each update: the engine takes off what spares it twice a second.
fn spare_from_blasts(base: u64, rvas: &RvaTable, ped: u64, hurt_by_rounds: bool) {
    if !hurt_by_rounds || !blasts_are_found_at_home() || ped <= 0x10000 || rvas.fn_set_damage_proof_comp_flag == 0 {
        return;
    }
    let has = proofs_of(base, rvas, entity_number(rvas, ped));
    let now = has.and_then(|comp| trainer::safe_read::<u32>((comp + 0x10) as usize)).unwrap_or(0);
    let wanting = SPARED_BY_BLASTS & !now;
    if wanting == 0 || (has.is_none() && rvas.fn_get_or_create_damage_proof_comp == 0) {
        return;
    }
    // SAFETY: the title's own calls, as `call_damage_proof` makes them.
    let (get_or_create, set): (extern "system" fn(u64) -> u64, extern "system" fn(u64, u32, u8)) = unsafe {
        (
            std::mem::transmute((base + rvas.fn_get_or_create_damage_proof_comp) as usize),
            std::mem::transmute((base + rvas.fn_set_damage_proof_comp_flag) as usize),
        )
    };
    let comp = has.unwrap_or_else(|| get_or_create(ped));
    if comp > 0x10000 {
        (0..32u32).filter(|bit| wanting & (1 << bit) != 0).for_each(|bit| set(comp, bit, 1));
    }
}

/// An explosion of the title's by where it is kept and when it was born: the next one takes the place of one that is
/// over, and was taken for the same, for eight seconds, and told to nobody.
fn blast_id(reader: &mut trainer::FastSafeReader, blast: u64) -> u64 {
    /// When it was born, by the title's clock.
    const BORN: u64 = 0x1A68;
    let born = reader.read::<u32>((blast + BORN) as usize).unwrap_or(0);
    blast ^ u64::from(born).rotate_left(40)
}

/// The characters that stand for the others here, by address, for what the title does in their name.
static STAND_FOR_THE_OTHERS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];

fn note_who_stands_for_the_others(characters: impl Iterator<Item = u64>) {
    let mut all = characters.filter(|c| *c > 0x10000);
    STAND_FOR_THE_OTHERS.iter().for_each(|slot| slot.store(all.next().unwrap_or(0), Ordering::Release));
}

/// Looks at who made an explosion just seen. Whether it is a friend's, who told of it or will.
fn is_a_friends_blast(base: u64, rvas: &RvaTable, reader: &mut trainer::FastSafeReader, blast: u64, at: [f32; 3]) -> bool {
    /// Who made it.
    const BY: u64 = 0x08;
    let by = reader.read::<u64>((blast + BY) as usize).unwrap_or(0);
    if by <= 0x10000 {
        return false;
    }
    if Some(by) == read_local_ped(base, rvas) {
        crate::coop::leonida_blast_is_mine(at);
        note_a_blast_of_mine(at, hook_monotonic_ms());
        return false;
    }
    STAND_FOR_THE_OTHERS.iter().any(|c| c.load(Ordering::Acquire) == by)
}

#[cfg(test)]
mod leonida_blasts_tests {
    use super::fake_title::{Kind, proofs, set_proofs, title};
    use super::*;

    /// What the title keeps of a weapon, as far as the kind of its harm is looked for.
    struct Weapon {
        info: Box<[u64; 0x24]>,
        _modes: Box<[u64; 1]>,
        _mode: Box<[u64; 3]>,
        _harm: Box<[u64; 4]>,
    }

    fn weapon(kind: u32) -> Weapon {
        let mut harm = Box::new([0u64; 4]);
        harm[3] = u64::from(kind) << 32;
        let mode = Box::new([0, 0, harm.as_ptr() as u64]);
        let modes = Box::new([mode.as_ptr() as u64]);
        let mut info = Box::new([0u64; 0x24]);
        info[0x110 / 8] = modes.as_ptr() as u64;
        info[0x118 / 8] = 1;
        Weapon { info, _modes: modes, _mode: mode, _harm: harm }
    }

    /// With the shooting on: a round is found on the shooter's PC and an explosion on the PC of who stands in it.
    #[test]
    fn a_blast_hurts_at_home_and_a_round_where_it_was_fired() {
        let [me, friend, passer_by] = [0x10_0000, 0x20_0000, 0x30_0000];
        let there = [friend, 0, 0];
        for kind in BY_BLAST {
            let w = weapon(kind);
            let may = |by, whom| may_blast_between_players(by, w.info.as_ptr() as u64, whom, me, &there);
            assert_eq!(may(me, friend), Some(false), "{kind}: my fire does nothing to who stands here for them");
            assert_eq!(may(friend, me), Some(true), "{kind}: theirs burns me here, where I see it");
            for (by, whom) in [(me, passer_by), (passer_by, me), (friend, passer_by), (me, me), (0, me)] {
                assert_eq!(may(by, whom), None);
            }
        }
        for kind in [2, 4, 5, 6] {
            let w = weapon(kind);
            assert_eq!(may_blast_between_players(me, w.info.as_ptr() as u64, friend, me, &there), None, "{kind}: a round, a blow");
        }
        assert_eq!(may_blast_between_players(me, 0, friend, me, &there), None, "with nothing");
    }

    /// The title asks before it takes a life. In a session with the shooting on:
    #[test]
    fn the_title_is_answered_by_where_the_harm_is_found() {
        let t = title();
        let (me, friend) = (t.player([0.0; 3]), t.make(Kind::Ped, [10.0, 0.0, 0.0]));
        crate::coop::host_lobby(0, "BlastHost").expect("a session");
        crate::coop::set_friendly_fire(true);
        update_coop_pvp_ped_table(me, &[friend]);
        let (fire, gun) = (weapon(8), weapon(4));
        let asks = |by, with: &Weapon, whom| can_attacker_damage_victim_detour(by, with.info.as_ptr() as u64, whom);
        let burns = [asks(friend, &fire, me), asks(me, &fire, friend)];
        let shot = [asks(friend, &gun, me), asks(me, &gun, friend)];
        clear_coop_pvp_ped_table();
        crate::coop::leave_lobby();
        assert_eq!(burns, [1, 0], "their fire burns me, mine does nothing to who stands here for them");
        assert_eq!(shot, [0, 1], "a round is the other way round");
    }

    #[test]
    fn a_friends_character_is_spared_by_fire_and_not_by_rounds() {
        let t = title();
        let friend = t.make(Kind::Ped, [10.0, 0.0, 0.0]);
        spare_from_blasts(super::fake_title::BASE, &t.table, friend, true);
        assert_eq!(proofs(friend), SPARED_BY_BLASTS);
        assert_eq!(proofs(friend) & 1, 0, "rounds");
        // The engine takes it all off now and then: it is there again by the next update.
        set_proofs(friend, 1 << 3);
        spare_from_blasts(super::fake_title::BASE, &t.table, friend, true);
        assert_eq!(proofs(friend), SPARED_BY_BLASTS | 1 << 3, "and what was there stays");
        // With the shooting off it is spared by everything already (`call_damage_proof`).
        set_proofs(friend, 0);
        spare_from_blasts(super::fake_title::BASE, &t.table, friend, false);
        assert_eq!(proofs(friend), 0);
    }

    #[test]
    fn a_weapon_that_burns_or_explodes_sends_no_hit() {
        static WEAPONS: OnceLock<[usize; 2]> = OnceLock::new();
        extern "system" fn info(hash: u32) -> u64 {
            WEAPONS.get().unwrap()[usize::from(hash == 0xB077)] as u64
        }
        let _ = WEAPONS.set([4, 8].map(|kind| Box::leak(Box::new(weapon(kind))).info.as_ptr() as usize));
        let base = super::fake_title::BASE;
        let table = RvaTable { fn_get_weapon_info: info as *const () as u64 - base, ..RvaTable::default() };
        assert!(is_theirs_to_find(base, &table, 0xB077), "a bottle");
        assert!(!is_theirs_to_find(base, &table, 0x6370), "a pistol");
        assert!(!is_theirs_to_find(base, &table, 0));
    }

    /// The title's list of explosions, and one that is over: the next one is kept in the same place.
    #[test]
    fn an_explosion_in_the_place_of_another_is_another() {
        let mut blast = vec![0u8; 0x1B00];
        let mut slots = Box::new([0u64; 32]);
        slots[3] = blast.as_mut_ptr() as u64;
        let base = super::fake_title::BASE;
        let table = RvaTable { g_active_explosions: slots.as_ptr() as u64 - base, ..RvaTable::default() };
        let mut born = |ms: u32, x: f32| {
            blast[0x60..0x64].copy_from_slice(&x.to_le_bytes());
            blast[0x110C..0x1110].copy_from_slice(&1.0f32.to_le_bytes());
            blast[0x1A68..0x1A6C].copy_from_slice(&ms.to_le_bytes());
        };
        let _alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        COOP_SEEN_EXPLOSION_PTRS.lock().unwrap().clear();
        COOP_EXPLOSION_SCAN_SEEDED.store(true, Ordering::Release);
        let told = || COOP_SEEN_EXPLOSION_PTRS.lock().unwrap().len();
        born(1_000, 5.0);
        scan_local_active_explosions_for_coop(base, &table, [0.0; 3], 0);
        scan_local_active_explosions_for_coop(base, &table, [0.0; 3], 3);
        assert_eq!(told(), 1, "once");
        born(4_000, 9.0);
        scan_local_active_explosions_for_coop(base, &table, [0.0; 3], 180);
        assert_eq!(told(), 2, "three seconds later another one");
        // One made here in a friend's name is theirs to tell: it came back to them as this player's.
        let mut reader = trainer::FastSafeReader::new();
        let mine = |reader: &mut _, by: u64| {
            // SAFETY: the block of this test, which nothing else has.
            unsafe { ((slots[3] + 8) as *mut u64).write(by) };
            is_a_friends_blast(base, &table, reader, slots[3], [9.0, 0.0, 0.0])
        };
        note_who_stands_for_the_others([0x20_0000, 0x30_0000].into_iter());
        assert!(mine(&mut reader, 0x30_0000) && !mine(&mut reader, 0x40_0000) && !mine(&mut reader, 0));
        note_who_stands_for_the_others(std::iter::empty());
        assert!(!mine(&mut reader, 0x30_0000), "they left");
        COOP_SEEN_EXPLOSION_PTRS.lock().unwrap().clear();
        COOP_EXPLOSION_SCAN_SEEDED.store(false, Ordering::Release);
    }
}
