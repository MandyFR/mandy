// Explosions, fire and smoke between two players: who is hurt by them, and where that is found. Included into `hook.rs`.
// Written for Leonida.
//
// What a player throws bursts and burns in each game, at the same place. The thrower's PC used to find the harm on the
// character that stands there for the friend, and sent it as a hit: who stood in flames there burned at home, where
// there may have been none, or where they had long stepped out of them. A round is found on the shooter's PC, for they
// aim; nobody aims a fire. So with these a player is hurt by what is there in their own game, where they truly are, by
// their own title, once:
// - what stands here for a friend is spared by all of it, and nothing of it is sent ([`is_theirs_to_find`],
//   and `keep_character_from_harm` in `leonida_owner.rs`);
// - a friend's explosion here hurts this player, and a friend's rounds here still do not ([`may_blast_between_players`]).
//
// `LEONIDA_ONLINE_BLASTS=0`: as before.

/// Whether each player finds on their own PC what an explosion or a fire does to them.
fn blasts_are_found_at_home() -> bool {
    static AT_HOME: OnceLock<bool> = OnceLock::new();
    *AT_HOME.get_or_init(|| std::env::var("LEONIDA_ONLINE_BLASTS").map_or(true, |v| !matches!(v.trim(), "0" | "off")))
}

/// The title's kinds of harm that come of an explosion, of fire, and of smoke or gas.
const EXPLODES: u32 = 7;
const BY_BLAST: [u32; 3] = [EXPLODES, 8, 15];

/// Whether a weapon hurts by exploding, burning or its smoke. `weapon_info`: as the title keeps it.
fn hurts_by_blast(weapon_info: u64) -> bool {
    read_weapon_info_damage_type(weapon_info).is_some_and(|kind| BY_BLAST.contains(&kind))
}

/// [`may_hurt_between_players`] for such a weapon; `None` for every other. `told`: whether the friend `attacker` stands for
/// has told of an explosion where `victim` is, just now: the character fires a rocket or throws a grenade by itself too, to
/// be seen doing it, and what that one does here is nothing their player did.
fn may_blast_between_players(
    (attacker, weapon_info, victim): (u64, u64, u64),
    local_ped: u64,
    proxies: &[u64],
    told: impl FnOnce() -> bool,
) -> Option<bool> {
    let by_a_round = may_hurt_between_players(attacker, victim, local_ped, proxies)?;
    if !blasts_are_found_at_home() || !hurts_by_blast(weapon_info) {
        return None;
    }
    let explodes = read_weapon_info_damage_type(weapon_info) == Some(EXPLODES);
    Some(!by_a_round && (!explodes || told()))
}

/// The explosions this player asks for in a menu, where and when: the title notes nobody as who made them.
static ASKED_FOR: Mutex<Vec<([f32; 3], u64)>> = Mutex::new(Vec::new());
const ASKED_FOR_MS: u64 = 1_000;
const ASKED_FOR_M: f32 = 1.5;

/// This player has the title make an explosion at `at`, now, as a script does. It is theirs, and nobody else tells of it.
pub fn leonida_asks_for_a_blast(at: [f32; 3]) {
    let now_ms = hook_monotonic_ms();
    let mut all = ASKED_FOR.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|a| now_ms.saturating_sub(a.1) < ASKED_FOR_MS);
    all.push((at, now_ms));
}

/// Whether the explosion at `at`, seen just now, is one of those; each is one.
fn was_asked_for(at: [f32; 3], now_ms: u64) -> bool {
    let mut all = ASKED_FOR.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|a| now_ms.saturating_sub(a.1) < ASKED_FOR_MS);
    let its = all.iter().position(|a| length(minus(a.0, at)) <= ASKED_FOR_M);
    its.map(|i| all.swap_remove(i)).is_some()
}

/// Whether something stands for `veh`, a vehicle of this game, in the others' games: one of a street the host shares, one
/// that a player drove, one of the F4 menu. Of any other they are told nothing. Where each has streets of their own a
/// friend's explosion blew up a car here, that one was told and blew up another there, and so on through both streets.
fn others_have(veh: u64) -> bool {
    crate::coop::leonida_is_shared_vehicle(veh) || crate::share::with(|s| s.mine.owns(veh))
}

/// The explosions friends told of that were made here near this player: in whose name, and when.
static TOLD_BLASTS: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
/// One hurts for this long, within this far of it.
const TOLD_FOR_MS: u64 = 1_200;
const TOLD_WITHIN_M: f32 = 40.0;

/// A friend's explosion is about to be made here, in the name of the character that stands for them. What that character
/// has in the air goes: it would burst a second time.
fn note_a_told_blast(base: u64, rvas: &RvaTable, character: u64, at: [f32; 3]) {
    if character <= 0x10000 || !blasts_are_found_at_home() {
        return;
    }
    may_hurt_me(base, rvas, character, at);
    take_from_the_air(base, rvas, character);
    note_a_blast_of_theirs(at, hook_monotonic_ms());
    if let Some(peer) = player_of(character) {
        thrown_bursts(base, rvas, peer, at);
    }
}

/// What explodes in the name of `character` near `at` hurts this player if they stand there: its player told of it.
fn may_hurt_me(base: u64, rvas: &RvaTable, character: u64, at: [f32; 3]) {
    let me = read_local_ped(base, rvas).and_then(|ped| trainer::read_entity_basis_and_pos(ped, rvas));
    if character > 0x10000 && me.is_some_and(|(_, _, _, me)| length(minus(me, at)) <= TOLD_WITHIN_M) {
        let now_ms = hook_monotonic_ms();
        let mut told = TOLD_BLASTS.lock().unwrap_or_else(|e| e.into_inner());
        told.retain(|t| t.0 != character && now_ms.saturating_sub(t.1) < TOLD_FOR_MS);
        told.push((character, now_ms));
    }
}

// ---- One that is in two games by itself ----
//
// A pump, a bottle of gas: it stands in every game, a friend's grenade is made in every game, and it blows up in each. The
// friend tells of theirs all the same, for it may not have blown up here. There were two then, one in the other.

/// The kinds that are a weapon's own: grenades, charges, bottles, rockets, shells. One is made as soon as it is told.
fn is_a_weapons(kind: i32) -> bool {
    (0..=5).contains(&kind)
}

/// One that was here just now.
struct WasHere {
    at: [f32; 3],
    kind: i32,
    ms: u64,
    /// Who told of it, 0 if this game had it by itself; and whether it was found in the title's list since it was made.
    of: u32,
    found: bool,
}

static WERE_HERE: Mutex<Vec<WasHere>> = Mutex::new(Vec::new());
/// One of the same kind this near, within this long, is that one.
const SAME_THING_M: f32 = 0.5;
const SAME_THING_MS: u64 = 1_000;
/// The one made here for a friend is this near to where they had it.
const MADE_AT_M: f32 = 1.5;
/// A friend's waits this long for this game's own, which may come later.
const WAITS_FOR_OURS_MS: u64 = 250;
/// One that could not be made for so long, a scene being on, is over.
const TOO_LATE_MS: u64 = 500;

fn were_here(now_ms: u64) -> std::sync::MutexGuard<'static, Vec<WasHere>> {
    let mut all = WERE_HERE.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|w| now_ms.saturating_sub(w.ms) < SAME_THING_MS);
    all
}

/// The title has a new explosion that is not this player's doing: the one just made for a friend, or this game's own.
fn note_a_blast_here(at: [f32; 3], kind: i32, now_ms: u64) {
    if is_a_weapons(kind) {
        return;
    }
    let mut all = were_here(now_ms);
    let made = |w: &&mut WasHere| w.of != 0 && !w.found && w.kind == kind && length(minus(w.at, at)) <= MADE_AT_M;
    if let Some(it) = all.iter_mut().find(made) {
        it.found = true;
    } else {
        all.push(WasHere { at, kind, ms: now_ms, of: 0, found: true });
    }
}

/// The friends' explosions that wait for this game's own, and until when.
static BLASTS_TO_COME: Mutex<Vec<(crate::coop::IncomingExplosionCmd, u64)>> = Mutex::new(Vec::new());

/// Those of the friends' to be made at this update: `new` were told just now. `character`: what stands here for a player.
fn blasts_to_make(
    base: u64,
    rvas: &RvaTable,
    new: &[crate::coop::IncomingExplosionCmd],
    character: impl Fn(u32) -> u64,
    now_ms: u64,
) -> Vec<crate::coop::IncomingExplosionCmd> {
    // (A vehicle's is told as one: what stands here for it blows up.)
    let waits = |kind: i32| kind & OF_A_VEHICLE == 0 && !is_a_weapons(kind);
    let mut to_come = BLASTS_TO_COME.lock().unwrap_or_else(|e| e.into_inner());
    for cmd in new {
        if waits(cmd.explosion_tag) && blasts_are_found_at_home() {
            // (By whichever of the two.)
            may_hurt_me(base, rvas, character(cmd.peer_id), cmd.pos);
        }
        to_come.push((*cmd, now_ms + if waits(cmd.explosion_tag) { WAITS_FOR_OURS_MS } else { 0 }));
    }
    let mut due = Vec::new();
    to_come.retain(|(cmd, due_ms)| {
        let kind = cmd.explosion_tag;
        let same = |w: &WasHere| w.of != cmd.peer_id && w.kind == kind && length(minus(w.at, cmd.pos)) <= SAME_THING_M;
        if waits(kind) && were_here(now_ms).iter().any(same) {
            count_a_blast(BLASTS_ONE, kind);
            return false;
        }
        if now_ms < *due_ms {
            return true;
        }
        if now_ms - due_ms < TOO_LATE_MS {
            if waits(kind) {
                were_here(now_ms).push(WasHere { at: cmd.pos, kind, ms: now_ms, of: cmd.peer_id, found: false });
            }
            due.push(*cmd);
        }
        false
    });
    due
}

/// Whether the friend `character` stands for told of an explosion near this player just now. The title asks on any thread;
/// the list is never held over a call of its.
fn is_told_blast(character: u64, now_ms: u64) -> bool {
    let told = TOLD_BLASTS.lock().unwrap_or_else(|e| e.into_inner());
    told.iter().any(|(by, ms)| *by == character && now_ms.saturating_sub(*ms) < TOLD_FOR_MS)
}

/// How near a friend's explosion is to be for a death right after it to be theirs.
const CREDITED_WITHIN_M: f32 = 12.0;

/// A friend's explosion `m` metres from this player: who dies of it dies by that friend, and is said to.
fn credit_a_blast(peer: u32, name: &str, weapon: u32, m: f32) {
    if m <= CREDITED_WITHIN_M && blasts_are_found_at_home() {
        *COOP_LAST_ATTACKER.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((peer, name.to_owned(), weapon, false, Instant::now()));
    }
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

/// Whether `weapon` burns or smokes: what the character of a friend is not to throw by itself.
fn leaves_fire_or_smoke(base: u64, rvas: &RvaTable, weapon: u32) -> bool {
    if weapon == 0 || rvas.fn_get_weapon_info == 0 {
        return false;
    }
    // SAFETY: the title's own look-up by hash, as the engine calls it each update.
    let info: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_weapon_info) as usize) };
    read_weapon_info_damage_type(info(weapon)).is_some_and(|kind| kind != EXPLODES && BY_BLAST.contains(&kind))
}

/// An explosion of the title's by where it is kept and when it was born: the next one takes the place of one that is
/// over, and was taken for the same, for eight seconds, and told to nobody.
fn blast_id(reader: &mut trainer::FastSafeReader, blast: u64) -> u64 {
    /// When it was born, by the title's clock.
    const BORN: u64 = 0x1A68;
    let born = reader.read::<u32>((blast + BORN) as usize).unwrap_or(0);
    blast ^ u64::from(born).rotate_left(40)
}

/// Those of this game that could not be told at once, the session being busy: again at the next update, so many times.
static BLASTS_WAITING: Mutex<Vec<([f32; 3], i32, u8)>> = Mutex::new(Vec::new());
const BLAST_TOLD_WITHIN: u8 = 3;

fn tell_a_blast(at: [f32; 3], kind: i32) {
    if crate::coop::report_local_explosion(at, kind, 1.0) {
        count_a_blast(BLASTS_TOLD, kind);
    } else if crate::coop::is_active() {
        BLASTS_WAITING.lock().unwrap_or_else(|e| e.into_inner()).push((at, kind, BLAST_TOLD_WITHIN));
    }
}

/// The session is over: what waits is not for the next one.
fn forget_blasts() {
    BLASTS_WAITING.lock().unwrap_or_else(|e| e.into_inner()).clear();
    ASKED_FOR.lock().unwrap_or_else(|e| e.into_inner()).clear();
    BLASTS_TO_COME.lock().unwrap_or_else(|e| e.into_inner()).clear();
    WERE_HERE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn tell_the_blasts_that_wait() {
    BLASTS_WAITING.lock().unwrap_or_else(|e| e.into_inner()).retain_mut(|(at, kind, left)| {
        *left -= 1;
        let told = crate::coop::report_local_explosion(*at, *kind, 1.0);
        if told {
            count_a_blast(BLASTS_TOLD, *kind);
        } else if *left == 0 {
            count_a_blast(BLASTS_KEPT, *kind);
        }
        !told && *left > 0
    });
}

/// How far from this player a friend's explosion is made. The host's streets are around a guest who is up to 235 m away
/// (`leonida_sight.rs`), and none of what they hit there is harmed but in the host's game: a rocket at a car a hundred
/// metres further on did nothing.
const fn blasts_are_made_within(streets_are_mine: bool) -> f32 {
    if streets_are_mine { 500.0 } else { 250.0 }
}

/// For the log: this game's that the others were told of, those they were not (a friend's was there), and the others' that
/// were made here, or had blown up here by themselves.
const BLASTS_TOLD: usize = 0;
const BLASTS_KEPT: usize = 1;
const BLASTS_MADE: usize = 2;
const BLASTS_ONE: usize = 3;

fn count_a_blast(which: usize, kind: i32) {
    static SO_FAR: Mutex<[u32; 4]> = Mutex::new([0; 4]);
    let mut so_far = SO_FAR.lock().unwrap_or_else(|e| e.into_inner());
    so_far[which] += 1;
    let what = ["told to the others", "of this game's not told", "of the others' made here", "of the others' was here already"];
    let (now, all) = (what[which], *so_far);
    let kind = kind & !OF_A_VEHICLE;
    tracing::info!(
        target: "leonida_coop::meter",
        "online: an explosion of kind {kind} {now}; so far {} told, {} not, {} of the others' made here, {} here already",
        all[0], all[1], all[2], all[3]
    );
}

/// The characters that stand for the others here, by address, for what the title does in their name; and whose each is.
static STAND_FOR_THE_OTHERS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static STAND_FOR: [AtomicU32; 16] = [const { AtomicU32::new(0) }; 16];

fn note_who_stands_for_the_others(characters: impl Iterator<Item = (u32, u64)>) {
    let mut all = characters.filter(|c| c.1 > 0x10000);
    for (slot, whose) in STAND_FOR_THE_OTHERS.iter().zip(&STAND_FOR) {
        let (peer, character) = all.next().unwrap_or((0, 0));
        whose.store(peer, Ordering::Release);
        slot.store(character, Ordering::Release);
    }
}

/// The player `character` stands for, on the title's main thread.
fn player_of(character: u64) -> Option<u32> {
    let i = STAND_FOR_THE_OTHERS.iter().position(|c| character > 0x10000 && c.load(Ordering::Acquire) == character)?;
    Some(STAND_FOR[i].load(Ordering::Acquire))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MadeBy {
    Me,
    /// The character that stands for a friend: they told of it, or it is one of its own that nobody is to hear of. Or
    /// somebody else, or a vehicle, that only stands here for one of another game.
    Friend,
    Other,
}

/// Who made an explosion just seen. What a passer-by of the host's throws in a guest's game by itself is nobody's to tell:
/// the host has them do so, or not. What a vehicle fires is of who drives it.
fn made_by(base: u64, rvas: &RvaTable, reader: &mut trainer::FastSafeReader, blast: u64, at: [f32; 3]) -> MadeBy {
    let by = reader.read::<u64>((blast + BLAST_BY) as usize).unwrap_or(0);
    let asked_for = by <= 0x10000 && was_asked_for(at, hook_monotonic_ms());
    if by <= 0x10000 && !asked_for {
        return MadeBy::Other;
    }
    // (Not that of a friend's vehicle this player rides in.)
    let my_vehicle = || read_current_vehicle(base, rvas) == Some(by) && !is_theirs(by);
    // (Somebody they made appear, for whom there is only a copy in the others' games.)
    let of_my_people = || crate::share::with(|s| s.mine.owns(by));
    if asked_for || Some(by) == read_local_ped(base, rvas) || my_vehicle() || of_my_people() {
        crate::coop::leonida_blast_is_mine(at);
        note_a_blast_of_mine(at, hook_monotonic_ms());
        return MadeBy::Me;
    }
    let is_a_friends = STAND_FOR_THE_OTHERS.iter().any(|c| c.load(Ordering::Acquire) == by) || made_here(rvas, by);
    if is_a_friends { MadeBy::Friend } else { MadeBy::Other }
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
            let may = |by, whom| may_blast_between_players((by, w.info.as_ptr() as u64, whom), me, &there, || true);
            assert_eq!(may(me, friend), Some(false), "{kind}: my fire does nothing to who stands here for them");
            assert_eq!(may(friend, me), Some(true), "{kind}: theirs burns me here, where I see it");
            let untold = may_blast_between_players((friend, w.info.as_ptr() as u64, me), me, &there, || false);
            assert_eq!(untold, Some(kind != EXPLODES), "{kind}: a second rocket, of the character's own, does nothing");
            for (by, whom) in [(me, passer_by), (passer_by, me), (friend, passer_by), (me, me), (0, me)] {
                assert_eq!(may(by, whom), None);
            }
        }
        for kind in [2, 4, 5, 6] {
            let w = weapon(kind);
            let may = may_blast_between_players((me, w.info.as_ptr() as u64, friend), me, &there, || true);
            assert_eq!(may, None, "{kind}: a round, a blow");
        }
        assert_eq!(may_blast_between_players((me, 0, friend), me, &there, || true), None, "with nothing");
    }

    /// The title asks before it takes a life. In a session with the shooting on:
    #[test]
    fn the_title_is_answered_by_where_the_harm_is_found() {
        let t = title();
        let (me, friend) = (t.player([0.0; 3]), t.make(Kind::Ped, [10.0, 0.0, 0.0]));
        crate::coop::host_lobby(0, "BlastHost").expect("a session");
        crate::coop::set_friendly_fire(true);
        update_coop_pvp_ped_table(me, &[friend]);
        let (fire, gun, rocket) = (weapon(8), weapon(4), weapon(EXPLODES));
        let asks = |by, with: &Weapon, whom| can_attacker_damage_victim_detour(by, with.info.as_ptr() as u64, whom);
        let burns = [asks(friend, &fire, me), asks(me, &fire, friend)];
        let shot = [asks(friend, &gun, me), asks(me, &gun, friend)];
        // Their character fires a rocket of its own; then theirs bursts, far away; then beside me.
        let mut blown_up = vec![asks(friend, &rocket, me)];
        for far in [90.0, 6.0] {
            note_a_told_blast(super::fake_title::BASE, &t.table, friend, [far, 0.0, 0.0]);
            blown_up.push(asks(friend, &rocket, me));
        }
        TOLD_BLASTS.lock().unwrap().clear();
        clear_coop_pvp_ped_table();
        crate::coop::leave_lobby();
        assert_eq!(burns, [1, 0], "their fire burns me, mine does nothing to who stands here for them");
        assert_eq!(shot, [0, 1], "a round is the other way round");
        assert_eq!(blown_up, [0, 0, 1], "only by what they told of");
    }

    #[test]
    fn a_friends_character_is_spared_by_fire_and_not_by_rounds() {
        const ALL: u32 = FIRE | BLASTS | STEAM_AND_SMOKE;
        let t = title();
        let friend = t.make(Kind::Ped, [10.0, 0.0, 0.0]);
        for before in [0, FIRE, 1 << 7] {
            // (The engine takes it all off now and then: it is there again by the next update.)
            set_proofs(friend, before);
            keep_character_from_harm(super::fake_title::BASE, &t.table, friend, true);
            assert_eq!(proofs(friend) & ALL, ALL);
            assert_eq!(proofs(friend) & 1, 0, "rounds");
        }
        // With the shooting off it is spared by everything already (`call_damage_proof`).
        set_proofs(friend, 0);
        keep_character_from_harm(super::fake_title::BASE, &t.table, friend, false);
        assert_eq!(proofs(friend), 0);
    }

    #[test]
    fn a_weapon_that_burns_or_explodes_sends_no_hit() {
        static WEAPONS: OnceLock<[usize; 3]> = OnceLock::new();
        extern "system" fn info(hash: u32) -> u64 {
            WEAPONS.get().unwrap()[[0x6370, 0xB077, 0x60C4].iter().position(|w| *w == hash).unwrap()] as u64
        }
        let _ = WEAPONS.set([4, 8, EXPLODES].map(|kind| Box::leak(Box::new(weapon(kind))).info.as_ptr() as usize));
        let base = super::fake_title::BASE;
        let table = RvaTable { fn_get_weapon_info: info as *const () as u64 - base, ..RvaTable::default() };
        assert!(is_theirs_to_find(base, &table, 0xB077), "a bottle");
        assert!(!is_theirs_to_find(base, &table, 0x6370), "a pistol");
        assert!(!is_theirs_to_find(base, &table, 0));
        // Their character fires a rocket to be seen doing it, and no smoke; a bottle it throws, for the same.
        let fires = |weapon| flags_for_character(base, &table, crate::coop::ACT_FIRE, weapon) & crate::coop::ACT_FIRE != 0;
        assert!(leaves_fire_or_smoke(base, &table, 0xB077) && !leaves_fire_or_smoke(base, &table, 0x6370));
        assert!(!fires(0xB077) && fires(0x60C4) && !fires(0x6370));
    }

    /// A rocket fired from the air bursts beside a friend, 300 m from who fired it: nobody else can tell them of it.
    #[test]
    fn this_players_own_explosion_is_told_however_far_it_is() {
        let t = title();
        let (me, passer_by) = (t.player([200.0, 100.0, 20.0]), t.make(Kind::Ped, [220.0, 100.0, 20.0]));
        let mut slots = Box::new([0u64; 32]);
        let base = super::fake_title::BASE;
        let table = RvaTable { g_active_explosions: slots.as_ptr() as u64 - base, ..t.table.clone() };
        crate::coop::host_lobby(0, "FarHost").expect("a session");
        forget_blasts();
        COOP_SEEN_EXPLOSION_PTRS.lock().unwrap().clear();
        COOP_EXPLOSION_SCAN_SEEDED.store(true, Ordering::Release);
        let mut all = Vec::new();
        let mut told = |by: u64, m: f32| {
            let mut blast = vec![0u8; 0x1B00];
            blast[0x08..0x10].copy_from_slice(&by.to_le_bytes());
            // (Nothing at 0x110C, how long it is to last: the title gives a grenade, a bottle or a rocket no time.)
            for (at, v) in [(0x60, 200.0 + m), (0x64, 100.0), (0x68, 20.0f32)] {
                blast[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            slots[all.len()] = blast.as_ptr() as u64;
            all.push(blast);
            let before = crate::coop::leonida_blasts_told();
            scan_local_active_explosions_for_coop(base, &table, [200.0, 100.0, 20.0], 0);
            crate::coop::leonida_blasts_told() - before
        };
        let by_them = [told(me, 300.0), told(passer_by, 300.0), told(passer_by, 90.0)];
        // One of the host's who only stands here; the tank this player drives, and a friend's they ride in.
        let theirs = t.make(Kind::Ped, [230.0, 100.0, 20.0]);
        let [tank, friends] = [200.0, 210.0].map(|x| t.make(Kind::Vehicle, [x, 100.0, 20.0]));
        [theirs, friends].into_iter().for_each(|e| note_made(&t.table, e));
        let by_what_stands_here = told(theirs, 80.0);
        t.sit(me, tank, 0);
        let by_the_tank = told(tank, 280.0);
        t.sit(me, friends, 1);
        THEIRS_NUMBERS[0].store(entity_number(&t.table, friends), Ordering::Release);
        THEIRS_NOW[0].store(friends, Ordering::Release);
        let by_the_friends = told(friends, 70.0);
        THEIRS_NOW[0].store(0, Ordering::Release);
        crate::coop::leave_lobby();
        COOP_SEEN_EXPLOSION_PTRS.lock().unwrap().clear();
        COOP_EXPLOSION_SCAN_SEEDED.store(false, Ordering::Release);
        assert_eq!(by_them, [1, 0, 1]);
        assert_eq!([by_what_stands_here, by_the_tank, by_the_friends], [0, 1, 0]);
        // A guest 235 m away fires at one of the host's cars that far again.
        assert!(blasts_are_made_within(true) >= 2.0 * 235.0 && blasts_are_made_within(false) == 250.0);
    }

    /// A friend's grenade beside a pump: it is made here too, the pump blows up in both games, and they tell of theirs.
    #[test]
    fn a_pump_that_blows_up_in_both_games_does_so_once() {
        const PUMP: i32 = 11;
        const GRENADE: i32 = 0;
        type Cmd = crate::coop::IncomingExplosionCmd;
        let t = title();
        let (_, friend) = (t.player([0.0; 3]), t.make(Kind::Ped, [30.0, 0.0, 0.0]));
        let forget = || {
            forget_blasts();
            TOLD_BLASTS.lock().unwrap().clear();
        };
        let at = |x: f32| [x, 5.0, 0.0];
        let tells = |peer_id, x: f32, kind| Cmd { peer_id, pos: at(x), explosion_tag: kind, dmg_scale: 1.0 };
        let hears = |new: &[Cmd], now_ms| blasts_to_make(super::fake_title::BASE, &t.table, new, |_| friend, now_ms).len();
        let later = |from: u64| (from..from + 2_000).step_by(16).map(|ms| hears(&[], ms)).sum::<usize>();
        // This game's own came first; and then theirs did.
        forget();
        note_a_blast_here(at(10.2), PUMP, 1_000);
        assert_eq!(hears(&[tells(7, 10.0, PUMP)], 1_090) + later(1_106), 0, "ours first");
        forget();
        assert_eq!(hears(&[tells(7, 10.0, PUMP)], 1_000), 0, "it waits");
        assert!(is_told_blast(friend, hook_monotonic_ms()), "this game's own hurts who stands there");
        note_a_blast_here(at(10.2), PUMP, 1_100);
        assert_eq!(later(1_116), 0, "theirs first");
        // It did not blow up here: a moment later theirs is made, once, and what is made is not taken for this game's own.
        forget();
        let one = [tells(7, 10.0, PUMP)];
        let made: Vec<u64> =
            (1_000..1_600u64).step_by(16).filter(|ms| hears(&one[..usize::from(*ms == 1_000)], *ms) == 1).collect();
        assert!(made.len() == 1 && (1_250..1_270).contains(&made[0]), "{made:?}");
        note_a_blast_here(at(10.0), PUMP, 1_300);
        assert_eq!(hears(&one, 1_616) + later(1_632), 1, "another there");
        // Two friends tell of one; and of two that are a car's length apart.
        forget();
        assert_eq!(hears(&[tells(7, 10.0, PUMP), tells(8, 10.1, PUMP)], 1_000) + later(1_016), 1);
        forget();
        assert_eq!(hears(&[tells(7, 10.0, PUMP), tells(8, 14.0, PUMP)], 1_000) + later(1_016), 2);
        // A weapon's does not wait, whatever is there: their character's own rocket may have burst at that very place.
        forget();
        note_a_blast_here(at(10.0), GRENADE, 1_000);
        assert_eq!(hears(&[tells(7, 10.0, GRENADE), tells(7, 10.0, 7 | OF_A_VEHICLE)], 1_010), 2);
        // One that was told while a scene went on is over.
        assert_eq!(hears(&[tells(7, 30.0, PUMP)], 2_000) + hears(&[], 9_000), 0);
        forget();
    }

    /// The title's list of explosions, for a session of the tests; how many are told of one more.
    struct Blasts {
        table: RvaTable,
        slots: Box<[u64; 32]>,
        all: Vec<Vec<u8>>,
    }

    impl Blasts {
        fn new(table: &RvaTable) -> Self {
            let slots = Box::new([0u64; 32]);
            let g_active_explosions = slots.as_ptr() as u64 - super::fake_title::BASE;
            crate::coop::host_lobby(0, "BlastsHost").expect("a session");
            forget_blasts();
            COOP_SEEN_EXPLOSION_PTRS.lock().unwrap().clear();
            COOP_EXPLOSION_SCAN_SEEDED.store(true, Ordering::Release);
            Self { table: RvaTable { g_active_explosions, ..table.clone() }, slots, all: Vec::new() }
        }

        /// One by `by`, of the vehicle `of`, `m` metres east of the player.
        fn told(&mut self, by: u64, of: u64, m: f32) -> usize {
            let mut blast = vec![0u8; 0x1B00];
            blast[0x08..0x10].copy_from_slice(&by.to_le_bytes());
            blast[0x10..0x18].copy_from_slice(&of.to_le_bytes());
            for (at, v) in [(0x60, 200.0 + m), (0x64, 100.0), (0x68, 20.0f32)] {
                blast[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            self.slots[self.all.len()] = blast.as_ptr() as u64;
            self.all.push(blast);
            let before = crate::coop::leonida_blasts_told();
            scan_local_active_explosions_for_coop(super::fake_title::BASE, &self.table, [200.0, 100.0, 20.0], 0);
            crate::coop::leonida_blasts_told() - before
        }
    }

    impl Drop for Blasts {
        fn drop(&mut self) {
            let _ = crate::coop::leave_lobby();
            COOP_SEEN_EXPLOSION_PTRS.lock().unwrap_or_else(|e| e.into_inner()).clear();
            COOP_EXPLOSION_SCAN_SEEDED.store(false, Ordering::Release);
        }
    }

    fn mine(kind: menyoo_mp_proto::ThingKind, entity: u64) {
        let seen = crate::share::Seen { entity, mark: 1, thing: menyoo_mp_proto::Thing::default() };
        crate::share::with(|s| s.mine.look(kind, vec![seen]));
    }

    /// A pump, a script, a passer-by: each game has those by itself, and each player told of theirs, so that a guest could
    /// blow up at the host's what the host had not. What the F1 menu's row makes is nobody's to the title as well.
    #[test]
    fn what_nobody_did_is_the_hosts_to_tell() {
        let t = title();
        let me = t.player([200.0, 100.0, 20.0]);
        let [passer_by, bodyguard] = [220.0, 230.0].map(|x| t.make(Kind::Ped, [x, 100.0, 20.0]));
        let mut blasts = Blasts::new(&t.table);
        let hosts = [blasts.told(0, 0, 20.0), blasts.told(passer_by, 0, 30.0)];
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        let guests = [blasts.told(0, 0, 40.0), blasts.told(passer_by, 0, 50.0), blasts.told(me, 0, 60.0)];
        leonida_asks_for_a_blast([270.0, 100.0, 20.0]);
        let asked_for = [blasts.told(0, 0, 90.0), blasts.told(0, 0, 70.0), blasts.told(0, 0, 70.5)];
        mine(menyoo_mp_proto::ThingKind::Person, bodyguard);
        let by_their_bodyguard = blasts.told(bodyguard, 0, 80.0);
        crate::share::with(|s| s.mine = Default::default());
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        drop(blasts);
        assert_eq!((hosts, guests), ([1, 1], [0, 0, 1]));
        assert_eq!(asked_for, [0, 1, 0], "the one asked for, and once");
        assert_eq!(by_their_bodyguard, 1, "the others' games have a copy of that one");
    }

    #[test]
    fn a_car_nobody_else_has_blows_up_untold() {
        let t = title();
        t.player([200.0, 100.0, 20.0]);
        let cars = [20.0, 30.0, 40.0, 50.0].map(|m| (m, t.make(Kind::Vehicle, [200.0 + m, 100.0, 20.0])));
        let mut blasts = Blasts::new(&t.table);
        let mut told = |i: usize| blasts.told(0, cars[i].1, cars[i].0);
        let shared = told(0);
        crate::coop::leonida_host_shares_streets(false);
        let own_streets = told(1);
        crate::coop::bind_local_veh_net_id(0x51A1_E000_0009, cars[2].1);
        let driven_once = told(2);
        mine(menyoo_mp_proto::ThingKind::Vehicle, cars[3].1);
        let of_the_menu = told(3);
        crate::share::with(|s| s.mine = Default::default());
        crate::coop::leonida_host_shares_streets(true);
        drop(blasts);
        assert_eq!([shared, own_streets, driven_once, of_the_menu], [1, 0, 1, 1]);
    }

    #[test]
    fn a_death_by_a_friends_explosion_is_that_friends() {
        let _alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let by = || COOP_LAST_ATTACKER.lock().unwrap().take().map(|a| (a.0, a.1, a.2));
        by();
        credit_a_blast(7, "Tweek", 0xB077, 30.0);
        assert_eq!(by(), None, "too far to have done it");
        credit_a_blast(7, "Tweek", 0xB077, 6.0);
        assert_eq!(by(), Some((7, "Tweek".to_owned(), 0xB077)));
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
            made_by(base, &table, reader, slots[3], [9.0, 0.0, 0.0])
        };
        note_who_stands_for_the_others([(1, 0x20_0000), (2, 0x30_0000)].into_iter());
        let who = [0x30_0000, 0x40_0000, 0].map(|by| mine(&mut reader, by));
        assert_eq!(who, [MadeBy::Friend, MadeBy::Other, MadeBy::Other]);
        note_who_stands_for_the_others(std::iter::empty());
        assert_eq!(mine(&mut reader, 0x30_0000), MadeBy::Other, "they left");
        COOP_SEEN_EXPLOSION_PTRS.lock().unwrap().clear();
        COOP_EXPLOSION_SCAN_SEEDED.store(false, Ordering::Release);
    }
}
