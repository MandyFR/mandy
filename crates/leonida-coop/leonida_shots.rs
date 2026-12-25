// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: a player's shots as the others see them.
// Written for Leonida.
//
// Each round goes once, from the muzzle to the point under the shooter's sight, and the other PCs fire it between the two.
// It landed elsewhere for four reasons, one a part of this file:
// - the point was looked for from the camera, behind the player: a wall between the two, or the car they shoot from, was
//   "hit"; and what was too far to be hit became a point 40 m ahead;
// - the character that stands for the player fired rounds of its own besides, as long as the player's packets said "firing",
//   with a passer-by's skill, at a point renewed twice a second at best;
// - it is drawn 60 to 180 ms behind, and the round was fired at once, from where the player already was;
// - rounds nobody fired were sent, one every fourth update of the game, as long as the trigger was held.
//
// What a player holds is said here too: the weapon in their hand, and not the one they would draw.

/// How far on a shot is followed, on the shooter's PC.
const SHOT_REACH_M: f32 = 300.0;
/// The point a character turns to when nothing nearer is under its player's sight, and the nearest one it turns to.
const AIM_AHEAD_M: f32 = 40.0;
const AIM_NEAREST_M: f32 = 3.0;
/// A round goes on this far after the point sent, which is on the surface of what was hit: it is to reach it here too.
const SHOT_PAST_M: f32 = 0.5;
/// The farthest the muzzle of the character as drawn may be from the one sent for the round to leave from there.
const DRAWN_MUZZLE_M: f32 = 6.0;
/// The longest a round waits for the character, and the most that wait.
const SHOT_WAIT_MS: u64 = 250;
const SHOTS_HELD: usize = 128;
/// How long after a round its player is said to be firing. It was 8 updates of the game: half a second at 16 a second.
const FIRING_SAID_MS: u64 = 130;
/// A character that aims is turned again once its player's aim has moved this far, this long after the last time.
const AIM_TURN_DEG: f32 = 5.0;
const AIM_TURN_S: f32 = 0.3;

fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn along(from: [f32; 3], dir: [f32; 3], m: f32) -> [f32; 3] {
    [from[0] + dir[0] * m, from[1] + dir[1] * m, from[2] + dir[2] * m]
}

fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = length(v);
    (len.is_finite() && len > 1e-3).then(|| v.map(|c| c / len))
}

/// Where on the camera's line to begin to look for what is under the sight: level with the muzzle. What is before it is
/// behind or beside the player, where no shot of theirs goes.
fn sight_begins(camera: [f32; 3], sight: [f32; 3], muzzle: [f32; 3]) -> [f32; 3] {
    let m = minus(muzzle, camera);
    let level = m[0] * sight[0] + m[1] * sight[1] + m[2] * sight[2];
    along(camera, sight, if level.is_finite() { level.clamp(0.0, 20.0) } else { 0.0 })
}

/// What is under the sight of this PC's player.
struct UnderSight {
    /// The point hit, or one [`SHOT_REACH_M`] away on the same line.
    end: [f32; 3],
    /// The point their character turns to on the other PCs.
    aim: [f32; 3],
}

/// The two points, of what the ray from `begins` found.
fn under_sight(begins: [f32; 3], sight: [f32; 3], hit: Option<[f32; 3]>) -> UnderSight {
    let hit = hit.filter(|h| h.iter().all(|c| c.is_finite()) && h[0].hypot(h[1]) > 0.5);
    UnderSight {
        end: hit.unwrap_or_else(|| along(begins, sight, SHOT_REACH_M)),
        aim: match hit.map(|h| length(minus(h, begins))) {
            Some(m) if m < AIM_AHEAD_M => along(begins, sight, m.max(AIM_NEAREST_M)),
            _ => along(begins, sight, AIM_AHEAD_M),
        },
    }
}

/// Looks along the camera, past the player and the vehicle they shoot from.
fn look_under_sight(
    base: u64,
    rvas: &RvaTable,
    ped: u64,
    vehicle: Option<u64>,
    muzzle: [f32; 3],
    (camera, forward): ([f32; 3], [f32; 3]),
) -> Option<UnderSight> {
    let sight = unit(forward)?;
    let begins = sight_begins(camera, sight, muzzle);
    if !begins.iter().all(|c| c.is_finite()) {
        return None;
    }
    let own = vehicle.unwrap_or(ped);
    let hit = worldprobe_raycast_camera(base, rvas, own, begins, sight, SHOT_REACH_M).map(|(p, _)| p);
    Some(under_sight(begins, sight, hit))
}

/// Which signs of a shot are a round. The weapon's own count is: its clip, or the time of its next shot. The "is firing"
/// marks of the character are only taken while the weapon has never counted: they stay up as long as the trigger is held,
/// on an empty gun too.
struct Rounds {
    weapon: u64,
    counts: bool,
}

static ROUNDS: Mutex<Rounds> = Mutex::new(Rounds { weapon: 0, counts: false });

impl Rounds {
    fn fired(&mut self, weapon: u64, counted: bool, marked: bool) -> bool {
        if self.weapon != weapon {
            *self = Self { weapon, counts: false };
        }
        self.counts |= counted;
        counted || (marked && !self.counts)
    }
}

fn round_fired(weapon: u64, counted: bool, marked: bool) -> bool {
    ROUNDS.lock().unwrap_or_else(|e| e.into_inner()).fired(weapon, counted, marked)
}

/// How long after a round its weapon is taken for in the hand, whatever the title answers.
const HELD_AFTER_ROUND_MS: u64 = 1_000;

/// Whether the weapon this PC's player has chosen is in their hand. A weapon put away stays the chosen one: they were seen
/// with it in hand, and shooting at every press of the trigger. The title is asked for two things, and either can say no:
/// whether the character holds an object, and whether the weapon in use is one, which it is not once it is put away. `None`:
/// it cannot be asked.
fn is_in_hand(bare: bool, object: Option<bool>, in_use: Option<bool>) -> bool {
    !bare && object != Some(false) && in_use != Some(false)
}

/// What each of the two said last, and how often it said the hand was empty when a round left the magazine: one that was
/// wrong so often is not asked again, else its player would aim and shoot with bare hands at the others' for good.
struct HandSigns {
    empty: [bool; 2],
    wrong: [u32; 2],
}

static HAND_SIGNS: Mutex<HandSigns> = Mutex::new(HandSigns { empty: [false; 2], wrong: [0; 2] });
const WRONG_MOST: u32 = 3;

impl HandSigns {
    /// What is left of the two answers.
    fn heard(&mut self, said: [Option<bool>; 2]) -> [Option<bool>; 2] {
        self.empty = said.map(|s| s == Some(false));
        [0, 1].map(|i| said[i].filter(|_| self.wrong[i] < WRONG_MOST))
    }

    /// A round left the magazine. Whether one of the two is not asked from now on.
    fn round(&mut self) -> bool {
        let mut over = false;
        for (wrong, empty) in self.wrong.iter_mut().zip(self.empty) {
            *wrong += u32::from(empty && *wrong < WRONG_MOST);
            over |= empty && *wrong == WRONG_MOST;
        }
        over
    }
}

fn round_left_the_magazine() {
    let mut signs = HAND_SIGNS.lock().unwrap_or_else(|e| e.into_inner());
    let before = signs.wrong;
    if signs.round() && signs.wrong != before {
        tracing::info!(
            target: "leonida_coop::meter",
            "online: rounds were fired with a hand said to be empty (by its object, by the weapon in use): {:?}",
            signs.wrong
        );
    }
}

fn weapon_is_in_hand(base: u64, rvas: &RvaTable, ped: u64, chosen: u32) -> bool {
    let object = (rvas.fn_get_ped_held_weapon_obj != 0).then(|| held_weapon_object(base, rvas, ped).is_some());
    let in_use = (rvas.fn_get_ped_weapon_mgr != 0 && rvas.wep_item_info_off != 0 && rvas.item_info_hash != 0)
        .then(|| !is_bare_hands(base, rvas, read_local_player_active_weapon_hash(base, rvas)));
    let [object, in_use] = HAND_SIGNS.lock().unwrap_or_else(|e| e.into_inner()).heard([object, in_use]);
    is_in_hand(is_bare_hands(base, rvas, chosen), object, in_use)
}

/// None, or the fists: each kind of character may have its own, all of one group.
fn is_bare_hands(base: u64, rvas: &RvaTable, weapon: u32) -> bool {
    weapon == 0
        || weapon == rvas.weapon_unarmed_human
        || (rvas.wep_group_unarmed != 0 && weapon_group(base, rvas, weapon) == rvas.wep_group_unarmed)
}

/// The title's group of a weapon, 0 when it cannot be read.
fn weapon_group(base: u64, rvas: &RvaTable, weapon: u32) -> u32 {
    if weapon == 0 || rvas.fn_get_weapon_info == 0 {
        return 0;
    }
    // SAFETY: the title's own look-up by hash, as the engine calls it each update.
    let info: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_weapon_info) as usize) };
    resolve_inner_weapon_info_ptr(info(weapon))
        .and_then(|at| trainer::safe_read::<u32>((at + 0x2c) as usize))
        .unwrap_or(0)
}

/// The signs of a shot of an update of the game: `clip`, a round less in the magazine; `timer`, a new time for the next
/// round; `marks`, the character's "is firing".
#[derive(Clone, Copy)]
struct Signs {
    clip: bool,
    timer: bool,
    marks: bool,
}

/// Those that count. `gun`: the weapon chosen is neither the fists nor a melee weapon. Only a round less in the magazine is
/// one whatever the hand holds: the two others go on with a weapon put away, for as long as the trigger is held.
fn signs_that_count(seen: Signs, gun: bool, in_hand: bool) -> Signs {
    let held = gun && in_hand;
    Signs { clip: seen.clip && gun, timer: seen.timer && held, marks: seen.marks && held }
}

/// When this PC's player last fired (`hook_monotonic_ms`), 0 for never.
static LAST_ROUND_MS: AtomicU64 = AtomicU64::new(0);

fn still_said_to_fire(last_ms: u64, now_ms: u64) -> bool {
    last_ms != 0 && now_ms.saturating_sub(last_ms) <= FIRING_SAID_MS
}

/// The weapon the others see in this player's hand: the one in it, or that just fired.
fn weapon_to_say(chosen: u32, in_hand: bool, last_round_ms: u64, now_ms: u64, fists: u32) -> u32 {
    let fired = last_round_ms != 0 && now_ms.saturating_sub(last_round_ms) <= HELD_AFTER_ROUND_MS;
    if in_hand || fired { chosen } else { fists }
}

/// The others' rounds that wait for their character, with the time each is due.
static SHOTS_WAITING: Mutex<Vec<(crate::coop::IncomingGunshotCmd, u64)>> = Mutex::new(Vec::new());

/// The rounds to fire now, in the order they came: each `behind_ms` after it was heard, which is how far behind its player
/// their character is drawn, so that both are where they were.
fn shots_due(
    waiting: &mut Vec<(crate::coop::IncomingGunshotCmd, u64)>,
    heard: &[crate::coop::IncomingGunshotCmd],
    now_ms: u64,
    behind_ms: impl Fn(u32) -> u32,
) -> Vec<crate::coop::IncomingGunshotCmd> {
    for shot in heard {
        let wait = u64::from(behind_ms(shot.peer_id)).min(SHOT_WAIT_MS);
        waiting.push((*shot, now_ms.saturating_add(wait)));
    }
    let too_many = waiting.len().saturating_sub(SHOTS_HELD);
    let mut n = 0;
    let mut due = Vec::new();
    waiting.retain(|&(shot, at)| {
        n += 1;
        let now = at <= now_ms || n <= too_many;
        if now {
            due.push(shot);
        }
        !now
    });
    due
}

fn take_shots_due(heard: &[crate::coop::IncomingGunshotCmd]) -> Vec<crate::coop::IncomingGunshotCmd> {
    let mut waiting = SHOTS_WAITING.lock().unwrap_or_else(|e| e.into_inner());
    if waiting.is_empty() && heard.is_empty() {
        return Vec::new();
    }
    shots_due(&mut waiting, heard, hook_monotonic_ms(), crate::coop::drawn_behind_ms)
}

fn forget_shots_waiting() {
    SHOTS_WAITING.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// What another player's character is told to do by "aiming" and "firing": with a weapon whose rounds come one by one, to
/// aim. It fires them as they come (`apply_remote_ped_aim_ik`), at the point of each.
fn flags_without_own_shots(flags: u16, rounds_come: bool) -> u16 {
    if rounds_come && (flags & crate::coop::ACT_FIRE) != 0 {
        (flags & !crate::coop::ACT_FIRE) | crate::coop::ACT_AIM
    } else {
        flags
    }
}

/// [`flags_without_own_shots`] for the weapon they hold. A rocket or a grenade is not sent as a round: the character goes on
/// firing it itself, to be seen doing it, and what that one does here hurts nobody (`leonida_blasts.rs`). What leaves fire
/// or smoke it does not fire: there would be flames where its player has none. A bottle it does throw, and that goes out of
/// the air at once (`step_the_air`).
fn flags_for_character(base: u64, rvas: &RvaTable, flags: u16, weapon: u32) -> u16 {
    let rounds_come = (flags & crate::coop::ACT_FIRE) != 0
        && weapon != 0
        && (!is_coop_explosive_or_projectile_weapon(base, rvas, weapon)
            || blasts_are_found_at_home()
                && leaves_fire_or_smoke(base, rvas, weapon)
                && !(thrown_are_shared() && is_to_throw(base, rvas, weapon)));
    flags_without_own_shots(flags, rounds_come)
}

/// Whether a character that aims is to be turned to `to`: the engine's rule, which waits for 14 degrees and 25 updates of
/// the game, or [`AIM_TURN_DEG`] after [`AIM_TURN_S`].
fn aim_has_turned(at: [f32; 3], was: [f32; 3], to: [f32; 3], updates: u64, update_s: f32, aimed: bool) -> bool {
    if !aimed || (updates as f32) * update_s < AIM_TURN_S {
        return false;
    }
    let (Some(a), Some(b)) = (unit(minus(was, at)), unit(minus(to, at))) else {
        return false;
    };
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    dot.clamp(-1.0, 1.0).acos().to_degrees() > AIM_TURN_DEG
}

/// Whether what a ray met at `hit` keeps a round from `from` off `to`.
fn is_in_the_way(from: [f32; 3], to: [f32; 3], hit: [f32; 3]) -> bool {
    length(minus(hit, from)) + 1.0 < length(minus(to, from))
}

/// The line of another player's round here: from the muzzle of their character as it is drawn, if it is near the one they
/// said and nothing of the map stands before it that did not before theirs; and a little past the point they hit.
fn line_of_shot(
    drawn_muzzle: Option<[f32; 3]>,
    said_muzzle: [f32; 3],
    hit: [f32; 3],
    blocked: impl Fn([f32; 3], [f32; 3]) -> bool,
) -> ([f32; 3], [f32; 3], bool) {
    let near = |m: &[f32; 3]| length(minus(*m, said_muzzle)) <= DRAWN_MUZZLE_M;
    let drawn = drawn_muzzle.filter(near).filter(|&m| !blocked(m, hit));
    let from = drawn.unwrap_or(said_muzzle);
    let to = unit(minus(hit, from)).map_or(hit, |dir| along(hit, dir, SHOT_PAST_M));
    (from, to, drawn.is_some())
}

fn line_of_remote_shot(
    base: u64,
    rvas: &RvaTable,
    shooter: u64,
    said_muzzle: [f32; 3],
    hit: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    let drawn = (shooter > 0x10000)
        .then(|| trainer::read_entity_basis_and_pos(shooter, rvas))
        .flatten()
        .and_then(|(_, fwd, _, pos)| weapon_muzzle_world_pos(base, rvas, shooter, pos, fwd));
    let (from, to, from_drawn) = line_of_shot(drawn, said_muzzle, hit, |from, to| {
        let Some(dir) = unit(minus(to, from)) else {
            return false;
        };
        // Past the weapon itself, which is an object as well.
        let begins = along(from, dir, 0.2);
        worldprobe_raycast_ground(base, rvas, shooter, begins, dir, length(minus(to, begins)))
            .is_some_and(|(met, _)| is_in_the_way(begins, to, met))
    });
    SHOT_COUNTS[if from_drawn { 1 } else { 2 }].fetch_add(1, Ordering::Relaxed);
    (from, to)
}

/// Another player's character fires where it is told to, not around it as a passer-by does (`sure`); between players who
/// shoot each other it is not made to, so that its own rounds hurt no more than they did: the ones that count come from the
/// shooter's PC.
fn set_sure_shot(base: u64, rvas: &RvaTable, ped: u64, sure: bool) {
    /// The title's "perfect accuracy" among what a character does in a fight, as the engine sets it for bodyguards.
    const PERFECT_ACCURACY: u32 = 79;
    /// Those it was set for: only they are set back.
    static SURE: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    if ped <= 0x10000 || rvas.fn_set_ped_combat_attributes == 0 || rvas.fn_set_ped_accuracy_direct == 0 {
        return;
    }
    // (The title makes the part both are kept in for who has none: `leonida_whole.rs`.)
    if !can_be_given_parts(base, rvas, ped) {
        return;
    }
    let mut all = SURE.lock().unwrap_or_else(|e| e.into_inner());
    let was = all.contains(&ped);
    if !sure && !was {
        return;
    }
    all.retain(|&p| p != ped);
    if sure {
        if all.len() >= 16 {
            all.remove(0);
        }
        all.push(ped);
    }
    // SAFETY: the title's own functions, called on its thread as `apply_bodyguard_loyalty_state` does.
    let (attribute, accuracy): (extern "system" fn(u64, u32, u8), extern "system" fn(u64, i32)) = unsafe {
        (
            std::mem::transmute::<usize, _>((base + rvas.fn_set_ped_combat_attributes) as usize),
            std::mem::transmute::<usize, _>((base + rvas.fn_set_ped_accuracy_direct) as usize),
        )
    };
    attribute(ped, PERFECT_ACCURACY, u8::from(sure));
    accuracy(ped, if sure { 100 } else { 50 });
}

/// For the log: rounds sent, and the others' fired from their character as drawn, and from where they said.
static SHOT_COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Signs of a shot of this player's with nothing in hand, or a weapon that fires none: not sent.
static NO_ROUNDS: AtomicU64 = AtomicU64::new(0);

/// Says the counts once a minute of a session, when they have moved.
fn log_shots(now_ms: u64) {
    static SAID: Mutex<(u64, [u64; 4])> = Mutex::new((0, [0; 4]));
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let [sent, drawn, as_said] = [0, 1, 2].map(|i: usize| SHOT_COUNTS[i].load(Ordering::Relaxed));
    let none = NO_ROUNDS.load(Ordering::Relaxed);
    let counts = [sent, drawn, as_said, none];
    if counts == said.1 || now_ms.saturating_sub(said.0) < 60_000 {
        return;
    }
    *said = (now_ms, counts);
    tracing::info!(
        target: "leonida_coop::meter",
        "online: rounds so far: {sent} of this player's sent, and {none} signs of one with no gun in hand; of the others' \
         {drawn} fired from their character as drawn here and {as_said} from where they said"
    );
}

#[cfg(test)]
mod leonida_shots_tests {
    use super::*;
    use crate::coop::{ACT_AIM, ACT_FIRE, ACT_RUN, IncomingGunshotCmd};

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        length(minus(a, b)) < 0.01
    }

    #[test]
    fn the_sight_is_looked_along_from_the_muzzle_on() {
        // The camera 4 m behind the player and to their right, the muzzle 0.7 m before them.
        let (camera, sight) = ([100.6, 96.0, 21.6], [0.0, 1.0, 0.0]);
        let begins = sight_begins(camera, sight, [100.1, 100.7, 21.4]);
        assert!(near(begins, [100.6, 100.7, 21.6]), "{begins:?}: a wall at y = 98 is behind the player");
        // A muzzle behind the camera (a gun held low, in first person) does not pull it back.
        assert!(near(sight_begins(camera, sight, [100.0, 95.0, 21.0]), camera));
        assert!(near(sight_begins(camera, sight, [f32::NAN; 3]), camera));
    }

    #[test]
    fn a_target_out_of_reach_stays_on_the_line_of_sight() {
        let (begins, sight) = ([100.0, 100.0, 20.0], unit([3.0, 4.0, 0.0]).unwrap());
        let far = under_sight(begins, sight, None);
        assert!(near(far.end, [280.0, 340.0, 20.0]), "{:?}: it was a point 40 m ahead", far.end);
        assert!(near(far.aim, [124.0, 132.0, 20.0]));
        // Something is hit: the shot ends there; the character turns there too, but never to a point on itself.
        let hit = under_sight(begins, sight, Some([106.0, 108.0, 20.0]));
        assert!(near(hit.end, [106.0, 108.0, 20.0]) && near(hit.aim, [106.0, 108.0, 20.0]));
        let close = under_sight(begins, sight, Some([100.6, 100.8, 20.0]));
        assert!(near(close.end, [100.6, 100.8, 20.0]) && near(close.aim, [101.8, 102.4, 20.0]));
        let wild = under_sight(begins, sight, Some([f32::NAN; 3]));
        assert!(near(wild.end, far.end));
    }

    #[test]
    fn a_held_trigger_is_not_a_round() {
        let mut r = Rounds { weapon: 0, counts: false };
        // A pistol: one round counted, and the marks that stay up while the trigger is held.
        assert!(r.fired(0xA, true, true));
        assert!(!r.fired(0xA, false, true) && !r.fired(0xA, false, true));
        assert!(r.fired(0xA, true, false));
        // A weapon that never counted has only its marks; the one before starts anew.
        assert!(r.fired(0xB, false, true) && r.fired(0xB, false, true) && !r.fired(0xB, false, false));
        assert!(r.fired(0xA, false, true));
    }

    const FISTS: u32 = 0x5595_784F;

    #[test]
    fn a_weapon_put_away_is_not_in_the_hand() {
        assert!(is_in_hand(false, Some(true), Some(true)));
        assert!(is_in_hand(false, None, Some(true)) && is_in_hand(false, Some(true), None), "one of the two cannot be asked");
        assert!(!is_in_hand(false, Some(false), Some(true)), "nothing in the hand");
        assert!(!is_in_hand(false, Some(true), Some(false)), "it is on their back");
        assert!(!is_in_hand(true, Some(true), Some(true)) && !is_in_hand(true, None, None), "the fists are chosen");
        let table = RvaTable { weapon_unarmed_human: FISTS, ..RvaTable::default() };
        assert!(is_bare_hands(0, &table, 0) && is_bare_hands(0, &table, FISTS) && !is_bare_hands(0, &table, 0xA));
        // The others see bare hands then; a weapon in the hand at once, so before its first round.
        assert_eq!(weapon_to_say(0xA, false, 0, 9_000, FISTS), FISTS);
        assert_eq!(weapon_to_say(0xA, true, 0, 9_000, FISTS), 0xA);
        assert_eq!(weapon_to_say(0xA, false, 8_500, 9_000, FISTS), 0xA, "it just fired");
        assert_eq!(weapon_to_say(0xA, false, 7_500, 9_000, FISTS), FISTS);
    }

    #[test]
    fn a_sign_that_is_wrong_is_not_asked_again() {
        let mut signs = HandSigns { empty: [false; 2], wrong: [0; 2] };
        let said = [Some(false), Some(true)];
        for _ in 0..WRONG_MOST {
            assert_eq!(signs.heard(said), said);
            signs.round();
        }
        assert_eq!(signs.heard(said), [None, Some(true)]);
        // The other one is still believed, and what is right stays right.
        assert_eq!(signs.heard([Some(true), Some(false)]), [None, Some(false)]);
        assert_eq!((signs.wrong, signs.round()), ([3, 0], false));
    }

    #[test]
    fn empty_hands_fire_no_round() {
        let held = Signs { clip: false, timer: true, marks: true };
        let any = |s: Signs| s.clip || s.timer || s.marks;
        assert!(!any(signs_that_count(held, true, false)), "the trigger held, the weapon put away");
        assert!(!any(signs_that_count(Signs { clip: true, ..held }, false, true)), "fists, or a bat");
        let gun = signs_that_count(held, true, true);
        assert!(gun.timer && gun.marks && !gun.clip);
        assert!(signs_that_count(Signs { clip: true, ..held }, true, false).clip, "the magazine is never wrong");
    }

    #[test]
    fn firing_is_said_for_a_time_and_not_for_a_number_of_updates() {
        assert!(!still_said_to_fire(0, 50));
        // At 16 updates a second, two updates after the round and not eight.
        assert!(still_said_to_fire(1000, 1062) && still_said_to_fire(1000, 1125) && !still_said_to_fire(1000, 1187));
    }

    fn shot(peer_id: u32, x: f32) -> IncomingGunshotCmd {
        IncomingGunshotCmd { peer_id, target: [x, 0.0, 0.0], ..IncomingGunshotCmd::default() }
    }

    #[test]
    fn a_round_waits_as_long_as_its_players_character_is_behind() {
        let behind = |peer: u32| if peer == 1 { 100 } else { 2_000 };
        let mut waiting = Vec::new();
        assert!(shots_due(&mut waiting, &[shot(1, 1.0), shot(2, 2.0)], 1_000, behind).is_empty());
        assert!(shots_due(&mut waiting, &[shot(1, 3.0)], 1_060, behind).is_empty());
        assert_eq!(shots_due(&mut waiting, &[], 1_100, behind), [shot(1, 1.0)]);
        // Both, late or not, in the order they are due; and nobody's waits over a quarter of a second.
        assert_eq!(shots_due(&mut waiting, &[], 1_250, behind), [shot(2, 2.0), shot(1, 3.0)]);
        assert!(waiting.is_empty());
        // Too many at once: the first ones go before their time, none is lost.
        let burst: Vec<_> = (0..SHOTS_HELD + 3).map(|i| shot(1, i as f32)).collect();
        let now = shots_due(&mut waiting, &burst, 2_000, behind);
        assert_eq!((now.as_slice(), waiting.len()), (&burst[..3], SHOTS_HELD));
    }

    #[test]
    fn a_character_does_not_fire_rounds_of_its_own() {
        let running = ACT_RUN | ACT_FIRE;
        assert_eq!(flags_without_own_shots(running, true), ACT_RUN | ACT_AIM);
        assert_eq!(flags_without_own_shots(running, false), running, "a rocket is not sent as a round");
        assert_eq!(flags_without_own_shots(ACT_RUN, true), ACT_RUN);
    }

    #[test]
    fn a_character_follows_its_players_aim() {
        let at = [0.0, 0.0, 1.0];
        let turned = |deg: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            [40.0 * s, 40.0 * c, 1.0]
        };
        let moved = |deg: f32, updates: u64, fps: f32| aim_has_turned(at, turned(0.0), turned(deg), updates, 1.0 / fps, true);
        assert!(moved(8.0, 20, 60.0) && moved(-8.0, 7, 20.0), "a third of a second, whatever the updates");
        assert!(!moved(8.0, 7, 60.0) && !moved(4.0, 200, 60.0));
        assert!(!aim_has_turned(at, turned(0.0), turned(90.0), 99, 0.1, false), "it does not aim yet");
        assert!(!aim_has_turned(at, at, turned(90.0), 99, 0.1, true));
    }

    #[test]
    fn a_round_leaves_the_gun_that_is_seen() {
        let (said, hit) = ([10.0, 0.0, 1.4], [10.0, 30.0, 1.4]);
        let clear = |_: [f32; 3], _: [f32; 3]| false;
        // The character stands a metre from where its player was: the round goes from its gun to the same place.
        let (from, to, drawn) = line_of_shot(Some([11.0, 0.0, 1.4]), said, hit, clear);
        assert!(drawn && near(from, [11.0, 0.0, 1.4]));
        assert!((length(minus(to, hit)) - SHOT_PAST_M).abs() < 0.01, "a little past the surface");
        let off = minus(to, from);
        assert!((off[0] / off[1] + 1.0 / 30.0).abs() < 1e-3, "on the line through the point hit");
        // Too far from it, behind a corner, or not to be found: from where they said.
        for (muzzle, blocked) in [(Some([20.0, 0.0, 1.4]), false), (Some([11.0, 0.0, 1.4]), true), (None, false)] {
            let (from, _, drawn) = line_of_shot(muzzle, said, hit, |_, _| blocked);
            assert!(!drawn && near(from, said));
        }
        // At arm's length the two points are one.
        let (_, to, _) = line_of_shot(None, said, said, clear);
        assert!(near(to, said));
    }

    #[test]
    fn only_what_stops_a_round_short_is_in_the_way() {
        let (from, to) = ([0.0; 3], [0.0, 20.0, 0.0]);
        assert!(is_in_the_way(from, to, [0.0, 5.0, 0.0]));
        assert!(!is_in_the_way(from, to, [0.0, 19.6, 0.0]), "what was hit");
    }
}
