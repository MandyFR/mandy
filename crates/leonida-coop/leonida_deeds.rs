// What this player did to the host's cars and people: included into `hook.rs`. Written for Leonida.
//
// The host's streets are the host's: what becomes of a car or of somebody there is found in the host's game and told to
// the others. What stands for them in a guest's game was harmed there like anything of that game's, and every loss of
// health was announced as the guest's doing, fire included: a car the guest's own tram went through, or that was made
// where another stood, burned at the host's, where nothing had touched it.
//
// So now:
// - only what this player did is announced: a round of theirs, a blow, somebody run over by the vehicle they drive
//   ([`Deeds::did`]). A crash of two cars is not: their vehicle runs into the true one at the host's as well;
// - whatever else happens to one here is undone ([`street_car_harm`], [`street_person_harm`]), and neither flames nor
//   an explosion harm it: an explosion is told as itself, and harms the true one at the host's;
// - a round of another player's, fired here so that it is seen and heard, does next to no harm by itself: whoever fired
//   it says what it hit ([`harm_of_their_round`]). It counted twice.

/// The title's ways to be kept from harm, by their bits: flames, explosions, steam and smoke.
const STREET_FLAMES: u32 = 1 << 1;
const STREET_PROOFS: u32 = STREET_FLAMES | 1 << 6 | 1 << 8 | 1 << 9;

/// How long after a round, a blow or a moment at the wheel harm may still be found of it: health is looked at every four
/// to six updates.
const ROUND_COUNTS_MS: u64 = 600;
const BLOW_COUNTS_MS: u64 = 1_000;
const WHEEL_COUNTS_MS: u64 = 400;
/// A vehicle slower than this harms nobody, in metres a second.
const HARMS_M_S: f32 = 2.0;
/// Rounds spread by this much of the way, and go on this far past what they were aimed at.
const SPREAD: f32 = 0.09;
const PAST_THE_MARK_M: f32 = 4.0;
const BLOW_REACH_M: f32 = 3.2;
const ROUNDS_KEPT: usize = 12;
/// Less harm than this is not announced by itself, as before, in points of an engine's health.
const CAR_HARM_TOLD: f32 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Deed {
    Round,
    Blow,
    Wheel,
}

/// The last a player did that can harm somebody.
struct Deeds {
    rounds: Vec<(u64, [f32; 3], [f32; 3])>,
    /// When, where from, and which way.
    blow: Option<(u64, [f32; 3], [f32; 3])>,
    /// When, where their vehicle was, how far it reaches and how fast it went.
    wheel: Option<(u64, [f32; 3], f32, f32)>,
}

impl Deeds {
    const NONE: Self = Self { rounds: Vec::new(), blow: None, wheel: None };

    fn round(&mut self, now_ms: u64, from: [f32; 3], to: [f32; 3]) {
        self.rounds.retain(|r| now_ms.saturating_sub(r.0) < ROUND_COUNTS_MS);
        if self.rounds.len() >= ROUNDS_KEPT {
            self.rounds.remove(0);
        }
        self.rounds.push((now_ms, from, to));
    }

    /// Whether they fired or struck so lately that harm may still be found of it.
    fn did_lately(&self, now_ms: u64) -> bool {
        let lately = |when: u64, for_ms: u64| now_ms.saturating_sub(when) < for_ms;
        self.rounds.iter().any(|r| lately(r.0, ROUND_COUNTS_MS)) || self.blow.is_some_and(|b| lately(b.0, BLOW_COUNTS_MS))
    }

    /// Which of them can have harmed what is at `at` and reaches `reach` metres from there.
    fn did(&self, at: [f32; 3], reach: f32, now_ms: u64) -> Option<Deed> {
        let lately = |when: u64, for_ms: u64| now_ms.saturating_sub(when) < for_ms;
        let hit = |(when, from, to): &(u64, [f32; 3], [f32; 3])| {
            let way: [f32; 3] = std::array::from_fn(|i| to[i] - from[i]);
            let long = dist3m(way, [0.0; 3]).max(0.01);
            let along = (0..3).map(|i| (at[i] - from[i]) * way[i] / long).sum::<f32>().clamp(0.0, long + PAST_THE_MARK_M);
            let by: [f32; 3] = std::array::from_fn(|i| from[i] + way[i] / long * along);
            lately(*when, ROUND_COUNTS_MS) && near(by, at, reach + SPREAD * along)
        };
        if self.rounds.iter().any(hit) {
            return Some(Deed::Round);
        }
        let ahead = |from: [f32; 3], way: [f32; 3]| (0..3).map(|i| (at[i] - from[i]) * way[i]).sum::<f32>() > -0.5;
        if self.blow.is_some_and(|(when, from, way)| {
            lately(when, BLOW_COUNTS_MS) && near(from, at, reach + BLOW_REACH_M) && ahead(from, way)
        }) {
            return Some(Deed::Blow);
        }
        self.wheel
            .is_some_and(|(when, was, half, speed)| {
                lately(when, WHEEL_COUNTS_MS) && speed >= HARMS_M_S && near(was, at, half + reach + speed * 0.25)
            })
            .then_some(Deed::Wheel)
    }
}

static DEEDS: Mutex<Deeds> = Mutex::new(Deeds::NONE);

fn deeds() -> std::sync::MutexGuard<'static, Deeds> {
    DEEDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_STREET_HARM=0`: whatever happens to the host's cars and people here is announced as this player's doing, as
/// before.
fn harm_has_a_doer() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !switched("LEONIDA_ONLINE_STREET_HARM", "0"))
}

/// This player fired a round.
fn note_round(from: [f32; 3], to: [f32; 3], now_ms: u64) {
    deeds().round(now_ms, from, to);
}

/// What they do at this update. `drives`: the vehicle they drive, where it is and how it goes.
fn note_what_they_do(blow: Option<([f32; 3], [f32; 3])>, drives: Option<(u64, [f32; 3], [f32; 3])>, now_ms: u64) {
    let mut deeds = deeds();
    if let Some((from, way)) = blow {
        deeds.blow = Some((now_ms, from, way));
    }
    if let Some((vehicle, at, goes)) = drives {
        let speed = dist3m(goes, [0.0; 3]);
        // (The speed before a crash counts, not what is left of it.)
        if speed >= HARMS_M_S || deeds.wheel.is_none_or(|w| now_ms.saturating_sub(w.0) >= WHEEL_COUNTS_MS) {
            deeds.wheel = Some((now_ms, at, half_length(vehicle), speed));
        }
    }
}

fn half_length(vehicle: u64) -> f32 {
    let (low, high) = read_entity_model_bounds(vehicle);
    ((high[1] - low[1]) / 2.0).clamp(1.0, 12.0)
}

/// Only this near the player is one of the host's kept from harm: the title makes a part for each, and how many it can
/// have is not known. Further away what happens to one is undone all the same.
const KEPT_WITHIN_M: f32 = 60.0;
/// Those a part was made for, with the title's number of each.
static KEPT_FROM_HARM: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

fn how_many_are_kept(base: u64, rvas: &RvaTable) -> usize {
    let mut kept = KEPT_FROM_HARM.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|k| still_stands(base, rvas, k.0, k.1));
    kept.len()
}

/// Neither flames nor explosions harm one of the host's here, but for the flames the host has it in.
fn keep_street_thing(base: u64, rvas: &RvaTable, entity: u64, burns: bool, player: [f32; 3]) {
    if !harm_has_a_doer() || rvas.fn_set_damage_proof_comp_flag == 0 || rvas.fn_get_or_create_damage_proof_comp == 0 {
        return;
    }
    if !trainer::read_entity_basis_and_pos(entity, rvas).is_some_and(|(_, _, _, at)| near(at, player, KEPT_WITHIN_M)) {
        return;
    }
    let wants = if burns { STREET_PROOFS & !STREET_FLAMES } else { STREET_PROOFS };
    let has = |comp: u64| trainer::safe_read::<u32>((comp + 0x10) as usize).unwrap_or(0) & STREET_PROOFS;
    let known = proofs_of(base, rvas, entity_number(rvas, entity));
    if known.is_some_and(|comp| has(comp) == wants) {
        return;
    }
    if known.is_none() {
        let mut kept = KEPT_FROM_HARM.lock().unwrap_or_else(|e| e.into_inner());
        kept.retain(|k| k.0 != entity && entity_number(rvas, k.0) == k.1);
        kept.push((entity, entity_number(rvas, entity)));
    }
    set_harm(base, rvas, entity, wants, true);
    set_harm(base, rvas, entity, STREET_PROOFS & !wants, false);
}

/// The player took it: flames and explosions harm it again, as they do any vehicle of theirs.
fn no_longer_kept_from_harm(base: u64, rvas: &RvaTable, entity: u64) {
    KEPT_FROM_HARM.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| k.0 != entity);
    if proofs_of(base, rvas, entity_number(rvas, entity)).is_some() {
        set_proofs_of(base, rvas, entity, STREET_PROOFS, false);
    }
}

/// The engine of one of the host's cars here: what this player did to it is announced, and the rest undone.
fn street_car_harm(base: u64, rvas: &RvaTable, slot: &mut CoopWorldSyncSlot, player: [f32; 3], tick: u64, now_ms: u64) {
    // (What is left of a wreck burns out by itself; one that blew up by the host's word may not be said to be one yet.)
    if is_a_wreck_there(slot) {
        return;
    }
    let burns = slot.veh_flags & crate::coop::WORLD_ENT_FLAG_VEH_ON_FIRE != 0;
    keep_street_thing(base, rvas, slot.ent_ptr, burns, player);
    let Some(is) = read_veh_engine_hp_direct(base, rvas, slot.ent_ptr) else { return };
    if slot.spawned_at_tick == 0 || tick.saturating_sub(slot.spawned_at_tick) < 12 || is > slot.last_veh_hp {
        slot.last_veh_hp = is;
        return;
    }
    let lost = slot.last_veh_hp - is;
    let theirs = harm_has_a_doer().then(|| {
        let at = trainer::read_entity_basis_and_pos(slot.ent_ptr, rvas).map_or(slot.target_pos, |(_, _, _, at)| at);
        deeds().did(at, half_length(slot.ent_ptr) + 0.5, now_ms)
    });
    match theirs {
        None if (CAR_HARM_TOLD..=4_000.0).contains(&lost) => {
            let mut flags = 0u8;
            if is_entity_on_fire_safe(base, rvas, slot.ent_ptr) {
                flags |= crate::coop::VEH_DMG_FLAG_ON_FIRE;
            }
            if is <= 0.0 {
                flags |= crate::coop::VEH_DMG_FLAG_WRECKED;
            }
            crate::coop::send_world_veh_damage(slot.net_id, lost, flags);
            slot.last_veh_hp = is;
        }
        Some(Some(Deed::Round | Deed::Blow)) if (CAR_HARM_TOLD..=4_000.0).contains(&lost) => {
            // (Whether it burns or is a wreck by that is found at the host's.)
            crate::coop::send_world_veh_damage(slot.net_id, lost, 0);
            slot.last_veh_hp = is;
        }
        Some(None | Some(Deed::Wheel)) if lost >= 1.0 => {
            set_engine_health(base, rvas, slot.ent_ptr, slot.last_veh_hp);
            note_undone();
        }
        _ => {}
    }
    if harm_has_a_doer() && !burns && is_entity_on_fire_safe(base, rvas, slot.ent_ptr) {
        let _ = stop_entity_fire_safe(base, rvas, slot.ent_ptr);
        note_undone();
    }
}

/// What one of the host's cars here can be that the host's own is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Otherwise {
    Wreck,
    /// On its side, its nose or its roof.
    Lies,
    /// Somebody: far under where the host has them (`leonida_fell.rs`).
    Fell,
    /// Somebody: hurt, and the title does not mend them.
    Hurt,
}

/// Those that are: the title's number, which of the two, since when, and when that was looked at last.
static OTHERWISE: Mutex<Vec<(u32, Otherwise, u64, u64)>> = Mutex::new(Vec::new());
const OTHERWISE_KEPT_MS: u64 = 2_500;

/// For how long car `number` has been that, by what it `is` now.
fn otherwise_for(number: u32, what: Otherwise, is: bool, now_ms: u64) -> u64 {
    let mut all = OTHERWISE.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|o| now_ms.saturating_sub(o.3) < OTHERWISE_KEPT_MS && (is || (o.0, o.1) != (number, what)));
    if !is {
        return 0;
    }
    if let Some(one) = all.iter_mut().find(|o| (o.0, o.1) == (number, what)) {
        one.3 = now_ms;
        return now_ms.saturating_sub(one.2);
    }
    all.push((number, what, now_ms, now_ms));
    0
}

/// A wreck here that is none at the host's is made again after this: if this player did it, the host's blows up by then too.
const WRECK_WAITS_MS: u64 = 2_000;
/// No farther from the player than this, and no more than one in so long: a street that wrecks them all is not made anew all
/// the time.
const REMADE_WITHIN_M: f32 = 120.0;
const REMADE_EVERY_MS: u64 = 500;
static REMADE_LAST_MS: AtomicU64 = AtomicU64::new(0);
/// Nor one the player stands beside, on foot: they may have its door in their hand.
const AT_ITS_DOOR_M: f32 = 3.0;

/// Whether one of the host's cars is a wreck there: the host told of its explosion, or says that it is one and that it burns.
/// Its mark alone is not enough: an older host has it on each car whose engine runs, and none of those burns.
fn is_a_wreck_there(slot: &CoopWorldSyncSlot) -> bool {
    use crate::coop::{WORLD_ENT_FLAG_VEH_ON_FIRE as BURNS, WORLD_ENT_FLAG_VEH_WRECKED as WRECK};
    slot.applied_veh_flags & WRECK != 0 || slot.veh_flags & (WRECK | BURNS) == WRECK | BURNS
}

/// The mark of a wreck where it is not believed, for what is done by the marks of a car of the host's.
fn wreck_not_believed(slot: &CoopWorldSyncSlot) -> u8 {
    if is_a_wreck_there(slot) { 0 } else { crate::coop::WORLD_ENT_FLAG_VEH_WRECKED }
}

/// Whether one of the host's cars blew up here alone. Its health can be given back, but it stays black, and drove on so.
fn street_car_is_lost(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, player: [f32; 3], now_ms: u64) -> bool {
    if !harm_has_a_doer()
        || !near(slot.target_pos, player, REMADE_WITHIN_M)
        || slot.is_mission
        || slot.veh_flags & crate::coop::WORLD_ENT_FLAG_VEH_WRECKED != 0
        || !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, slot.ent_ptr)
    {
        return false;
    }
    if near(slot.target_pos, player, AT_ITS_DOOR_M) && read_current_vehicle(base, rvas).unwrap_or(0) == 0 {
        return false;
    }
    let number = entity_number(rvas, slot.ent_ptr);
    let is = has_blown_up(base, rvas, slot.ent_ptr);
    if is {
        say_what_wrecked(base, rvas, slot, player, now_ms);
    }
    let lost = otherwise_for(number, Otherwise::Wreck, is, now_ms) >= WRECK_WAITS_MS
        && now_ms.saturating_sub(REMADE_LAST_MS.load(Ordering::Relaxed)) >= REMADE_EVERY_MS;
    if lost {
        REMADE_LAST_MS.store(now_ms, Ordering::Relaxed);
        note_undone();
    }
    lost
}

/// Whether the host's car can be made where this wreck stands. One made for the session goes. One of this game's own world
/// that a player had left, and that stood for the host's since, stays, as everything of that world does, and as long as it
/// was there none was made: it is out of sight until the streets are the guest's own again.
fn makes_room_for_the_hosts(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    if made_here(rvas, veh) {
        return true;
    }
    put_out_of_sight(base, rvas, veh);
    those_out_of_sight().contains(&veh)
}

/// With a host that does not say how they are turned: one that is driven faster than this there stands on its wheels, in
/// metres a second.
const ON_ITS_WHEELS_M_S: f32 = 3.0;
/// How far a car's own up goes along that of the host's, below which it lies here otherwise than there, and for how long
/// it may.
const LIES_BELOW: f32 = 0.45;
const LIES_FOR_MS: u64 = 500;

/// One of the host's cars that was knocked over here alone, now at `at`, is put as it is there, on its wheels or on its
/// roof: whether it was. Its place and its way were followed, and it went on so as it had fallen.
fn stands_up_again(
    base: u64,
    rvas: &RvaTable,
    slot: &CoopWorldSyncSlot,
    (at, heading, goes): ([f32; 3], f32, [f32; 3]),
    now_ms: u64,
) -> bool {
    use crate::coop::WORLD_ENT_FLAG_HAS_DRIVER;
    let told = crate::coop::leonida_lean_of(slot.net_id);
    let driven = slot.veh_flags & WORLD_ENT_FLAG_HAS_DRIVER != 0 && !is_a_wreck_there(slot);
    let drives = driven && !near(goes, [0.0; 3], ON_ITS_WHEELS_M_S);
    if !harm_has_a_doer() || told.is_none() && !drives {
        return false;
    }
    let [pitch, roll] = told.unwrap_or_default();
    let (right, ahead, to) = build_basis_from_yaw_pitch_roll(heading, pitch, roll);
    let Some((_, _, up, _)) = trainer::read_entity_basis_and_pos(slot.ent_ptr, rvas) else { return false };
    let number = entity_number(rvas, slot.ent_ptr);
    if otherwise_for(number, Otherwise::Lies, dot_of(up, to) < LIES_BELOW, now_ms) < LIES_FOR_MS
        || matches!(read_vehicle_type(slot.ent_ptr, rvas), Some(1 | 5 | 6 | 9..=11))
    {
        return false;
    }
    if !write_entity_matrix_3d_safe(base, rvas, slot.ent_ptr, right, ahead, to, at) {
        return false;
    }
    if !set_entity_vel_and_ang_vel_native(base, rvas, slot.ent_ptr, goes, [0.0; 3]) {
        set_entity_velocity_native(base, rvas, slot.ent_ptr, goes);
    }
    otherwise_for(number, Otherwise::Lies, false, now_ms);
    note_undone();
    true
}

/// One that stood here for less than this, in updates, when the host says it is a wreck may have been one for long.
const STOOD_HERE: u64 = 30;

/// The host says for the first time that one of its cars is a wreck: the one here blows up too, once, for the host's own
/// explosion does it nothing. `spared`: this player and the vehicle they are in, where the players leave each other alone.
/// (They were spared always, and by that from the rocket that hit the car as well: who stood beside it had nothing.)
fn the_hosts_car_blew_up(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, tick: u64, spared: Option<(u64, u64)>) {
    if !harm_has_a_doer() || tick.saturating_sub(slot.spawned_at_tick) < STOOD_HERE {
        return;
    }
    if let Some((ped, vehicle)) = spared {
        shield_from_blast(base, rvas, ped, vehicle);
    }
    let marked = slot.veh_flags & crate::coop::WORLD_ENT_FLAG_VEH_WRECKED != 0;
    say_blown_up(rvas, slot.ent_ptr, if marked { "the host's is a wreck that burns" } else { "the host told of its explosion" }, 0);
    blow_up(base, rvas, slot.ent_ptr);
}

/// The one here of a car the host told of is this near to where that blew up: it goes some tenths of a second behind.
const WENT_UP_WITHIN_M: f32 = 3.0;

/// The host tells of the explosion of one of its cars at `at`: whether that car stands here. It blows up now, and not again
/// when the host says that it is a wreck, half a second later; nor is there an explosion beside it, which made two.
fn the_hosts_car_goes_up(
    base: u64,
    rvas: &RvaTable,
    at: [f32; 3],
    tick: u64,
    in_it: u64,
    spared: Option<(u64, u64)>,
) -> bool {
    use crate::coop::WORLD_ENT_FLAG_VEH_WRECKED;
    if !harm_has_a_doer() || crate::coop::is_world_sync_authority() {
        return false;
    }
    let Ok(mut slots) = COOP_WORLD_SYNC_ENTS.try_lock() else { return false };
    let off = |slot: &CoopWorldSyncSlot| {
        let stands = slot.is_veh
            && slot.ent_ptr != in_it
            && tick.saturating_sub(slot.spawned_at_tick) >= STOOD_HERE
            && trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, slot.ent_ptr);
        let is = if stands { trainer::read_entity_basis_and_pos(slot.ent_ptr, rvas) } else { None };
        is.map(|(_, _, _, is)| dist3m(is, at)).filter(|m| *m <= WENT_UP_WITHIN_M)
    };
    let nearest = slots.iter_mut().filter_map(|slot| Some((off(slot)?, slot))).min_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, slot)) = nearest else { return false };
    if slot.applied_veh_flags & WORLD_ENT_FLAG_VEH_WRECKED == 0 {
        call_damage_proof(base, rvas, slot.ent_ptr, false);
        apply_coop_remote_veh_engine_audio(base, rvas, slot.ent_ptr, false);
        the_hosts_car_blew_up(base, rvas, slot, tick, spared);
        slot.applied_veh_flags |= WORLD_ENT_FLAG_VEH_WRECKED;
    }
    true
}

fn set_engine_health(base: u64, rvas: &RvaTable, veh: u64, to: f32) {
    if rvas.fn_get_veh_damage_comp == 0 {
        return;
    }
    // SAFETY: the title's own look-up, by the number of a vehicle, as `read_veh_engine_hp_direct` makes it.
    let part_of: extern "system" fn(u32) -> u64 =
        unsafe { std::mem::transmute((base + rvas.fn_get_veh_damage_comp) as usize) };
    let part = part_of(entity_number(rvas, veh));
    if part > 0x10000 {
        let _ = trainer::safe_write::<f32>((part + 0xa4) as usize, to);
    }
}

/// One of the host's people here, before their health is announced: what this player did not do to them is undone.
fn street_person_harm(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, player: [f32; 3], now_ms: u64) -> HarmFound {
    if !harm_has_a_doer() {
        return HarmFound::Theirs;
    }
    keep_street_thing(base, rvas, slot.ent_ptr, false, player);
    let dead = is_ped_dead_safe(base, rvas, slot.ent_ptr) || fell_after_fire(rvas, slot.ent_ptr);
    let is_hurt = || read_ped_health(base, rvas, slot.ent_ptr).is_some_and(|(is, _)| slot.last_hp - is >= 1.0);
    if !dead && !is_hurt() {
        return HarmFound::Nothing;
    }
    let at = trainer::read_entity_basis_and_pos(slot.ent_ptr, rvas).map_or(slot.target_pos, |(_, _, _, at)| at);
    let number = entity_number(rvas, slot.ent_ptr);
    // (Not what a fall under the street takes from whom they hurt before.)
    let comes_of_it = || slot.target_pos[2] - at[2] <= FELL_M && was_hurt_by_them(number, now_ms);
    if deeds().did(at, 1.2, now_ms).is_some() || comes_of_it() {
        note_hurt_by_them(number, now_ms);
        return HarmFound::Theirs;
    }
    note_undone();
    if dead {
        return HarmFound::Lost;
    }
    set_character_health(base, rvas, slot.ent_ptr, slot.last_hp);
    // (The title does not give it back to somebody who has next to none left: they lie there, and die of it. Whom the host has
    // lying is not made anew, on their feet, to be put down by its next word.)
    let is_so = is_hurt() && !who_lies().iter().any(|f| f.net_id == slot.net_id);
    let hurt_for = otherwise_for(number, Otherwise::Hurt, is_so, now_ms);
    if hurt_for >= HURT_FOR_MS { HarmFound::Lost } else { HarmFound::Undone }
}

/// Whom this player hurt, by the title's number, and when they lost by it last. A deed is known by where it was and for half a
/// second: whoever is shot goes down and bleeds, whoever is run over comes down again somewhere else, and dies of it seconds later.
/// That was nobody's doing then, and they were made anew, on their feet, before who had shot them.
static HURT_BY_THEM: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());
/// What they lose within so long of the last they lost by it comes of it as well.
const HURT_BY_THEM_MS: u64 = 10_000;

fn note_hurt_by_them(number: u32, now_ms: u64) {
    let mut all = HURT_BY_THEM.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|h| h.0 != number && now_ms.saturating_sub(h.1) < HURT_BY_THEM_MS);
    all.push((number, now_ms));
}

fn was_hurt_by_them(number: u32, now_ms: u64) -> bool {
    let all = HURT_BY_THEM.lock().unwrap_or_else(|e| e.into_inner());
    number != 0 && all.iter().any(|h| h.0 == number && now_ms.saturating_sub(h.1) < HURT_BY_THEM_MS)
}

/// What a look at the health of somebody of the host's found here. Only what is this player's doing is told to the host. That
/// this was not so was not said of one whose health the title did not take back: it was looked at once more, and told as theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HarmFound {
    Nothing,
    Theirs,
    /// Nobody did it: what they had is given back to them.
    Undone,
    /// They are dead of it here alone, or as good as: they are made anew.
    Lost,
}

/// Hurt here alone for so long, and not to be mended.
const HURT_FOR_MS: u64 = 1_000;

/// What was taken from the host's people here for a word of theirs, by the host's number: who it was, how much was left of
/// them by that word, and when.
static HARM_GIVEN: Mutex<std::collections::BTreeMap<u32, (u32, u8, u64)>> = Mutex::new(std::collections::BTreeMap::new());
/// Somebody here who does not take it is tried again after this, as they were before that word came a few times over.
const HARM_GIVEN_AGAIN_MS: u64 = 2_500;

/// Whether what the host says is left of `number`, `left` hundredths, is to be made so for `ped` here: once for each word of
/// it, however often it comes. (Whoever does not take it would flinch each time.)
fn is_a_new_harm(rvas: &RvaTable, number: u32, ped: u64, left: u8, now_ms: u64) -> bool {
    let is = entity_number(rvas, ped);
    let mut given = HARM_GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    given.retain(|_, one| now_ms.saturating_sub(one.2) < HARM_GIVEN_AGAIN_MS);
    let new = given.get(&number).is_none_or(|one| (one.0, one.1) != (is, left));
    if new {
        given.insert(number, (is, left, now_ms));
    }
    new
}

fn set_character_health(base: u64, rvas: &RvaTable, ped: u64, to: f32) {
    if rvas.fn_get_ped_health_comp == 0 || rvas.fn_health_comp_set_health == 0 {
        return;
    }
    // SAFETY: the title's own calls, as `apply_network_damage_to_ped` makes them.
    let (of, set): (extern "system" fn(u64, u8) -> u64, extern "system" fn(u64, f32, u32)) = unsafe {
        (
            std::mem::transmute((base + rvas.fn_get_ped_health_comp) as usize),
            std::mem::transmute((base + rvas.fn_health_comp_set_health) as usize),
        )
    };
    let health = of(ped, 0);
    if health > 0x10000 {
        set(health, to, 0);
    }
}

/// Whether the harm to who drives one of the host's cars here, now at `ped`, is this player's doing, or comes of it.
fn driver_harm_is_theirs(rvas: &RvaTable, ped: u64, now_ms: u64) -> bool {
    let number = entity_number(rvas, ped);
    let is = !harm_has_a_doer()
        || trainer::read_entity_basis_and_pos(ped, rvas)
            .is_some_and(|(_, _, _, at)| deeds().did(at, 1.5, now_ms) == Some(Deed::Round))
        || was_hurt_by_them(number, now_ms);
    if is {
        note_hurt_by_them(number, now_ms);
    }
    is
}

/// How often something that happened to one of the host's here alone was undone: said at the first, the second, the fourth.
fn note_undone() {
    static TIMES: AtomicU64 = AtomicU64::new(0);
    let times = TIMES.fetch_add(1, Ordering::Relaxed) + 1;
    if times.is_power_of_two() {
        tracing::info!(target: "leonida_coop::meter", "online: harm to the host's streets that nobody did, undone here: {times} so far");
    }
}

/// The harm of a round another player fired, from `from` to `to`, in this game: they say what it hit of the streets, so it
/// does no more than break what it hits. What it may hit besides is found here: this player, at `me`, where the players
/// may, and always their vehicle, `mine`: where it is and how far it reaches.
fn harm_of_their_round(
    harm: f32,
    (from, to): ([f32; 3], [f32; 3]),
    me: [f32; 3],
    may_hit_me: bool,
    mine: Option<([f32; 3], f32)>,
) -> f32 {
    if !harm_has_a_doer() || !crate::coop::proximity_traffic_sync_enabled() {
        return harm;
    }
    let mut line = Deeds::NONE;
    line.round(1, from, to);
    let hits_mine = mine.is_some_and(|(at, reach)| line.did(at, reach, 1).is_some());
    if hits_mine || may_hit_me && line.did(me, 1.5, 1).is_some() { harm } else { 1.0 }
}

/// Where this player's vehicle is, the one they are in or were in last, and how far it reaches.
fn own_vehicle_reach(base: u64, rvas: &RvaTable, local_veh: u64) -> Option<([f32; 3], f32)> {
    let last = || COOP_LAST_LOCAL_VEH.lock().unwrap_or_else(|e| e.into_inner()).0;
    // (The one whose harm is told from here, if it is not the one they are in.)
    let told = crate::coop::leonida_tells_harm_of();
    let veh = [local_veh, told].into_iter().find(|v| *v > 0x10000).unwrap_or_else(last);
    if !trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh) {
        return None;
    }
    let (_, _, _, at) = trainer::read_entity_basis_and_pos(veh, rvas)?;
    Some((at, half_length(veh) + 0.5))
}

#[cfg(test)]
mod leonida_deeds_tests {
    use super::fake_title::{self, BASE, Did, Kind, health, set_health_to, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    /// How much is left of one of the host's people is said a few times over, and made so here once: whoever does not take it
    /// is tried again no oftener than when it was said every three seconds.
    #[test]
    fn a_harm_that_is_said_again_is_no_other_harm() {
        let t = title();
        HARM_GIVEN.lock().unwrap().clear();
        let ped = t.make(Kind::Ped, HERE);
        let mut new = |left: u8, ms: u64| is_a_new_harm(&t.table, 77, ped, left, ms);
        assert!(new(60, 1_000));
        assert!(SAID_AGAIN_AFTER_MS.iter().filter(|after| **after < 2_000).all(|after| !new(60, 1_000 + after)));
        assert!(new(40, 2_600) && !new(40, 2_650), "they are hurt again");
        assert!(new(40, 2_600 + HARM_GIVEN_AGAIN_MS));
        fake_title::renumber(ped);
        assert!(is_a_new_harm(&t.table, 77, ped, 40, 5_200), "another stands for them here");
    }

    /// One of the host's cars is spared while the traffic has it, and no more once this player drives it.
    #[test]
    fn a_car_taken_from_the_traffic_blows_up_again() {
        const ROUNDS: u32 = 1;
        let t = title();
        let car = t.make(Kind::Vehicle, HERE);
        fake_title::set_proofs(car, ROUNDS);
        keep_street_thing(BASE, &t.table, car, false, at(5.0));
        assert_eq!(fake_title::proofs(car), ROUNDS | STREET_PROOFS);
        no_longer_kept_from_harm(BASE, &t.table, car);
        assert_eq!(fake_title::proofs(car), ROUNDS, "and nothing else of it is touched");
        assert!(KEPT_FROM_HARM.lock().unwrap().iter().all(|k| k.0 != car));
    }

    static WENT_UP: Mutex<Vec<u64>> = Mutex::new(Vec::new());

    extern "system" fn goes_up(vehicle: u64, _: u32, _: u64, _: *const [u64; 3]) {
        WENT_UP.lock().unwrap().push(vehicle);
    }

    fn slot(entity: u64, is_veh: bool) -> CoopWorldSyncSlot {
        let mut slot = leonida_streets_tests::slot(7, at(20.0));
        (slot.ent_ptr, slot.is_veh, slot.spawned_at_tick, slot.last_hp, slot.last_veh_hp) = (entity, is_veh, 1, 200.0, 1_000.0);
        slot
    }

    #[test]
    fn a_round_harms_what_is_on_its_way_and_a_blow_who_is_in_front() {
        let mut deeds = Deeds::NONE;
        deeds.round(1_000, HERE, at(20.0));
        let person = |place: [f32; 3], now| deeds.did(place, 1.2, now);
        assert_eq!(person(at(20.0), 1_100), Some(Deed::Round));
        assert_eq!(person(at(10.0), 1_100), Some(Deed::Round), "in between");
        assert_eq!(person([HERE[0] + 20.0, HERE[1] + 8.0, HERE[2]], 1_100), None, "beside it");
        assert_eq!(person(at(40.0), 1_100), None, "behind what it was fired at");
        assert_eq!(person(at(20.0), 1_700), None, "long ago");
        deeds = Deeds::NONE;
        deeds.blow = Some((1_000, HERE, [1.0, 0.0, 0.0]));
        assert_eq!([at(2.0), at(-3.0), at(9.0)].map(|p| deeds.did(p, 1.2, 1_200)), [Some(Deed::Blow), None, None]);
        deeds = Deeds::NONE;
        deeds.wheel = Some((1_000, HERE, 2.4, 14.0));
        assert_eq!([at(4.0), at(20.0)].map(|p| deeds.did(p, 1.2, 1_200)), [Some(Deed::Wheel), None]);
    }

    /// The guest's tram went through a car of the host's, or it was made where another stood: at the host's it has nothing.
    #[test]
    fn harm_that_nobody_did_is_undone_and_not_announced() {
        let mut t = title();
        t.table.leonida_set_rva("vehicle_blow_up", goes_up as *const () as u64 - BASE);
        WENT_UP.lock().unwrap().clear();
        *deeds() = Deeds::NONE;
        t.player(HERE);
        let car = t.make(Kind::Vehicle, at(20.0));
        let mut its = slot(car, true);
        set_health_to(car, 400.0);
        street_car_harm(BASE, &t.table, &mut its, HERE, 100, 5_000);
        assert_eq!((health(car), its.last_veh_hp), (1_000.0, 1_000.0));
        // The guest runs into it: the host's own car is run into there.
        note_what_they_do(None, Some((car, at(17.0), [15.0, 0.0, 0.0])), 6_000);
        set_health_to(car, 700.0);
        street_car_harm(BASE, &t.table, &mut its, HERE, 106, 6_100);
        assert_eq!(health(car), 1_000.0);
        // They fire at it: it is announced (its harm stays).
        note_round(HERE, at(20.0), 7_000);
        set_health_to(car, 700.0);
        street_car_harm(BASE, &t.table, &mut its, HERE, 112, 7_100);
        assert_eq!((health(car), its.last_veh_hp), (700.0, 700.0));
        assert_eq!(fake_title::proofs(car) & STREET_PROOFS, STREET_PROOFS, "neither flames nor explosions harm it");
        // The host has it in flames.
        its.veh_flags |= crate::coop::WORLD_ENT_FLAG_VEH_ON_FIRE;
        street_car_harm(BASE, &t.table, &mut its, HERE, 118, 7_200);
        assert_eq!(fake_title::proofs(car) & STREET_PROOFS, STREET_PROOFS & !STREET_FLAMES);
        assert_eq!(t.did(), []);
        assert_eq!(how_many_are_kept(BASE, &t.table), 1);
        // The host's blew up: so does this one, and its harm is nobody's to undo.
        its.veh_flags = crate::coop::WORLD_ENT_FLAG_VEH_WRECKED;
        the_hosts_car_blew_up(BASE, &t.table, &its, 200, None);
        assert_eq!(*WENT_UP.lock().unwrap(), [car]);
        set_health_to(car, 0.0);
        street_car_harm(BASE, &t.table, &mut its, HERE, 206, 7_300);
        assert_eq!(health(car), 0.0);
        // One that was a wreck already when it was made here is not blown up a second time.
        (its.ent_ptr, its.spawned_at_tick) = (t.make(Kind::Vehicle, at(15.0)), 200);
        the_hosts_car_blew_up(BASE, &t.table, &its, 206, None);
        assert_eq!(*WENT_UP.lock().unwrap(), [car]);
        // One far down the street has no part made for it.
        let far = t.make(Kind::Vehicle, at(90.0));
        street_car_harm(BASE, &t.table, &mut slot(far, true), HERE, 124, 7_300);
        assert_eq!((fake_title::proofs(far), how_many_are_kept(BASE, &t.table)), (0, 1));
    }

    /// A rocket hits one of the host's cars beside the guest: that explosion hurts the guest, and the car's, which goes up
    /// at once and only once, does not keep them from it. Where the players leave each other alone neither does.
    #[test]
    fn a_car_the_host_told_of_goes_up_once_and_spares_only_who_is_to_be() {
        use crate::coop::WORLD_ENT_FLAG_VEH_WRECKED;
        let mut t = title();
        t.table.leonida_set_rva("vehicle_blow_up", goes_up as *const () as u64 - BASE);
        WENT_UP.lock().unwrap().clear();
        *deeds() = Deeds::NONE;
        forget_harm(BASE, &t.table);
        let me = t.player(HERE);
        let [beside, further] = [3.0, 9.0].map(|m| t.make(Kind::Vehicle, at(m)));
        *COOP_WORLD_SYNC_ENTS.lock().unwrap() = vec![slot(further, true), slot(beside, true)];
        let told = |m: f32, tick: u64, spared| the_hosts_car_goes_up(BASE, &t.table, at(m), tick, 0, spared);
        let went_up = || std::mem::take(&mut *WENT_UP.lock().unwrap());
        assert!(!told(30.0, 100, None) && !told(3.0, 20, None) && went_up().is_empty(), "none is there, or not for long");
        assert!(told(4.2, 100, None));
        assert_eq!((went_up(), fake_title::proofs(me) & BLASTS), (vec![beside], 0), "it does not keep them from anything");
        // Told of again, or a wreck by the host's word at last: it lies there.
        assert!(told(3.0, 110, None) && went_up().is_empty());
        {
            let mut slots = COOP_WORLD_SYNC_ENTS.lock().unwrap();
            let its = &mut slots[1];
            set_health_to(beside, 0.0);
            street_car_harm(BASE, &t.table, its, HERE, 112, 9_000);
            assert_eq!(health(beside), 0.0, "before the host says so, it is not made whole");
            its.veh_flags = WORLD_ENT_FLAG_VEH_WRECKED;
            assert_eq!(its.veh_flags & !its.applied_veh_flags, 0, "it is no news");
        }
        assert!(told(9.0, 120, Some((me, 0))));
        assert_eq!((went_up(), fake_title::proofs(me) & BLASTS), (vec![further], BLASTS));
        COOP_WORLD_SYNC_ENTS.lock().unwrap().clear();
        forget_harm(BASE, &t.table);
    }

    /// From the host's own car to the guest's: one whose engine runs, and one that blew up. `goes_up` is the guest's title.
    #[test]
    fn a_car_of_the_hosts_that_starts_stays_whole_and_one_that_blew_up_goes_up_once() {
        use crate::coop::{WORLD_ENT_FLAG_VEH_ON_FIRE as BURNS, WORLD_ENT_FLAG_VEH_WRECKED as WRECK};
        let mut t = title();
        t.table.leonida_set_rva("vehicle_blow_up", goes_up as *const () as u64 - BASE);
        WENT_UP.lock().unwrap().clear();
        *deeds() = Deeds::NONE;
        forget_harm(BASE, &t.table);
        let [hosts, here] = [8.0, 20.0].map(|m| t.make(Kind::Vehicle, at(m)));
        let mut its = slot(here, true);
        // (As the session's own step does with the marks it hears.)
        let hears = |its: &mut CoopWorldSyncSlot, flags: u8, tick: u64| {
            its.veh_flags = flags;
            let news = its.veh_flags & !its.applied_veh_flags & !wreck_not_believed(its);
            if news & WRECK != 0 {
                the_hosts_car_blew_up(BASE, &t.table, its, tick, None);
            }
            its.applied_veh_flags |= news;
            std::mem::take(&mut *WENT_UP.lock().unwrap())
        };
        fake_title::set_ignition(hosts, false);
        assert_eq!(vehicle_state(BASE, &t.table, hosts).flags & WRECK, 0);
        fake_title::set_ignition(hosts, true);
        let flags = vehicle_state(BASE, &t.table, hosts).flags;
        assert_eq!((flags & WRECK, hears(&mut its, flags, 100)), (0, vec![]), "it starts, and is no wreck");
        // An older host says that it is one.
        assert_eq!(hears(&mut its, WRECK, 110), []);
        assert!(!is_a_wreck_there(&its) && its.applied_veh_flags & WRECK == 0);
        // It blows up.
        fake_title::set_wreck(hosts, true);
        let flags = vehicle_state(BASE, &t.table, hosts).flags;
        assert_eq!(flags & WRECK, WRECK);
        assert_eq!(hears(&mut its, flags | BURNS, 120), [here]);
        assert_eq!((hears(&mut its, flags | BURNS, 130), hears(&mut its, flags, 140)), (vec![], vec![]), "once");
        assert!(is_a_wreck_there(&its), "though it has burnt out");
        forget_harm(BASE, &t.table);
    }

    /// It blew up here alone: it is made again, once the host had the time to say that its own did too.
    #[test]
    fn a_wreck_that_is_none_at_the_hosts_is_made_again() {
        let t = title();
        OTHERWISE.lock().unwrap().clear();
        REMADE_LAST_MS.store(0, Ordering::Relaxed);
        let car = t.make(Kind::Vehicle, at(20.0));
        let mut its = slot(car, true);
        let looks = |its: &CoopWorldSyncSlot, from: u64, to: u64| {
            (from..to).step_by(200).find(|ms| street_car_is_lost(BASE, &t.table, its, HERE, *ms))
        };
        assert_eq!(looks(&its, 1_000, 9_000), None, "it is whole");
        fake_title::set_wreck(car, true);
        assert_eq!(looks(&its, 9_000, 20_000), Some(11_000));
        assert!(!street_car_is_lost(BASE, &t.table, &its, HERE, 11_200), "one at a time");
        its.target_pos = at(300.0);
        assert_eq!(looks(&its, 12_000, 19_000), None, "far down the street");
        its.target_pos = at(20.0);
        // The host's is one as well, or it is of a mission.
        its.veh_flags = crate::coop::WORLD_ENT_FLAG_VEH_WRECKED;
        assert_eq!(looks(&its, 20_000, 30_000), None);
        (its.veh_flags, its.is_mission) = (0, true);
        assert_eq!(looks(&its, 30_000, 40_000), None);
    }

    /// The host told of its explosion, and has it whole since: the one that is made in its place counts as no wreck by what was
    /// said of the last. The whole update of the engine at a guest's.
    #[test]
    fn one_made_in_the_place_of_a_wreck_has_none_of_its_marks() {
        let mut t = title();
        t.has_bodies();
        crate::coop::leonida_a_guests_session_for_tests(true);
        *deeds() = Deeds::NONE;
        OTHERWISE.lock().unwrap().clear();
        REMADE_LAST_MS.store(0, Ordering::Relaxed);
        t.player(HERE);
        let car = t.make(Kind::Vehicle, at(20.0));
        fake_title::set_wreck(car, true);
        let mut its = slot(car, true);
        (its.spawned_at_tick, its.applied_veh_flags) = (1, crate::coop::WORLD_ENT_FLAG_VEH_WRECKED);
        assert!(is_a_wreck_there(&its));
        *COOP_WORLD_SYNC_ENTS.lock().unwrap() = vec![its];
        COOP_DIAG_WORLD_SYNC_ENTS.store(1, Ordering::SeqCst);
        let began = Instant::now();
        let mut tick = 100;
        let marks = loop {
            tick += 1;
            COOP_WORLD_SYNC_ENTS.lock().unwrap().iter_mut().for_each(|s| s.last_rx_instant = Instant::now());
            step_coop_main_tick(BASE, &t.table, tick);
            let is = COOP_WORLD_SYNC_ENTS.lock().unwrap().iter().map(|s| (s.ent_ptr, s.applied_veh_flags)).next();
            match is {
                Some((one, marks)) if one != car => break Some(marks),
                Some(_) if began.elapsed() < Duration::from_millis(3 * WRECK_WAITS_MS) => {}
                _ => break None,
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        COOP_WORLD_SYNC_ENTS.lock().unwrap().clear();
        COOP_DIAG_WORLD_SYNC_ENTS.store(0, Ordering::SeqCst);
        crate::coop::leonida_a_guests_session_for_tests(false);
        assert_eq!(marks, Some(0));
    }

    /// The wreck is a car of the guest's own world, left by a player and the host's since: it is out of sight, and the
    /// host's is made in its place.
    #[test]
    fn a_wreck_of_the_guests_own_world_makes_room_too() {
        let t = title();
        OUT_OF_SIGHT.lock().unwrap().clear();
        t.player(HERE);
        let car = t.make(Kind::Vehicle, at(20.0));
        let what_for = || {
            let around = cars_of_others(BASE, &t.table, at(20.0), 30.0, &[]);
            for_the_hosts_car(BASE, &t.table, (7, 11, at(20.0)), (HERE, 0), &around)
        };
        assert_eq!(what_for(), ForIt::NotYet, "it stands in the way");
        assert!(makes_room_for_the_hosts(BASE, &t.table, car));
        assert_eq!(what_for(), ForIt::Nothing);
        assert!(t.live(car) && fake_title::is_there_for_all(car) == [false; 2], "it is there, unseen and hollow");
        show_own_streets(BASE, &t.table);
        assert_eq!(fake_title::is_there_for_all(car), [true; 2], "and is the guest's again afterwards");
    }

    #[test]
    fn a_wreck_is_not_made_again_from_under_the_players_hand() {
        let t = title();
        OTHERWISE.lock().unwrap().clear();
        REMADE_LAST_MS.store(0, Ordering::Relaxed);
        t.player(HERE);
        let car = t.make(Kind::Vehicle, at(2.0));
        let mut its = slot(car, true);
        its.target_pos = at(2.0);
        fake_title::set_wreck(car, true);
        let lost = |from: u64| (from..from + 6_000).step_by(200).any(|ms| street_car_is_lost(BASE, &t.table, &its, HERE, ms));
        assert!(!lost(100_000), "they stand beside it");
        let their_own = t.make(Kind::Vehicle, HERE);
        t.sit(read_local_ped(BASE, &t.table).unwrap(), their_own, 0);
        assert!(lost(110_000), "at the wheel of another");
    }

    #[test]
    fn a_car_knocked_over_here_alone_is_on_its_wheels_after_half_a_second() {
        let t = title();
        OTHERWISE.lock().unwrap().clear();
        let car = t.make(Kind::Vehicle, at(20.0));
        let mut its = slot(car, true);
        its.veh_flags = crate::coop::WORLD_ENT_FLAG_HAS_DRIVER;
        let up = || trainer::read_entity_basis_and_pos(car, &t.table).unwrap().2[2];
        let looks = |its: &CoopWorldSyncSlot, goes: f32, from: u64, to: u64| {
            let told = (at(22.0), 30.0, [goes, 0.0, 0.0]);
            (from..to).step_by(50).find(|ms| stands_up_again(BASE, &t.table, its, told, *ms))
        };
        for roll in [180.0, 90.0, -100.0] {
            fake_title::turn_to(car, 30.0, 0.0, roll);
            assert_eq!(looks(&its, 9.0, 1_000, 5_000), Some(1_500), "{roll}");
            assert!(up() > 0.99 && near(fake_title::place(car), at(22.0), 0.01), "{roll}");
        }
        fake_title::turn_to(car, 30.0, -90.0, 0.0);
        assert_eq!(looks(&its, 9.0, 6_000, 8_000), Some(6_500), "on its nose");
        // A steep street, or a moment on two wheels.
        fake_title::turn_to(car, 30.0, 35.0, 20.0);
        assert_eq!(looks(&its, 9.0, 9_000, 12_000), None);
        fake_title::turn_to(car, 30.0, 0.0, 180.0);
        assert_eq!(looks(&its, 9.0, 13_000, 13_400), None);
        // One that stands at the host's, or is a wreck there, may lie there too.
        assert_eq!(looks(&its, 0.0, 14_000, 16_000), None);
        its.veh_flags |= crate::coop::WORLD_ENT_FLAG_VEH_WRECKED | crate::coop::WORLD_ENT_FLAG_VEH_ON_FIRE;
        assert_eq!(looks(&its, 9.0, 17_000, 19_000), None);
        assert!(up() < -0.99);
    }

    /// The host says how its cars are turned: one lies here as it does there, whether it goes or stands or is a wreck.
    #[test]
    fn a_car_lies_as_the_hosts_does_once_that_is_told() {
        let t = title();
        OTHERWISE.lock().unwrap().clear();
        crate::coop::leonida_forget_named_for_tests();
        let car = t.make(Kind::Vehicle, at(20.0));
        let its = slot(car, true);
        let up = || trainer::read_entity_basis_and_pos(car, &t.table).unwrap().2[2];
        let looks = |from: u64, to: u64| {
            (from..to).step_by(100).find(|ms| stands_up_again(BASE, &t.table, &its, (at(20.0), 30.0, [0.0; 3]), *ms))
        };
        crate::coop::leonida_lean_for_tests(its.net_id, [0.0, 178.0]);
        assert_eq!(looks(1_000, 4_000), Some(1_500), "the host's is on its roof");
        assert!(up() < -0.99);
        assert_eq!(looks(4_000, 7_000), None, "and it stays so");
        // It is on its wheels again there.
        crate::coop::leonida_lean_for_tests(its.net_id, [0.0, 0.0]);
        assert_eq!(looks(7_000, 9_000), Some(7_500));
        assert!(up() > 0.99);
        crate::coop::leonida_forget_named_for_tests();
    }

    #[test]
    fn somebody_harmed_by_nobody_is_as_before_and_one_dead_of_it_is_made_again() {
        let t = title();
        *deeds() = Deeds::NONE;
        t.player(HERE);
        let one = t.make(Kind::Ped, at(20.0));
        let its = slot(one, false);
        set_health_to(one, 90.0);
        assert_eq!(street_person_harm(BASE, &t.table, &its, HERE, 5_000), HarmFound::Undone);
        assert_eq!(health(one), 200.0);
        assert_eq!(street_person_harm(BASE, &t.table, &its, HERE, 5_000), HarmFound::Nothing);
        set_health_to(one, 0.0);
        assert_eq!(street_person_harm(BASE, &t.table, &its, HERE, 5_000), HarmFound::Lost);
        // The player ran them over.
        note_what_they_do(None, Some((one, at(18.0), [15.0, 0.0, 0.0])), 6_000);
        assert_eq!(street_person_harm(BASE, &t.table, &its, HERE, 6_100), HarmFound::Theirs, "announced, and dead");
        assert_eq!(health(one), 0.0);
        assert!(t.did().iter().all(|d| !matches!(d, Did::Deleted(_))));
    }

    #[test]
    fn another_players_round_breaks_things_and_harms_whom_it_may() {
        let line = (HERE, at(30.0));
        assert_eq!(harm_of_their_round(40.0, line, at(12.0), true, None), 40.0, "it may hit this player");
        assert_eq!(harm_of_their_round(40.0, line, at(12.0), false, None), 1.0);
        assert_eq!(harm_of_their_round(40.0, line, [0.0, 0.0, 0.0], true, None), 1.0, "it goes elsewhere");
        // The engine of their car, 3 m ahead of them, or the car they left: whether the players may shoot each other or not.
        let beside = |m: f32| Some(([HERE[0] + 15.0, HERE[1] + m, HERE[2]], 3.0));
        assert_eq!(harm_of_their_round(40.0, line, [0.0, 0.0, 0.0], false, beside(2.5)), 40.0);
        assert_eq!(harm_of_their_round(40.0, line, [0.0, 0.0, 0.0], false, beside(9.0)), 1.0);
    }
}
