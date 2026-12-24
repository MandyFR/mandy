// Whose word counts for the harm a vehicle takes: included into `hook.rs`. Written for Leonida.
//
// A vehicle belongs to who drives it, and after that to who left it: what it suffers is found on that PC alone and told to
// the others, who show it. What stands for it in another's game was harmed there as any vehicle of that game's is, when the
// session has the players shoot each other: it was put back into its place through a wall, made where a parked car stood,
// it burned, and it blew up; and that explosion was told to its owner, who died in a car that had nothing.
//
// So here:
// - nothing harms the vehicle that stands for another player's, whatever the session says ([`PROOFS`]), and what the title
//   has done to it all the same is undone ([`Theirs::has_more_than`]);
// - it cannot blow up by itself: the two functions of the title by which a vehicle, or its tank, does are kept from it
//   until its owner says that it has ([`ensure_blast_gates`]);
// - its own explosion is told to nobody ([`whose_blast`]), and an owner's is told as what became of the vehicle, not as an
//   explosion beside it: each PC then blows up the one it has, once;
// - what a friend truly does counts, where the vehicle is: their rounds and rockets are fired there too, and their car
//   there runs into the true one. A touch as light as the line's delay makes is no crash ([`light_touch`]);
// - who is not to be hurt by another player's explosion is kept from it for as long as it burns, not for the call that
//   starts it: the title looks for whom it hurts later ([`Shield`]).

/// Blows a vehicle up: `(vehicle, how, by whom, with what)`.
type BlowUp = extern "system" fn(u64, u32, u64, *const [u64; 3]);
/// Blows up a part of a vehicle: `(its damage, what hit it, the part, its kind)`.
type PartBlast = extern "system" fn(u64, u64, u64, u64) -> u64;
pub(crate) const VEHICLE_BLOW_UP_PROLOGUE: PrologueKey<15> = PrologueKey::new("vehicle_blow_up", 0x161c_72ff_e061_37da);
pub(crate) const VEHICLE_PART_BLAST_PROLOGUE: PrologueKey<19> = PrologueKey::new("vehicle_part_blast", 0x4bc5_4777_f9ab_4119);
static BLOW_UP_HOOK: Mutex<Option<ActiveInlineHookN<15>>> = Mutex::new(None);
static BLOW_UP_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PART_BLAST_HOOK: Mutex<Option<ActiveInlineHookN<19>>> = Mutex::new(None);
static PART_BLAST_TRAMP: AtomicUsize = AtomicUsize::new(0);
/// How the title's own scripts have a vehicle blown up.
const AS_A_SCRIPT_DOES: u32 = 0x40;
/// In the damage of an entity: the entity, with marks in its lowest bits.
const DAMAGE_OF: u64 = 8;
/// In an explosion: its kind, who made it, what blew up, and where.
const BLAST_BY: u64 = 0x08;
const BLAST_OF: u64 = 0x10;

/// The title's ways to be kept from harm, by their bits: flames, crashes and falls, explosions, steam and smoke.
const FIRE: u32 = 1 << 1;
const CRASHES: u32 = 1 << 2;
const BLASTS: u32 = 1 << 6;
const STEAM_AND_SMOKE: u32 = 1 << 8 | 1 << 9;
const ANYTHING: u32 = 1 << 4;
/// All of them: rounds, blows and what flies too.
const PROOFS: u32 = 1 | FIRE | CRASHES | 1 << 3 | ANYTHING | BLASTS | STEAM_AND_SMOKE | 1 << 11;
/// Those of a vehicle that burns, by its owner's word: the title lights none that flames, or anything, cannot harm.
const PROOFS_OF_ONE_THAT_BURNS: u32 = PROOFS & !(FIRE | ANYTHING);

/// In an entity: the mark that it burns.
const ENTITY_BURNS: (u64, u8) = (0xB1, 4);

/// Said with an explosion's kind: it was a vehicle of who tells of it that blew up.
pub(crate) const OF_A_VEHICLE: i32 = 0x80;
/// The one here is this near to where theirs blew up.
const BLOWS_UP_WITH_M: f32 = 2.0;

/// In an entity's own part for what destroys it: that it blew up. The title's function that blows a vehicle up looks at it
/// first, does nothing when it is set, and sets it (`0x37fd370`).
const BLEW_UP: u64 = 0x60;

/// Whether the title has blown `veh` up. (The engine read `[0x50572a0 + 0x10] & 4` for that, which says that the ignition is
/// on: in a game by itself 50 vehicles had that mark, all that went among them, and none had blown up. So each car that was
/// started was a wreck for the others, whose games blew it up.)
fn has_blown_up(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    let number = entity_number(rvas, veh);
    if veh <= 0x10000 || number == 0 || rvas.fn_get_entity_damage_comp == 0 {
        return false;
    }
    // SAFETY: the title's own look-up by number, that only reads its tables.
    let part_of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_entity_damage_comp) as usize) };
    let part = part_of(number);
    part > 0x10000 && trainer::safe_read::<u8>((part + BLEW_UP) as usize).is_some_and(|mark| mark != 0)
}

/// Whether the title has all of `veh` still: one it is taking away keeps its number and its place in the tables for some
/// updates while its parts go, and is not to be touched meanwhile (`leonida_removal.rs`).
fn is_all_there(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> bool {
    stays(base, rvas, veh, number) && PartsOf::of(base, rvas).vehicle.is_none_or(|part_of| part_of(number) > 0x10000)
}

/// Whether a vehicle of this game may stand for a friend's from now on: all there, and in sight.
fn may_be_taken_over(base: u64, rvas: &RvaTable, veh: u64) -> bool {
    let number = entity_number(rvas, veh);
    let hidden = OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).contains(&(veh, number));
    !hidden && !is_to_be_anew(rvas, veh) && is_all_there(base, rvas, veh, number)
}

/// The same of one just made, which may not have all its parts yet: nobody has asked it away.
fn stays(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> bool {
    standing(base, rvas, veh, number) == Standing::Whole && !asked_already(base, rvas, veh, number)
}

/// Lights an entity's fire, as the title's scripts do.
fn light_entity(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    let rva = rvas.leonida_rva("light_entity_fire");
    if entity <= 0x10000 || rva == 0 {
        return false;
    }
    // SAFETY: the title's own function: `(entity, how large, which bone, marks)`, -1 for no bone in particular.
    let light: extern "system" fn(u64, f32, i32, u32) = unsafe { std::mem::transmute((base + rva) as usize) };
    light(entity, 1.0, -1, 0);
    true
}

/// Puts an entity's fire out, at once.
fn put_out_entity(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    let rva = rvas.leonida_rva("put_out_entity_fire");
    let Some(handle) = Some(entity).filter(|e| *e > 0x10000 && rva != 0).and_then(|e| get_entity_script_handle(base, rvas, e)) else {
        return false;
    };
    // SAFETY: the title's own function, below its script command: `(which, at once, ...)`.
    let put_out: extern "system" fn(*const trainer::ScriptHandle, u32, u32) = unsafe { std::mem::transmute((base + rva) as usize) };
    put_out(&handle, 1, 0);
    true
}

/// These are about to be asked away, or their addresses are another's by now: nothing more is done with them.
fn forget_vehicles(ptrs: &[u64]) {
    all_through().retain(|t| !ptrs.contains(&t.veh));
    let forgotten = {
        let mut all = theirs();
        let n = all.len();
        all.retain(|t| !ptrs.contains(&t.veh));
        n != all.len()
    };
    if forgotten && harm_is_the_owners() {
        tell_the_gates();
    }
}

/// Player `peer` says that a vehicle of theirs blew up at `at`, one they were not in: whether there is one here for it, which
/// then blows up as well. `told`: what stands here for the one they drive and the one they left last: of these they say
/// themselves that they are wrecks, and a car that blows up in the next lane is neither.
fn blows_up_with(base: u64, rvas: &RvaTable, peer: u32, told: [u64; 2], at: [f32; 3], now_ms: u64) -> bool {
    let off = |t: &Theirs| {
        let there = trainer::read_entity_basis_and_pos(t.veh, rvas).map(|(_, _, _, p)| p);
        there.filter(|p| near(*p, at, BLOWS_UP_WITH_M)).map(|p| (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f32>())
    };
    let veh = {
        let mut all = theirs();
        let its = all.iter_mut().filter(|t| {
            t.owner == peer
                && t.blown_up_ms.is_none()
                && !told.contains(&t.veh)
                && is_all_there(base, rvas, t.veh, t.number)
        });
        let Some((_, t)) = its.filter_map(|t| Some((off(t)?, t))).min_by(|a, b| a.0.total_cmp(&b.0)) else { return false };
        t.blown_up_ms = Some(now_ms);
        t.veh
    };
    tell_the_gates();
    let _ = call_damage_proof(base, rvas, veh, false);
    say_blown_up(rvas, veh, "a player told of the explosion of a vehicle they had left", 0);
    blow_up(base, rvas, veh);
    true
}

/// The explosion of a vehicle, of which its owner said that it blew up, takes no longer than this.
const BLOWS_UP_MS: u64 = 6_000;
/// Said longer ago than this, it blew up before the one here was made: that one is not blown up again.
const JUST_SAID_MS: u64 = 5_000;
/// Who got out of their vehicle alive so long ago, and says still that it is a wreck, sat in one.
const OUT_OF_A_WRECK_MS: u64 = 1_000;
/// How often what stands for a vehicle is looked at for harm its owner did not speak of.
const HARM_LOOKED_AT_MS: u64 = 250;
/// Not repaired more often than this, and no more times in a row than that.
const MENDED_MS: u64 = 1_000;
const MENDED_TIMES: u8 = 3;
/// Two vehicles that meet slower than this, in metres a second, only touch.
const TOUCH_M_S: f32 = 4.0;
/// Two vehicles may touch from this near, from middle to middle: the length of a lorry.
const IN_REACH_M: f32 = 12.0;

/// The vehicles here that are other players', by address and number, for the title's other threads; and those of them
/// whose owner said that they blew up.
static THEIRS_NOW: [AtomicU64; 48] = [const { AtomicU64::new(0) }; 48];
static THEIRS_NUMBERS: [AtomicU32; 48] = [const { AtomicU32::new(0) }; 48];
static BLOWN_UP: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// [`stays_on`], for `coop.rs`.
pub(crate) fn leonida_stays_on(switch: &'static OnceLock<bool>, name: &str) -> bool {
    stays_on(switch, name)
}

#[cfg(test)]
thread_local! {
    /// The switches that say `0` to the test of this thread, and to no other; and those that say `1`.
    pub(crate) static SAY_NO: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static SAY_YES: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A switch of the environment that is off unless it says `1`, read once.
pub(crate) fn leonida_is_asked_for(switch: &'static OnceLock<bool>, name: &str) -> bool {
    #[cfg(test)]
    if SAY_YES.with_borrow(|all| all.iter().any(|one| *one == name)) {
        return true;
    }
    *switch.get_or_init(|| {
        let on = std::env::var(name).is_ok_and(|v| matches!(v.trim(), "1" | "on"));
        if on {
            tracing::info!("online: {name}=1");
        }
        on
    })
}

/// A switch of the environment that is on unless it says `0`, read once.
fn stays_on(switch: &'static OnceLock<bool>, name: &str) -> bool {
    #[cfg(test)]
    if SAY_NO.with_borrow(|all| all.iter().any(|one| *one == name)) {
        return false;
    }
    *switch.get_or_init(|| {
        let on = std::env::var(name).map_or(true, |v| !matches!(v.trim(), "0" | "off"));
        if !on {
            tracing::info!("online: {name}=0");
        }
        on
    })
}

/// `LEONIDA_ONLINE_HARM=0`: the others' vehicles are harmed here as any other, as before.
fn harm_is_the_owners() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_HARM")
}

/// Whether `veh` stands for another player's vehicle. Lock-free: the title asks on any thread.
fn is_theirs(veh: u64) -> bool {
    veh > 0x10000
        && THEIRS_NOW.iter().zip(&THEIRS_NUMBERS).any(|(at, number)| {
            at.load(Ordering::Acquire) == veh
                && trainer::safe_read::<u32>((veh + ENTITY_ID) as usize) == Some(number.load(Ordering::Acquire))
        })
}

/// Whether the title may blow `veh` up: any but another player's whose owner did not say so.
fn may_blow_up(veh: u64) -> bool {
    !is_theirs(veh) || BLOWN_UP.iter().any(|b| b.load(Ordering::Acquire) == veh)
}

/// Hooks the two functions, once.
#[cfg(not(test))]
fn ensure_blast_gates(base: u64, rvas: &RvaTable) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let (vehicle, part) = (rvas.leonida_rva("vehicle_blow_up"), rvas.leonida_rva("vehicle_part_blast"));
        if vehicle != 0 {
            let mut slot = BLOW_UP_HOOK.lock().unwrap_or_else(|e| e.into_inner());
            let detour = blow_up_detour as *const () as usize;
            let _ = install_inline_hook_n((base + vehicle) as usize, &VEHICLE_BLOW_UP_PROLOGUE, detour, &mut slot, &BLOW_UP_TRAMP);
        }
        if part != 0 {
            let mut slot = PART_BLAST_HOOK.lock().unwrap_or_else(|e| e.into_inner());
            let detour = part_blast_detour as *const () as usize;
            let _ = install_inline_hook_n((base + part) as usize, &VEHICLE_PART_BLAST_PROLOGUE, detour, &mut slot, &PART_BLAST_TRAMP);
        }
    });
}

/// The tests' own title asks the two gates by itself.
#[cfg(test)]
fn ensure_blast_gates(_: u64, _: &RvaTable) {}

/// How many times one of the others' vehicles was kept from blowing up by itself.
static KEPT_FROM_BLOWING_UP: AtomicU64 = AtomicU64::new(0);

fn note_kept_from_blowing_up() {
    let n = KEPT_FROM_BLOWING_UP.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::info!("online: another player's vehicle would have blown up here, and theirs has not: {n} so far");
    }
}

extern "system" fn blow_up_detour(vehicle: u64, how: u32, by: u64, with: *const [u64; 3]) {
    if !may_blow_up(vehicle) {
        note_kept_from_blowing_up();
        return;
    }
    // SAFETY: set before the hook was placed, to the function as it was.
    let original: BlowUp = unsafe { std::mem::transmute(BLOW_UP_TRAMP.load(Ordering::Acquire)) };
    original(vehicle, how, by, with);
}

extern "system" fn part_blast_detour(damage: u64, hit: u64, part: u64, kind: u64) -> u64 {
    let of = trainer::safe_read::<u64>((damage + DAMAGE_OF) as usize).unwrap_or(0) & !0xF;
    if !may_blow_up(of) {
        note_kept_from_blowing_up();
        return 0;
    }
    // SAFETY: as above.
    let original: PartBlast = unsafe { std::mem::transmute(PART_BLAST_TRAMP.load(Ordering::Acquire)) };
    original(damage, hit, part, kind)
}

/// What became of a player's vehicle, by their last word.
#[derive(Clone, Copy, Debug)]
struct Word {
    peer: u32,
    /// The session's number of the vehicle, 0 where it has none.
    net_id: u64,
    snap: crate::coop::VehDamageSnapshot,
    said_ms: u64,
}

static WORDS: Mutex<Vec<Word>> = Mutex::new(Vec::new());

/// What stands here for another player's vehicle.
#[derive(Clone, Debug)]
struct Theirs {
    veh: u64,
    number: u32,
    owner: u32,
    net_id: u64,
    /// What of their word it shows.
    shown: crate::coop::VehDamageSnapshot,
    repaired: bool,
    /// The word it shows, by when it was said.
    of_ms: u64,
    looked_ms: u64,
    /// When it was mended last, how many times since it had nothing, and whether it had something at the last look.
    mended_ms: u64,
    mended: u8,
    had: bool,
    /// When its owner said that it blew up.
    blown_up_ms: Option<u64>,
    /// It was blown up here as well: it looks it.
    burnt: bool,
    /// They say that it is a wreck, and sat at its wheel alive as they said so; and since when they are out of it.
    doubted: bool,
    out_ms: Option<u64>,
}

static THEIRS: Mutex<Vec<Theirs>> = Mutex::new(Vec::new());

fn theirs() -> std::sync::MutexGuard<'static, Vec<Theirs>> {
    THEIRS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The damage a player can see of a vehicle, that its owner tells.
fn seen_harm(s: crate::coop::VehDamageSnapshot) -> [u8; 4] {
    use crate::coop::{DOOR_MASK_ALL, VEH_DMG_FLAG_ON_FIRE, VEH_DMG_FLAG_WRECKED, VEH_LIGHT_BROKEN_MASK};
    [
        s.doors_broken_mask & DOOR_MASK_ALL,
        s.tire_burst_mask,
        s.lights_state_mask & VEH_LIGHT_BROKEN_MASK,
        s.damage_flags & (VEH_DMG_FLAG_ON_FIRE | VEH_DMG_FLAG_WRECKED),
    ]
}

impl Theirs {
    /// What it has suffered here that its owner's has not.
    fn has_more_than(&self, has: crate::coop::VehDamageSnapshot) -> [u8; 4] {
        let (has, said) = (seen_harm(has), seen_harm(self.shown));
        std::array::from_fn(|i| has[i] & !said[i])
    }
}

/// A player says what became of the vehicle they drive, or left last.
fn hear_harm(peer: u32, vehicles: &[TheirVehicle], snap: crate::coop::VehDamageSnapshot, now_ms: u64) {
    let of = vehicles.iter().find(|v| v.peer == peer && v.told);
    let known = || of.and_then(|v| theirs().iter().find(|t| t.veh == v.veh).map(|t| t.net_id)).unwrap_or(0);
    let net_id = of.map(|v| v.net_id).filter(|id| *id != 0).unwrap_or_else(known);
    let mut words = WORDS.lock().unwrap_or_else(|e| e.into_inner());
    let before = words.iter().position(|w| w.peer == peer).map(|i| words.remove(i));
    // (Said again, for who came later: it is as old as it was.)
    let same = before.filter(|b| (b.net_id, b.snap) == (net_id, snap));
    words.push(same.unwrap_or(Word { peer, net_id, snap, said_ms: now_ms }));
}

/// The vehicle of another player, as an update finds it.
#[derive(Clone, Copy, Debug, Default)]
struct TheirVehicle {
    peer: u32,
    veh: u64,
    /// The session's number of it, 0 where it has none.
    net_id: u64,
    /// This player is not to be hurt by that one: neither by their vehicle when it blows up.
    spares_me: bool,
    /// They are at its wheel; and they say what becomes of it (not of one they made appear and nobody took yet).
    driven: bool,
    told: bool,
    /// They are alive.
    lives: bool,
    /// Where they have it, and how it goes.
    at: [f32; 3],
    goes: [f32; 3],
}

/// What this update knows: this player, the vehicle they are in and whether they drive it, and the others'.
struct HarmNow<'a> {
    local_ped: u64,
    local_veh: u64,
    drives: bool,
    vehicles: &'a [TheirVehicle],
    /// The vehicle whose harm this PC tells: the one this player drives, or was the last to leave.
    tells: u64,
    now_ms: u64,
}

impl HarmNow<'_> {
    /// Whether what becomes of `veh` is this PC's to say: nobody else is at its wheel, and this player is or was last.
    fn is_mine(&self, veh: u64) -> bool {
        self.drives && veh == self.local_veh
            || veh == self.tells && !self.vehicles.iter().any(|v| v.veh == veh && v.driven)
    }
}

/// The vehicles the others drive, or left last. `blocked`: whether nothing passes between this player and that one.
fn vehicles_of_the_others(
    peers: &[crate::coop::RemotePeerRenderState],
    blocked: impl Fn(&crate::coop::RemotePeerRenderState) -> bool,
) -> Vec<TheirVehicle> {
    let of = |p: &crate::coop::RemotePeerRenderState| {
        let driven = p.in_vehicle && p.spawned_veh_ptr > 0x10000;
        let veh = if driven { p.spawned_veh_ptr } else { p.parked_veh_ptr };
        (veh > 0x10000).then(|| TheirVehicle {
            peer: p.peer_id,
            veh,
            net_id: if driven { p.veh_net_id } else { 0 },
            spares_me: blocked(p),
            driven,
            told: true,
            lives: !p.is_dead,
            at: if driven { p.interp_veh_pos } else { p.parked_veh_pos },
            goes: if driven { p.vel } else { [0.0; 3] },
        })
    };
    let mut all: Vec<TheirVehicle> = peers.iter().filter_map(of).collect();
    // What stands here for a vehicle of their F4 menu, which nobody has taken yet.
    for (peer, veh) in crate::share::with(|s| s.theirs.vehicles()) {
        if all.iter().all(|v| v.veh != veh) {
            all.push(TheirVehicle { peer, veh, ..Default::default() });
        }
    }
    all
}

/// `veh` stands for a vehicle of player `peer` from now on: nothing harms it here.
fn becomes_theirs(base: u64, rvas: &RvaTable, all: &mut Vec<Theirs>, peer: u32, veh: u64, net_id: u64) {
    let number = entity_number(rvas, veh);
    all.retain(|t| t.veh != veh);
    all.push(Theirs {
        veh,
        number,
        owner: peer,
        net_id,
        shown: Default::default(),
        repaired: false,
        of_ms: 0,
        looked_ms: 0,
        mended_ms: 0,
        mended: 0,
        had: false,
        blown_up_ms: None,
        burnt: false,
        doubted: false,
        out_ms: None,
    });
    if harm_is_the_owners() {
        let _ = call_damage_proof(base, rvas, veh, true);
    }
}

/// It is nobody else's any more: this player drives it, or the traffic has it.
fn no_longer_theirs(base: u64, rvas: &RvaTable, veh: u64) {
    let was = {
        let mut all = theirs();
        let n = all.len();
        all.retain(|t| t.veh != veh);
        n != all.len()
    };
    if was {
        tell_the_gates();
        let _ = call_damage_proof(base, rvas, veh, false);
    }
}

fn tell_the_gates() {
    let all = theirs();
    for (i, (at, number)) in THEIRS_NOW.iter().zip(&THEIRS_NUMBERS).enumerate() {
        let one = all.get(i).map_or((0, 0), |t| (t.veh, t.number));
        // (Never one's address with another's number.)
        if (at.load(Ordering::Acquire), number.load(Ordering::Acquire)) != one {
            at.store(0, Ordering::Release);
            number.store(one.1, Ordering::Release);
            at.store(one.0, Ordering::Release);
        }
    }
    let blown_up: Vec<u64> = all.iter().filter(|t| t.blown_up_ms.is_some()).map(|t| t.veh).collect();
    for (i, slot) in BLOWN_UP.iter().enumerate() {
        slot.store(blown_up.len().checked_sub(i + 1).map_or(0, |i| blown_up[i]), Ordering::Release);
    }
}

/// Once an update: the others' vehicles are what their owners say of them, and nothing else.
fn step_harm(base: u64, rvas: &RvaTable, now: &HarmNow) {
    let kept = harm_is_the_owners();
    if kept {
        ensure_blast_gates(base, rvas);
    }
    let mut released = Vec::new();
    let mut all = theirs();
    all.retain(|t| {
        if !is_all_there(base, rvas, t.veh, t.number) {
            return false;
        }
        // This player has its wheel, or was the last to leave it; or a player who had borrowed one of this world has left
        // it (`leonida_made.rs`).
        let mine = now.is_mine(t.veh);
        let given_back = !made_here(rvas, t.veh) && now.vehicles.iter().all(|v| v.veh != t.veh);
        if mine {
            released.push(t.veh);
        }
        !mine && !given_back
    });
    for &TheirVehicle { peer, veh, net_id, .. } in now.vehicles {
        if veh <= 0x10000 || now.is_mine(veh) || !is_all_there(base, rvas, veh, entity_number(rvas, veh)) {
            continue;
        }
        match all.iter_mut().find(|t| t.veh == veh) {
            Some(t) => (t.owner, t.net_id) = (peer, if net_id != 0 { net_id } else { t.net_id }),
            None => becomes_theirs(base, rvas, &mut all, peer, veh, net_id),
        }
    }
    drop(all);
    if kept {
        tell_the_gates();
    }
    for veh in released {
        let _ = call_damage_proof(base, rvas, veh, false);
    }
    let words = WORDS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let known: Vec<Theirs> = theirs().clone();
    for mut t in known {
        // (The last word is of the vehicle they have now.)
        let its = |w: &&Word| w.peer == t.owner && (w.net_id == 0 || t.net_id == 0 || w.net_id == t.net_id);
        let has_it = now.vehicles.iter().find(|v| (v.peer, v.veh, v.told) == (t.owner, t.veh, true));
        if let Some((v, word)) = has_it.zip(words.iter().find(its)) {
            // (Who blows up with their vehicle dies of it, some updates after they said so; who dies long after, of something
            // else. Whom nothing can hurt gets out of a wreck, and it stays one; what an older game took for one stops the engine
            // as they get out, and says so some updates later.)
            t.out_ms = if t.doubted && v.lives && !v.driven { t.out_ms.or(Some(now.now_ms)) } else { None };
            t.doubted &= v.lives || now.now_ms.saturating_sub(word.said_ms) < JUST_SAID_MS;
            let just_out = t.doubted && t.out_ms.is_none_or(|ms| now.now_ms.saturating_sub(ms) < OUT_OF_A_WRECK_MS);
            let in_doubt = v.lives && (v.driven || just_out);
            if word.said_ms != t.of_ms || t.doubted && !in_doubt {
                show_harm(base, rvas, &mut t, word, now, v, in_doubt);
            }
        }
        if kept && now.now_ms.saturating_sub(t.looked_ms) >= HARM_LOOKED_AT_MS {
            t.looked_ms = now.now_ms;
            undo_harm(base, rvas, &mut t, now.now_ms);
        }
        if let Some(kept) = theirs().iter_mut().find(|k| (k.veh, k.number) == (t.veh, t.number)) {
            *kept = t;
        }
    }
}

/// The owner's `word` on what stands here for their vehicle. That it is a wreck is not believed of who sits at its wheel
/// alive: an older game said so of each vehicle whose engine ran.
fn show_harm(base: u64, rvas: &RvaTable, t: &mut Theirs, word: &Word, now: &HarmNow, of: &TheirVehicle, in_doubt: bool) {
    use crate::coop::{VEH_DMG_FLAG_ON_FIRE, VEH_DMG_FLAG_WRECKED};
    let mut word = *word;
    let is_news = word.snap.damage_flags & !t.shown.damage_flags & VEH_DMG_FLAG_WRECKED != 0;
    let was_doubted = std::mem::replace(&mut t.doubted, is_news && in_doubt);
    if t.doubted {
        word.snap.damage_flags &= !VEH_DMG_FLAG_WRECKED;
        if !was_doubted {
            note_wreck_not_believed();
        }
    }
    let blows_up = word.snap.damage_flags & !t.shown.damage_flags & VEH_DMG_FLAG_WRECKED != 0;
    t.of_ms = word.said_ms;
    apply_remote_veh_damage_snapshot(base, rvas, t.veh, &mut t.shown, &mut t.repaired, word.snap);
    if !harm_is_the_owners() {
        return;
    }
    if blows_up {
        // (One that burned out before this one was made here is not blown up a second time.)
        t.blown_up_ms = Some(now.now_ms);
        if let Some(kept) = theirs().iter_mut().find(|k| (k.veh, k.number) == (t.veh, t.number)) {
            kept.blown_up_ms = t.blown_up_ms;
        }
        tell_the_gates();
        if was_doubted || now.now_ms.saturating_sub(word.said_ms) < JUST_SAID_MS {
            // (Who sits in it goes with it.)
            if of.spares_me && now.local_veh != t.veh {
                shield_from_blast(base, rvas, now.local_ped, if now.drives { now.local_veh } else { 0 });
            }
            say_blown_up(rvas, t.veh, "its player says that it is a wreck", now.now_ms.saturating_sub(word.said_ms));
            blow_up(base, rvas, t.veh);
            t.burnt = true;
        }
        is_a_wreck_again(t.veh);
        return;
    }
    if word.snap.damage_flags & VEH_DMG_FLAG_WRECKED == 0 {
        t.blown_up_ms = None;
        if std::mem::take(&mut t.burnt) {
            note_proxy(t.owner, "vehicle whole again", t.veh, "theirs is: it was repaired, and a new one takes its place", 0.0);
            is_made_anew(rvas, t.veh);
        }
        // (The engine takes it all off for a fire to be seen.)
        let burns = word.snap.damage_flags & VEH_DMG_FLAG_ON_FIRE != 0;
        keep_from(base, rvas, t.veh, if burns { PROOFS_OF_ONE_THAT_BURNS } else { PROOFS });
    }
}

/// For the log, each time: by whose word one blows up here that nothing here harmed.
fn say_blown_up(rvas: &RvaTable, veh: u64, why: &str, ago_ms: u64) {
    let number = entity_number(rvas, veh);
    tracing::info!(target: "leonida_coop::meter", "online: vehicle {number:#x} blows up here by another's word, said {ago_ms} ms ago: {why}");
}

/// Of a vehicle said to be a wreck that shows none of the signs of one. For the log: the first, the second, the fourth...
fn note_wreck_not_believed() {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::info!(target: "leonida_coop::meter", "online: a vehicle is said to be a wreck with nothing to show for it, and is left whole here: {n} so far");
    }
}

/// Has the title blow it up, as it does a vehicle of its own: who sits in it, what it looks like after, and what stands
/// near are the title's to see to.
pub(crate) fn blow_up(base: u64, rvas: &RvaTable, veh: u64) {
    let at = trainer::read_entity_basis_and_pos(veh, rvas).map(|(_, _, _, p)| p);
    if let Some(at) = at {
        // (The one its owner's PC has told already.)
        crate::coop::record_remote_explosion_guard(at, 0);
    }
    let rva = rvas.leonida_rva("vehicle_blow_up");
    if rva == 0 {
        return;
    }
    // SAFETY: the title's own function, as its scripts call it: by nobody, with nothing in particular, on its thread.
    let blow_up: BlowUp = unsafe { std::mem::transmute((base + rva) as usize) };
    blow_up(veh, AS_A_SCRIPT_DOES, 0, &[0; 3]);
}

/// What the title has done to it here all the same is undone: its owner's has nothing of the kind.
fn undo_harm(base: u64, rvas: &RvaTable, t: &mut Theirs, now_ms: u64) {
    use crate::coop::{VEH_DMG_FLAG_ON_FIRE, VEH_DMG_FLAG_WRECKED};
    if t.blown_up_ms.is_some() {
        return;
    }
    let said = t.shown;
    let burns = said.damage_flags & VEH_DMG_FLAG_ON_FIRE != 0;
    let proofs = if burns { PROOFS_OF_ONE_THAT_BURNS } else { PROOFS };
    keep_from(base, rvas, t.veh, proofs);
    if burns && !is_entity_on_fire_safe(base, rvas, t.veh) {
        // (Theirs burns still.)
        let _ = light_entity(base, rvas, t.veh);
    }
    let [doors, tires, _, flags] = t.has_more_than(read_veh_damage_snapshot(base, rvas, t.veh, false));
    if flags & VEH_DMG_FLAG_ON_FIRE != 0 {
        let _ = stop_entity_fire_safe(base, rvas, t.veh);
        let n = FIRES_PUT_OUT.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::info!("online: another player's vehicle burned here, and theirs does not: put out, {n} so far");
        }
    }
    let worse = doors | tires | flags & VEH_DMG_FLAG_WRECKED != 0;
    let had = std::mem::replace(&mut t.had, worse);
    if !worse {
        t.mended = 0;
        return;
    }
    // (Twice in a row, and not for ever: what a look takes for a missing door may be one the title has not put on yet.)
    if !had || now_ms.saturating_sub(t.mended_ms) < MENDED_MS {
        return;
    }
    if t.mended >= MENDED_TIMES {
        if flags & VEH_DMG_FLAG_WRECKED != 0 {
            // (It stays a wreck, whatever is repaired: theirs is none.)
            is_made_anew(rvas, t.veh);
        }
        return;
    }
    (t.mended_ms, t.mended) = (now_ms, t.mended + 1);
    note_proxy(t.owner, "vehicle mended", t.veh, "it was harmed here and not at its owner's", 0.0);
    repair_vehicle_preserving_paint(base, rvas, t.veh);
    // What its owner's does have, again.
    (t.shown, t.repaired) = (Default::default(), false);
    apply_remote_veh_damage_snapshot(base, rvas, t.veh, &mut t.shown, &mut t.repaired, said);
    keep_from(base, rvas, t.veh, proofs);
    if let Ok(mut told) = COOP_PEER_VEH_FLAGS.try_lock() {
        // (Its doors and lamps are told again.)
        told.retain(|f| f.1 != t.veh);
    }
}

static FIRES_PUT_OUT: AtomicU64 = AtomicU64::new(0);

/// Keeps `entity` from the harms in `bits` and lets the other ones of [`PROOFS`] be.
fn keep_from(base: u64, rvas: &RvaTable, entity: u64, bits: u32) {
    if rvas.fn_set_damage_proof_comp_flag == 0 || rvas.fn_get_or_create_damage_proof_comp == 0 || entity <= 0x10000 {
        return;
    }
    let has = proofs_of(base, rvas, entity_number(rvas, entity));
    let now = has.and_then(|comp| trainer::safe_read::<u32>((comp + 0x10) as usize)).unwrap_or(0);
    if now & PROOFS == bits {
        return;
    }
    let differs = (now ^ bits) & PROOFS;
    set_harm(base, rvas, entity, differs & bits, true);
    set_harm(base, rvas, entity, differs & !bits, false);
}

/// Another player's character here is hurt by this player's rounds and blows alone, and only where that is found and sent:
/// never by a fall, a car, fire, or an explosion, which each finds at home.
fn keep_character_from_harm(base: u64, rvas: &RvaTable, ped: u64, hurt_by_me: bool) {
    let mut bits = 0;
    if harm_is_the_owners() {
        let sits = read_ped_vehicle_ptr(base, rvas, ped).is_some();
        bits |= FIRE | CRASHES | STEAM_AND_SMOKE | if sits { BLASTS } else { 0 };
    }
    // A blast and a fire are found by who stands in them (`leonida_blasts.rs`).
    if blasts_are_found_at_home() {
        bits |= FIRE | BLASTS | STEAM_AND_SMOKE;
    }
    if hurt_by_me && bits != 0 {
        keep_from(base, rvas, ped, bits);
    }
}

/// Whether the vehicle of player `peer` is blowing up here, by their word: what becomes of their character in it is no hit
/// of this player's.
fn blows_up_now(peer: u32) -> bool {
    let now_ms = hook_monotonic_ms();
    theirs().iter().any(|t| t.owner == peer && t.blown_up_ms.is_some_and(|at| now_ms.saturating_sub(at) < BLOWS_UP_MS))
}

// ---- Explosions that are told ----

/// Whose an explosion is that the title has made here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blast {
    /// Of what stands for somebody else's vehicle: theirs to tell.
    Theirs,
    /// Of this player's own vehicle: told as what became of it.
    OwnVehicle(u64),
    /// Of a vehicle of this game that is not told of, as one of the player's own they left for another: told as a
    /// vehicle's.
    OfAnother(u64),
    /// Any other: told as it is.
    Here,
}

/// `blast`: the title's explosion; `own`: the vehicle whose harm this PC tells.
fn whose_blast(base: u64, rvas: &RvaTable, blast: u64, own: u64) -> Blast {
    let of = trainer::safe_read::<u64>((blast + BLAST_OF) as usize).unwrap_or(0);
    if of <= 0x10000 || !harm_is_the_owners() {
        return Blast::Here;
    }
    if of == own {
        return Blast::OwnVehicle(of);
    }
    // (The host's traffic, too, is only shown here: a car of it that blows up does so at the host's.)
    if is_theirs(of) || made_here(rvas, of) {
        return Blast::Theirs;
    }
    if trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, of) { Blast::OfAnother(of) } else { Blast::Here }
}

/// An explosion of this player's own vehicle: when it was, where, its kind, and whether the vehicle was seen wrecked since.
struct OwnBlast {
    veh: u64,
    at: [f32; 3],
    tag: i32,
    since_ms: u64,
}

static OWN_BLASTS: Mutex<Vec<OwnBlast>> = Mutex::new(Vec::new());
/// How long the title may take to say that a vehicle that blew up is a wreck. After that only a part of it did.
const WRECKED_WITHIN_MS: u64 = 400;

fn note_own_blast(veh: u64, at: [f32; 3], tag: i32, now_ms: u64) {
    let mut all = OWN_BLASTS.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() < 8 {
        all.push(OwnBlast { veh, at, tag, since_ms: now_ms });
    }
}

/// Tells of the explosions of this player's own vehicle: at once that it is a wreck, or of the explosion alone if it is none.
fn step_own_blasts(base: u64, rvas: &RvaTable, now_ms: u64) {
    let mut all = OWN_BLASTS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|b| {
        let snap = read_veh_damage_snapshot(base, rvas, b.veh, false);
        if snap.damage_flags & crate::coop::VEH_DMG_FLAG_WRECKED != 0 {
            let _ = crate::coop::submit_local_veh_damage(b.veh, snap);
            return false;
        }
        if now_ms.saturating_sub(b.since_ms) < WRECKED_WITHIN_MS {
            return true;
        }
        let _ = crate::coop::report_local_explosion(b.at, b.tag, 1.0);
        false
    });
}

// ---- This player ----

/// What this player, or their vehicle, is kept from for now, over what they were kept from before.
#[derive(Clone, Copy, Debug, Default)]
struct Shield {
    entity: u64,
    number: u32,
    added: u32,
}

static SHIELDS: Mutex<[Shield; 2]> = Mutex::new([Shield { entity: 0, number: 0, added: 0 }; 2]);
/// Until when this player is kept from another's explosion.
static BLAST_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
/// Kept from it at least this long: the title looks for whom it hurts some updates after it began.
const BLAST_LASTS_MS: u64 = 1_500;

/// Another player's explosion begins, which is not to hurt this one: nor their vehicle.
fn shield_from_blast(base: u64, rvas: &RvaTable, ped: u64, veh: u64) {
    let now_ms = hook_monotonic_ms();
    BLAST_UNTIL_MS.fetch_max(now_ms + BLAST_LASTS_MS, Ordering::AcqRel);
    for (i, entity) in [ped, veh].into_iter().enumerate() {
        shield(base, rvas, i, entity, BLASTS);
    }
}

/// `entity`, this player (0) or their vehicle (1), is kept from `bits` and from no more than before otherwise.
fn shield(base: u64, rvas: &RvaTable, which: usize, entity: u64, bits: u32) {
    let mut all = SHIELDS.lock().unwrap_or_else(|e| e.into_inner());
    let s = &mut all[which];
    let number = entity_number(rvas, entity);
    if (s.entity, s.number) != (entity, number) {
        let before = std::mem::replace(s, Shield { entity, number, added: 0 });
        if before.added != 0 && still_stands(base, rvas, before.entity, before.number) {
            set_proofs_of(base, rvas, before.entity, before.added, false);
        }
    }
    if number == 0 {
        return;
    }
    let has = proofs_of(base, rvas, number)
        .and_then(|comp| trainer::safe_read::<u32>((comp + 0x10) as usize))
        .unwrap_or(0);
    let off = s.added & !bits;
    if off != 0 {
        set_proofs_of(base, rvas, entity, off, false);
    }
    let on = bits & !has;
    if on != 0 {
        set_proofs_of(base, rvas, entity, on, true);
    }
    s.added = s.added & bits | on;
}

fn set_proofs_of(base: u64, rvas: &RvaTable, entity: u64, bits: u32, on: bool) {
    set_harm(base, rvas, entity, bits, on);
}

/// Whether the vehicles that go at `mine` and `theirs` only touch where they meet.
fn light_touch(mine: [f32; 3], theirs: [f32; 3]) -> bool {
    let fast = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let meet = fast(std::array::from_fn(|i| mine[i] - theirs[i]));
    // (And this player does not go fast enough to run into something else meanwhile.)
    meet < TOUCH_M_S && fast(mine) < 1.5 * TOUCH_M_S
}

/// Once an update: what this player is kept from.
fn step_shields(base: u64, rvas: &RvaTable, now: &HarmNow) {
    let blast = if now.now_ms < BLAST_UNTIL_MS.load(Ordering::Acquire) { BLASTS } else { 0 };
    let rides = !now.drives && is_theirs(now.local_veh);
    // In a friend's vehicle: what becomes of it is found at the friend's.
    let me = if rides && harm_is_the_owners() { CRASHES } else { 0 };
    let touched = now.drives
        && harm_is_the_owners()
        && trainer::read_entity_basis_and_pos(now.local_veh, rvas)
            .zip(read_entity_velocity_direct(base, rvas, now.local_veh))
            .is_some_and(|((_, _, _, at), mine)| {
                // (Not the very one they drive, which the other has left.)
                now.vehicles.iter().any(|v| v.veh != now.local_veh && near(v.at, at, IN_REACH_M) && light_touch(mine, v.goes))
            });
    let own_veh = if now.drives { now.local_veh } else { 0 };
    shield(base, rvas, 0, now.local_ped, blast | me);
    shield(base, rvas, 1, own_veh, if own_veh == 0 { 0 } else { blast | if touched { CRASHES } else { 0 } });
}

/// The session is over: nothing of all this is left on this player.
fn forget_harm(base: u64, rvas: &RvaTable) {
    forget_lives();
    forget_blasts();
    forget_those_to_be_anew();
    BLAST_UNTIL_MS.store(0, Ordering::Release);
    HURT_BY_THEM.lock().unwrap_or_else(|e| e.into_inner()).clear();
    WORDS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    OWN_BLASTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    theirs().clear();
    tell_the_gates();
    let shields = std::mem::take(&mut *SHIELDS.lock().unwrap_or_else(|e| e.into_inner()));
    for s in shields.into_iter().filter(|s| s.added != 0 && still_stands(base, rvas, s.entity, s.number)) {
        set_proofs_of(base, rvas, s.entity, s.added, false);
    }
}

#[cfg(test)]
mod leonida_owner_tests {
    use super::fake_title::{BASE, Kind, place, proofs, set_proofs, title};
    use super::*;
    use crate::coop::{VEH_DMG_FLAG_ON_FIRE, VEH_DMG_FLAG_WRECKED, VehDamageSnapshot};

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const FRIEND: u32 = 7;

    /// What the tests' title keeps of a vehicle's harm.
    #[derive(Clone, Copy, Debug, Default)]
    struct Harm {
        veh: u64,
        dents: u32,
        burns: bool,
        blown_up: u32,
        mended: u32,
    }

    static HARMS: Mutex<Vec<Harm>> = Mutex::new(Vec::new());
    /// The part of a vehicle whose mark at 0x60 says that it blew up, by the vehicle's number, and the one whose mark at 0x10
    /// says that its ignition is on. (One for both.)
    static PARTS: [[AtomicU64; 32]; 8] = [const { [const { AtomicU64::new(0) }; 32] }; 8];

    fn with<R>(veh: u64, f: impl FnOnce(&mut Harm) -> R) -> R {
        let mut all = HARMS.lock().unwrap();
        let i = all.iter().position(|h| h.veh == veh).unwrap_or_else(|| {
            all.push(Harm { veh, ..Harm::default() });
            all.len() - 1
        });
        f(&mut all[i])
    }

    fn has_the_mark(veh: u64, blown: bool) {
        PARTS[fake_title::number(veh) as usize % PARTS.len()][BLEW_UP as usize / 8].store(u64::from(blown), Ordering::SeqCst);
    }

    fn starts(veh: u64) {
        PARTS[fake_title::number(veh) as usize % PARTS.len()][2].store(0x4004, Ordering::SeqCst);
    }

    fn harm(veh: u64) -> Harm {
        with(veh, |h| *h)
    }

    /// The title: a vehicle that runs into something. What it does to one that nothing keeps from it, it does every time.
    fn runs_into_a_wall(veh: u64) {
        if proofs(veh) & CRASHES != 0 {
            return;
        }
        with(veh, |h| h.dents += 1);
        let dents = harm(veh).dents;
        if dents > 20 {
            set_alight(veh, 1.0, 0, 0);
        }
        if dents > 200 {
            blow_up_detour(veh, 0, 0, &[0; 3]);
        }
    }

    extern "system" fn blows_up(veh: u64, _: u32, _: u64, with_what: *const [u64; 3]) {
        // SAFETY: what the engine gives the title.
        assert_eq!(unsafe { *with_what }, [0; 3]);
        with(veh, |h| h.blown_up += 1);
        mark(veh, true);
        has_the_mark(veh, true);
    }

    extern "system" fn part_of(number: u32) -> u64 {
        &raw const PARTS[number as usize % PARTS.len()] as u64
    }

    /// The mark the title has on one that burns.
    fn mark(veh: u64, on: bool) {
        with(veh, |h| h.burns = on);
        assert!(trainer::safe_write::<u8>((veh + ENTITY_BURNS.0) as usize, if on { ENTITY_BURNS.1 } else { 0 }));
    }

    /// The title lights one that flames can harm, and no other.
    extern "system" fn set_alight(veh: u64, _: f32, _: i32, _: u32) {
        if proofs(veh) & (FIRE | ANYTHING) == 0 {
            mark(veh, true);
        }
    }

    extern "system" fn put_out(of: *const trainer::ScriptHandle, _: u32, _: u32) {
        // SAFETY: as above.
        mark(unsafe { (*of).0[0] }, false);
    }

    extern "system" fn repair(veh: u64) -> u64 {
        mark(veh, false);
        with(veh, |h| *h = Harm { veh, mended: h.mended + 1, blown_up: h.blown_up, ..Harm::default() });
        has_the_mark(veh, false);
        0
    }

    extern "system" fn handle_of(entity: u64, to: *mut trainer::ScriptHandle, _: u32) {
        // SAFETY: as above.
        unsafe { *to = trainer::ScriptHandle([entity, 1]) };
    }

    fn fresh() -> fake_title::Title {
        let mut t = title();
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_veh_damage_comp = of(part_of as *const ());
        t.table.fn_get_entity_damage_comp = of(part_of as *const ());
        t.table.leonida_set_rva("light_entity_fire", of(set_alight as *const ()));
        t.table.leonida_set_rva("put_out_entity_fire", of(put_out as *const ()));
        t.table.fn_vehicle_repair_silent = of(repair as *const ());
        t.table.fn_get_script_handle_for_entity = of(handle_of as *const ());
        // (The title's function starts with the gate once that is in.)
        t.table.leonida_set_rva("vehicle_blow_up", of(blow_up_detour as *const ()));
        BLOW_UP_TRAMP.store(blows_up as *const () as usize, Ordering::SeqCst);
        HARMS.lock().unwrap().clear();
        PARTS.iter().flatten().for_each(|p| p.store(0, Ordering::SeqCst));
        forget_harm(BASE, &t.table);
        t
    }

    /// A friend's car as the title made it here, and an update with it.
    struct Scene {
        t: fake_title::Title,
        me: u64,
        car: u64,
        now_ms: u64,
        /// The players do not hurt each other.
        peace: bool,
        in_it: bool,
        drives: bool,
        /// The friend is at its wheel; and this PC tells what becomes of it.
        by_them: bool,
        tells: bool,
        /// They are alive.
        they_live: bool,
    }

    impl Scene {
        fn new() -> Self {
            let t = fresh();
            let me = t.player(HERE);
            let car = t.make(Kind::Vehicle, [HERE[0] + 5.0, HERE[1], HERE[2]]);
            note_made(&t.table, car);
            Self { t, me, car, now_ms: hook_monotonic_ms(), peace: false, in_it: false, drives: false, by_them: true, tells: false, they_live: false }
        }

        fn theirs(&self) -> [TheirVehicle; 1] {
            let driven = !self.drives && self.by_them;
            [TheirVehicle { peer: FRIEND, veh: self.car, net_id: 9, spares_me: self.peace, driven, told: true, lives: self.they_live, at: HERE, goes: [0.0; 3] }]
        }

        fn update(&mut self, ms: u64) {
            self.now_ms += ms;
            let vehicles = self.theirs();
            let now = HarmNow {
                local_ped: self.me,
                local_veh: if self.in_it { self.car } else { 0 },
                drives: self.drives,
                vehicles: &vehicles,
                tells: if self.tells { self.car } else { 0 },
                now_ms: self.now_ms,
            };
            step_harm(BASE, &self.t.table, &now);
            step_shields(BASE, &self.t.table, &now);
        }

        fn says(&self, flags: u8) {
            hear_harm(FRIEND, &self.theirs(), VehDamageSnapshot { damage_flags: flags, ..Default::default() }, self.now_ms);
        }
    }

    #[test]
    fn a_friends_car_pushed_into_a_wall_for_half_a_minute_has_nothing() {
        let mut s = Scene::new();
        for _ in 0..30 * 60 {
            s.update(16);
            // The session has them hurt each other: the engine takes off what would keep it from being aimed at.
            apply_coop_proxy_vehicle_pvp_targetable(BASE, &s.t.table, s.car, false);
            runs_into_a_wall(s.car);
        }
        let had = harm(s.car);
        assert_eq!((had.dents, had.burns, had.blown_up), (0, false, 0), "{had:?}");
    }

    #[test]
    fn what_the_title_does_to_it_all_the_same_is_undone() {
        let mut s = Scene::new();
        s.update(16);
        // It burns, whatever kept it from that; and then a door is off, and it is a wreck: the water does not ask.
        mark(s.car, true);
        (0..20).for_each(|_| s.update(16));
        assert!(!harm(s.car).burns && harm(s.car).mended == 0);
        has_the_mark(s.car, true);
        (0..80).for_each(|_| s.update(16));
        assert_eq!(read_veh_damage_snapshot(BASE, &s.t.table, s.car, false).damage_flags & VEH_DMG_FLAG_WRECKED, 0);
        assert_eq!(harm(s.car).mended, 1);
        assert_eq!(proofs(s.car) & PROOFS, PROOFS);
    }

    #[test]
    fn it_does_not_blow_up_by_itself_and_what_does_is_told_to_nobody() {
        let mut s = Scene::new();
        s.update(16);
        blow_up_detour(s.car, 0, 0, &[0; 3]);
        assert_eq!(harm(s.car).blown_up, 0);
        // A car of this player's own does, and its tank.
        let own = s.t.make(Kind::Vehicle, HERE);
        assert!(may_blow_up(own) && !may_blow_up(s.car));
        blow_up_detour(own, 0, 0, &[0; 3]);
        assert_eq!(harm(own).blown_up, 1);
        // An explosion, as the title keeps it.
        let blast = |of: u64| {
            let words: [u64; 4] = [4, 0, of, 0];
            whose_blast(BASE, &s.t.table, words.as_ptr() as u64, own)
        };
        let traffic = s.t.make(Kind::Vehicle, HERE);
        note_made(&s.t.table, traffic);
        let of_the_streets = s.t.make(Kind::Vehicle, HERE);
        assert_eq!([blast(s.car), blast(traffic)], [Blast::Theirs; 2], "neither the friend's nor the host's traffic");
        assert_eq!([blast(own), blast(of_the_streets), blast(0)], [Blast::OwnVehicle(own), Blast::OfAnother(of_the_streets), Blast::Here]);
    }

    /// Their engine runs. It was a wreck by that for each game it was told to, and blew up there with who sat in it.
    #[test]
    fn a_car_whose_engine_runs_is_no_wreck_and_one_that_blew_up_is() {
        let s = Scene::new();
        let own = s.t.make(Kind::Vehicle, HERE);
        let is_wreck = || read_veh_damage_snapshot(BASE, &s.t.table, own, false).damage_flags & VEH_DMG_FLAG_WRECKED != 0;
        assert!(!is_wreck());
        starts(own);
        assert!(!is_wreck(), "its ignition is on, and that is all");
        blow_up_detour(own, 0, 0, &[0; 3]);
        assert!(harm(own).blown_up == 1 && is_wreck());
    }

    /// An older game says so all the same, of who drives about in it.
    #[test]
    fn a_wreck_with_somebody_alive_at_its_wheel_is_none() {
        let mut s = Scene::new();
        s.they_live = true;
        s.update(16);
        for _ in 0..4 {
            s.says(VEH_DMG_FLAG_WRECKED);
            (0..320).for_each(|_| s.update(16));
        }
        assert_eq!((harm(s.car).blown_up, proofs(s.car) & PROOFS), (0, PROOFS), "nor is it let burn");
        // They get out of it, which stops its engine, and are shot in the street some time later.
        s.by_them = false;
        (0..12).for_each(|_| s.update(16));
        s.says(crate::coop::VEH_DMG_FLAG_ENGINE_OFF);
        (0..100).for_each(|_| s.update(16));
        s.they_live = false;
        (0..100).for_each(|_| s.update(16));
        assert_eq!(harm(s.car).blown_up, 0);
    }

    /// It does blow up: that is said a moment before they are dead of it, and it blows up here as soon as they are, once.
    #[test]
    fn a_wreck_whose_driver_dies_of_it_blows_up_here_too() {
        let mut s = Scene::new();
        s.they_live = true;
        s.update(16);
        s.says(VEH_DMG_FLAG_WRECKED);
        (0..20).for_each(|_| s.update(16));
        assert_eq!(harm(s.car).blown_up, 0);
        s.they_live = false;
        s.update(16);
        assert_eq!(harm(s.car).blown_up, 1);
        s.by_them = false;
        (0..600).for_each(|_| s.update(16));
        assert_eq!((harm(s.car).blown_up, harm(s.car).mended), (1, 0));
    }

    /// Nothing can hurt them: they sit in the wreck for as long as it burns, and get out.
    #[test]
    fn a_wreck_somebody_gets_out_of_alive_is_one_here_too() {
        let mut s = Scene::new();
        s.they_live = true;
        s.update(16);
        s.says(VEH_DMG_FLAG_WRECKED);
        (0..1_200).for_each(|_| s.update(16));
        assert_eq!(harm(s.car).blown_up, 0);
        s.by_them = false;
        (0..50).for_each(|_| s.update(16));
        assert_eq!(harm(s.car).blown_up, 0, "an older game may take it back yet");
        (0..600).for_each(|_| s.update(16));
        assert_eq!((harm(s.car).blown_up, harm(s.car).mended), (1, 0));
    }

    #[test]
    fn it_burns_and_blows_up_once_when_its_owner_says_so() {
        let mut s = Scene::new();
        s.update(16);
        s.says(VEH_DMG_FLAG_ON_FIRE);
        (0..60).for_each(|_| s.update(16));
        assert!(harm(s.car).burns && harm(s.car).blown_up == 0, "theirs burns");
        assert_eq!(proofs(s.car) & PROOFS, PROOFS_OF_ONE_THAT_BURNS, "and nothing else harms it");
        mark(s.car, false);
        (0..30).for_each(|_| s.update(16));
        assert!(harm(s.car).burns, "for as long as theirs does");
        s.says(VEH_DMG_FLAG_ON_FIRE | VEH_DMG_FLAG_WRECKED);
        s.update(16);
        assert_eq!(harm(s.car).blown_up, 1, "at the update that hears of it");
        // Said again, for who comes later.
        for _ in 0..5 {
            s.now_ms += 5_000;
            s.says(VEH_DMG_FLAG_ON_FIRE | VEH_DMG_FLAG_WRECKED);
            (0..60).for_each(|_| s.update(16));
        }
        assert_eq!((harm(s.car).blown_up, harm(s.car).mended), (1, 0));
        // Made anew, as when they were far away meanwhile: no second explosion.
        fake_title::remove(s.car);
        s.car = s.t.make(Kind::Vehicle, HERE);
        note_made(&s.t.table, s.car);
        with(s.car, |h| *h = Harm { veh: h.veh, ..Harm::default() });
        s.says(VEH_DMG_FLAG_ON_FIRE | VEH_DMG_FLAG_WRECKED);
        (0..60).for_each(|_| s.update(16));
        assert_eq!(harm(s.car).blown_up, 0);
        // They mend it.
        s.says(crate::coop::VEH_DMG_FLAG_REPAIRED);
        (0..60).for_each(|_| s.update(16));
        assert_eq!(proofs(s.car) & PROOFS, PROOFS);
    }

    /// The title takes a vehicle away over some updates: its number and its place are there still, and parts of it are not.
    #[test]
    fn one_on_its_way_out_is_not_touched() {
        for how in 0..3 {
            let mut s = Scene::new();
            s.update(16);
            let stand = Stand { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], at: HERE };
            made_in_its_place(BASE, &s.t.table, s.car, stand);
            step_through(BASE, &s.t.table, 0);
            match how {
                0 => fake_title::mark_going(s.car),
                1 => {
                    fake_title::mark_going(s.car);
                    fake_title::take_parts(s.car);
                }
                // By the session itself.
                _ => {
                    s.t.takes_its_time(true);
                    despawn_any_entities(BASE, &s.t.table, &[s.car], s.me, 0, &[]);
                }
            }
            s.t.did();
            set_proofs(s.car, 0);
            mark(s.car, true);
            for _ in 0..200 {
                s.update(16);
                step_through(BASE, &s.t.table, 0);
            }
            let had = harm(s.car);
            assert_eq!((s.t.did(), proofs(s.car), had.burns, had.mended), (vec![], 0, true, 0), "case {how}");
            assert!(!is_theirs(s.car) && !goes_through(s.car));
        }
    }

    /// A friend leaves their car of the F4 menu, takes another and shoots the first: they tell of the explosion alone.
    #[test]
    fn a_car_they_left_blows_up_with_theirs() {
        let mut s = Scene::new();
        s.by_them = false;
        s.update(16);
        let at = place(s.car);
        assert!(!blows_up_with(BASE, &s.t.table, FRIEND, [0; 2], [at[0] + 3.0, at[1], at[2]], s.now_ms), "elsewhere");
        assert!(!blows_up_with(BASE, &s.t.table, FRIEND + 1, [0; 2], at, s.now_ms), "somebody else's");
        for told in [[s.car, 0], [0, s.car]] {
            assert!(!blows_up_with(BASE, &s.t.table, FRIEND, told, at, s.now_ms), "one they speak of: a car beside it did");
        }
        assert!(blows_up_with(BASE, &s.t.table, FRIEND, [0; 2], [at[0] + 0.5, at[1], at[2] + 0.5], s.now_ms));
        assert_eq!(harm(s.car).blown_up, 1);
        assert!(!blows_up_with(BASE, &s.t.table, FRIEND, [0; 2], at, s.now_ms), "once");
        (0..100).for_each(|_| s.update(16));
        assert_eq!((harm(s.car).blown_up, harm(s.car).mended), (1, 0), "and it stays a wreck");
    }

    #[test]
    fn a_friends_blast_hurts_with_the_option_on_and_never_with_it_off() {
        let mut s = Scene::new();
        let mine = s.t.make(Kind::Vehicle, HERE);
        s.t.sit(s.me, mine, 0);
        set_proofs(s.me, 1 << 9);
        s.update(16);
        // On: the title fires their rocket here, at the true car, which answers for itself.
        assert_eq!((proofs(s.me) & BLASTS, proofs(mine) & BLASTS), (0, 0));
        blow_up_detour(mine, 0, 0, &[0; 3]);
        assert_eq!(harm(mine).blown_up, 1);
        // Off: the title looks for whom it hurts some updates later, for as long as it burns.
        s.peace = true;
        shield_from_blast(BASE, &s.t.table, s.me, mine);
        let step = |s: &Scene, ms: u64| {
            let vehicles = s.theirs();
            let now = HarmNow { local_ped: s.me, local_veh: mine, drives: true, vehicles: &vehicles, tells: mine, now_ms: hook_monotonic_ms() + ms };
            step_shields(BASE, &s.t.table, &now);
            (proofs(s.me), proofs(mine))
        };
        for ms in (0..1_300).step_by(100) {
            let (me, car) = step(&s, ms);
            assert!(me & BLASTS != 0 && car & BLASTS != 0, "{ms} ms after");
        }
        assert_eq!(step(&s, 2_000).0, 1 << 9, "what kept them from harm before stays, and no more");
        assert_eq!(proofs(mine) & BLASTS, 0);
        // The friend's own car goes up beside this player: neither.
        s.says(VEH_DMG_FLAG_WRECKED);
        s.update(16);
        assert_eq!(harm(s.car).blown_up, 1);
        assert!(proofs(s.me) & BLASTS != 0);
    }

    #[test]
    fn a_wreck_that_is_whole_again_at_its_owners_gives_way_to_a_new_one() {
        let mut s = Scene::new();
        s.update(16);
        s.says(VEH_DMG_FLAG_ON_FIRE | VEH_DMG_FLAG_WRECKED);
        s.update(16);
        assert!(harm(s.car).blown_up == 1 && !is_to_be_anew(&s.t.table, s.car), "theirs is a wreck too");
        // They had it repaired, or drive another of the model.
        s.says(crate::coop::VEH_DMG_FLAG_REPAIRED);
        s.update(16);
        assert_eq!((harm(s.car).mended, is_to_be_anew(&s.t.table, s.car)), (1, true));
        assert!(!may_be_taken_over(BASE, &s.t.table, s.car), "nobody is given that one meanwhile");
        // It blows up again before the new one is there: that one is a wreck as theirs is, and stays.
        s.now_ms += 100;
        s.says(VEH_DMG_FLAG_WRECKED);
        s.update(16);
        assert!(!is_to_be_anew(&s.t.table, s.car));
        s.now_ms += 100;
        s.says(crate::coop::VEH_DMG_FLAG_REPAIRED);
        s.update(16);
        assert!(is_to_be_anew(&s.t.table, s.car));
        // What the title puts where it was is another.
        fake_title::renumber(s.car);
        assert!(!is_to_be_anew(&s.t.table, s.car));
        forget_harm(BASE, &s.t.table);
        assert!(!ANY_TO_BE_ANEW.load(Ordering::SeqCst));
    }

    #[test]
    fn what_the_title_can_repair_stays_and_what_it_cannot_does_not() {
        let mut s = Scene::new();
        s.update(16);
        // It burned, and lost a door: repaired, it is as good as new.
        let harmed = VehDamageSnapshot { doors_broken_mask: 1, damage_flags: VEH_DMG_FLAG_ON_FIRE, ..Default::default() };
        hear_harm(FRIEND, &s.theirs(), harmed, s.now_ms);
        s.update(16);
        s.now_ms += 100;
        s.says(crate::coop::VEH_DMG_FLAG_REPAIRED);
        s.update(16);
        assert!(harm(s.car).mended == 1 && !is_to_be_anew(&s.t.table, s.car));
        // The title has it a wreck, theirs is none, and no repair takes that away.
        for _ in 0..8 * 60 {
            has_the_mark(s.car, true);
            s.update(16);
        }
        assert!(harm(s.car).mended <= 1 + u32::from(MENDED_TIMES) && is_to_be_anew(&s.t.table, s.car));
    }

    #[test]
    fn who_rides_in_it_goes_with_it_and_not_before() {
        let mut s = Scene::new();
        (s.peace, s.in_it) = (true, true);
        s.t.sit(s.me, s.car, 1);
        s.update(16);
        assert_eq!(proofs(s.me) & PROOFS, CRASHES, "its shocks are its owner's");
        s.says(VEH_DMG_FLAG_WRECKED);
        s.update(16);
        assert_eq!((harm(s.car).blown_up, proofs(s.me) & BLASTS), (1, 0));
    }

    #[test]
    fn who_takes_its_wheel_has_a_car_like_any() {
        let mut s = Scene::new();
        s.update(16);
        assert!(is_theirs(s.car) && !may_blow_up(s.car));
        (s.in_it, s.drives) = (true, true);
        s.update(16);
        assert!(!is_theirs(s.car) && may_blow_up(s.car) && proofs(s.car) & PROOFS == 0);
        // They leave it, dented: it stays as they left it, until the friend is at its wheel again.
        (s.in_it, s.drives, s.by_them, s.tells) = (false, false, false, true);
        (0..30).for_each(|_| runs_into_a_wall(s.car));
        (0..200).for_each(|_| s.update(16));
        assert!(harm(s.car).burns && harm(s.car).mended == 0 && may_blow_up(s.car));
        s.by_them = true;
        s.update(16);
        assert!(is_theirs(s.car) && !harm(s.car).burns);
        // And whoever has its address later.
        fake_title::renumber(s.car);
        assert!(!is_theirs(s.car) && may_blow_up(s.car));
        // The session is over.
        s.update(16);
        forget_harm(BASE, &s.t.table);
        assert!(may_blow_up(s.car) && THEIRS_NOW.iter().all(|t| t.load(Ordering::SeqCst) == 0));
    }

    #[test]
    fn their_character_is_hurt_by_this_players_rounds_alone() {
        let s = Scene::new();
        let friend = s.t.make(Kind::Ped, HERE);
        keep_character_from_harm(BASE, &s.t.table, friend, true);
        let on_foot = proofs(friend);
        assert_eq!(on_foot & (FIRE | CRASHES), FIRE | CRASHES);
        assert_eq!(on_foot & (1 | 1 << 3 | ANYTHING), 0, "rounds and blows");
        assert_eq!(on_foot & BLASTS, BLASTS, "a grenade is found by who stands beside it");
        s.t.sit(friend, s.car, 0);
        keep_character_from_harm(BASE, &s.t.table, friend, true);
        assert_eq!((proofs(friend) & BLASTS, proofs(friend) & 1), (BLASTS, 0), "a rocket takes the car, at its owner's");
    }

    #[test]
    fn a_touch_is_no_crash() {
        assert!(light_touch([0.0; 3], [2.0, 0.0, 0.0]) && light_touch([1.0, 0.0, 0.0], [0.0; 3]));
        assert!(!light_touch([0.0; 3], [9.0, 0.0, 0.0]), "they ram the car that stands");
        assert!(!light_touch([25.0, 0.0, 0.0], [25.0, 1.0, 0.0]), "at that speed there are other things to run into");
    }

    /// The functions in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_gates_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        assert_eq!(place_hook_tests::in_file(&file, table.leonida_rva("vehicle_blow_up"), &VEHICLE_BLOW_UP_PROLOGUE), Ok(()));
        assert_eq!(place_hook_tests::in_file(&file, table.leonida_rva("vehicle_part_blast"), &VEHICLE_PART_BLAST_PROLOGUE), Ok(()));
    }
}
