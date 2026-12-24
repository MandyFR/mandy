// Whether the title is done making a thing: included into `hook.rs`. Written for Leonida.
//
// The title has an entity in its tables before the entity has its parts. It is told which state it is to have, and a group
// of tasks brings it there a little later, which is what makes its parts; a character is then put in the world, as the last
// step. Whoever goes through the tables meanwhile finds one that looks like any other: a place, a model, a number.
//
// Asked to take such a one away, the title first has it stay in the state it has. That is none yet. The group finds it
// where it was to be, puts the character in the world, and there goes by the part it is drawn by, which was never made: the
// game ended there, a host's as a guest's, as passers-by were made again on the spot and asked away in the same moment. A
// vehicle left like that is read by others of the title's threads, that look for no more than its place in the table.
//
// So what is still being made is not there for us. That is asked in the one function that goes through the title's tables
// ([`trainer::find_nearby_entities_in_pool`]), for all who use it; and before anything is asked of the title for one that is
// known already, where one that changes from one state to another counts as well ([`is_at_rest`]).

/// How long something is let be as being made. The title takes an update or two. A character that has its state and is never
/// put in the world is one this knows nothing of: it counts as whole after that, as it did before. One without a state never
/// does, however long it is there: it has no parts, and to have it taken away is what ended the game.
const BEING_MADE_MOST_MS: u64 = 10_000;
/// One not looked at for this long is forgotten.
const FORGOTTEN_AFTER_MS: u64 = 2_000;

/// One seen as being made: the entity and its number; how far it was, and since when it is that far; and when it was looked
/// at last.
struct BeingMade {
    one: (u64, u32),
    far: Made,
    since_ms: u64,
    looked_ms: u64,
    told: bool,
}

static BEING_MADE: Mutex<Vec<BeingMade>> = Mutex::new(Vec::new());

/// How far the title is with an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Made {
    /// It has no state, and no parts.
    NoState,
    /// A character that has its state and was never put in the world.
    NotInTheWorld,
    /// A character that has a state still, and no more the part of theirs that everything else goes by: the title is taking
    /// them apart. Asked whether they go, it says no of such a one, and would make them any part we ask for, by that one.
    HalfGone,
    Whole,
}

fn how_far(base: u64, rvas: &RvaTable, entity: u64) -> Made {
    let at = entity as usize;
    let (Some(is), Some(states)) = (updated_entity(at), States::of(at)) else { return Made::Whole };
    if states.has == 0 {
        return Made::NoState;
    }
    if trainer::safe_read::<u8>(at + ENTITY_KIND) != Some(3) || rvas.fn_get_ped_player_comp == 0 {
        return Made::Whole;
    }
    let Some(part) = part_that_says(base, rvas, is.id, true) else { return Made::HalfGone };
    let never_put = trainer::safe_read::<u8>(part + IN_THE_WORLD).is_some_and(|marks| marks & DONE == 0);
    if never_put { Made::NotInTheWorld } else { Made::Whole }
}

/// Whether the title is still making an entity that is in its tables.
pub(crate) fn leonida_is_being_made(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    // (Where the table does not know this title's entities, nobody is.)
    if rvas.leonida_rva("update_entity_now") == 0 {
        return false;
    }
    let made = how_far(base, rvas, entity);
    let one = (entity, entity_number(rvas, entity));
    made != Made::Whole && is_still_made(&mut BEING_MADE.lock().unwrap_or_else(|e| e.into_inner()), one, made, hook_monotonic_ms())
}

/// The same for the application, which has its own ways to take things away: no, before the engine knows the title.
pub fn leonida_is_being_made_here(entity: usize) -> bool {
    leonida_attached().is_some_and(|(base, rvas)| leonida_is_being_made(base, &rvas, entity as u64))
}

fn is_still_made(all: &mut Vec<BeingMade>, one: (u64, u32), far: Made, now_ms: u64) -> bool {
    all.retain(|a| now_ms.saturating_sub(a.looked_ms) < FORGOTTEN_AFTER_MS);
    let Some(a) = all.iter_mut().find(|a| a.one == one) else {
        all.push(BeingMade { one, far, since_ms: now_ms, looked_ms: now_ms, told: false });
        return true;
    };
    a.looked_ms = now_ms;
    if a.far != far {
        // One that waited long for its state has it at last: it is not in the world for that.
        (a.far, a.since_ms, a.told) = (far, now_ms, false);
    }
    let long = now_ms.saturating_sub(a.since_ms) >= BEING_MADE_MOST_MS;
    if long && !a.told {
        a.told = true;
        let what = match far {
            Made::NoState => "has no state of the title's: it is left where it is",
            Made::HalfGone => "has lost the part it goes by: it is left where it is",
            _ => "was never put in the world by the title: it counts as whole",
        };
        tracing::warn!("online: after {BEING_MADE_MOST_MS} ms number {:#x} {what}", one.1);
    }
    matches!(far, Made::NoState | Made::HalfGone) || !long
}

/// Whether the title may be asked something of an entity that is there: it is made, and not on its way from one state to
/// another right now.
fn is_at_rest(base: u64, rvas: &RvaTable, entity: u64) -> bool {
    rvas.leonida_rva("update_entity_now") == 0
        || !leonida_is_being_made(base, rvas, entity) && updated_entity(entity as usize).is_none_or(|e| e.has_its_state)
}

/// What a call of the title's takes that follows the parts of an entity: that the entity was found whole just now. Nothing
/// but [`when`] makes one, so such a call cannot be made without a look.
mod proof {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct Whole(u64);

    impl Whole {
        pub(super) fn entity(self) -> u64 {
            self.0
        }

        /// (For [`super::when`] alone.)
        pub(super) fn found(entity: u64, is: impl FnOnce() -> bool) -> Option<Self> {
            is().then_some(Self(entity))
        }
    }
}
use proof::Whole;

/// When something may be asked of the title for an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Now(Whole),
    /// The title is still making it: at an update after this.
    Later,
    /// It is not there, or the title is taking it away.
    Never,
}

fn when(base: u64, rvas: &RvaTable, entity: u64) -> When {
    let is_in = |pool| trainer::is_entity_live_in_pool(base, rvas, pool, entity);
    let (vehicle, character) = (is_in(rvas.vehicle_pool), is_in(rvas.ped_pool));
    if !vehicle && !character && !is_in(rvas.object_pool)
        || character && is_ped_destroying_or_missing_ecs_comp(base, rvas, entity)
        || vehicle && matches!(standing(base, rvas, entity, entity_number(rvas, entity)), Standing::Gone | Standing::Going)
    {
        return When::Never;
    }
    Whole::found(entity, || !leonida_is_being_made(base, rvas, entity)).map_or(When::Later, When::Now)
}

/// What was asked for a thing the title was still making: it is done as soon as it can be, and nothing of it is lost.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Later {
    /// It is somewhere else: where, turned how, and whether it stands still there.
    Place { to: [f32; 3], basis: Option<([f32; 3], [f32; 3])>, still: bool },
    /// The harms in `bits` do nothing to it, or do again.
    Harm { bits: u32, on: bool },
    Seen(bool),
    /// Something runs into it, or goes through it.
    Solid(bool),
    /// A character never falls off what they ride, or may as ever.
    StaysOn(bool),
    /// A weapon a character is to have, and in hand.
    Armed(u32),
    /// A vehicle's doors.
    Locked(bool),
}

struct DoneLater {
    entity: u64,
    number: u32,
    since_ms: u64,
    what: Later,
}

static DONE_LATER: Mutex<Vec<DoneLater>> = Mutex::new(Vec::new());
static ANY_DONE_LATER: AtomicBool = AtomicBool::new(false);
const DONE_LATER_MOST: usize = 256;
/// Longer than anything counts as being made ([`BEING_MADE_MOST_MS`]): what was asked for once, and early, is still done for
/// one that only counts as whole after that.
const DONE_LATER_MS: u64 = BEING_MADE_MOST_MS + 2_000;

fn done_later() -> std::sync::MutexGuard<'static, Vec<DoneLater>> {
    DONE_LATER.lock().unwrap_or_else(|e| e.into_inner())
}

/// The last word counts: a place takes that of the place before, and a harm what was said of the same harm.
fn do_later(rvas: &RvaTable, entity: u64, what: Later) {
    let (number, now_ms) = (entity_number(rvas, entity), hook_monotonic_ms());
    let mut all = done_later();
    let since_ms = all.iter().find(|l| (l.entity, l.number) == (entity, number)).map_or(now_ms, |l| l.since_ms);
    drop_what_it_replaces(&mut all, (entity, number), &what);
    if all.len() >= DONE_LATER_MOST {
        tracing::warn!("online: {what:?} is not done for number {number:#x}: {DONE_LATER_MOST} others wait for the title already");
        return;
    }
    all.push(DoneLater { entity, number, since_ms, what });
    ANY_DONE_LATER.store(true, Ordering::Release);
}

/// Of what waits for `one`, what `what` is said instead of.
fn drop_what_it_replaces(all: &mut Vec<DoneLater>, one: (u64, u32), what: &Later) {
    all.retain_mut(|l| {
        (l.entity, l.number) != one
            || match (&mut l.what, what) {
                (Later::Harm { bits, .. }, Later::Harm { bits: new, .. }) => {
                    *bits &= !new;
                    *bits != 0
                }
                (was, new) => std::mem::discriminant(was) != std::mem::discriminant(new),
            }
    });
}

/// `what` is about to be done at once: what was said of the same before, and still waits, is not to be done after it.
fn is_done_now(rvas: &RvaTable, entity: u64, what: Later) {
    if ANY_DONE_LATER.load(Ordering::Acquire) {
        drop_what_it_replaces(&mut done_later(), (entity, entity_number(rvas, entity)), &what);
    }
}

/// At each update: what waited for the title.
fn do_what_waited(base: u64, rvas: &RvaTable) {
    if ANY_DONE_LATER.load(Ordering::Acquire) {
        do_what_waited_by(base, rvas, hook_monotonic_ms());
    }
}

fn do_what_waited_by(base: u64, rvas: &RvaTable, now_ms: u64) {
    let mut now = Vec::new();
    done_later().retain(|l| {
        // (Another has its address, or it goes: there is nothing left to do it for.)
        if entity_number(rvas, l.entity) != l.number {
            return false;
        }
        match when(base, rvas, l.entity) {
            When::Never => false,
            When::Later if now_ms.saturating_sub(l.since_ms) < DONE_LATER_MS => true,
            When::Later => {
                tracing::warn!("online: {:?} is given up for number {:#x}: the title was never done making it", l.what, l.number);
                false
            }
            When::Now(whole) => {
                now.push((whole, l.what));
                false
            }
        }
    });
    ANY_DONE_LATER.store(!done_later().is_empty(), Ordering::Release);
    for (whole, what) in now {
        does(base, rvas, whole, what);
    }
}

fn does(base: u64, rvas: &RvaTable, whole: Whole, what: Later) {
    match what {
        Later::Place { to, basis, still } => _ = teleport_whole(base, rvas, whole, to, basis, still),
        Later::Harm { bits, on } => _ = harm_does(base, rvas, whole, bits, on),
        Later::Seen(on) => seen_whole(base, rvas, whole, on),
        Later::Solid(on) => solid_whole(base, rvas, whole, on),
        Later::StaysOn(always) => holds_on_whole(base, rvas, whole, always),
        Later::Armed(weapon) => _ = arm_ped_with_weapon(base, rvas, whole.entity(), weapon),
        Later::Locked(on) => locked_whole(base, rvas, whole, on),
    }
}

/// Does it now, or as soon as the title is done making the entity.
fn ask(base: u64, rvas: &RvaTable, entity: u64, what: Later) {
    match when(base, rvas, entity) {
        When::Now(whole) => {
            is_done_now(rvas, entity, what);
            does(base, rvas, whole, what);
        }
        When::Later => do_later(rvas, entity, what),
        When::Never => {}
    }
}

// ---- What the title makes a part for ----
//
// Asked for any of these, the title makes the part it is kept in for whoever has none, and goes by the one everything of
// theirs goes by to do so, without a look: with that one gone already, the game ended there.

/// Whether the title is to make a character's health for who has none, as its look-up of it takes it: not for one who has
/// lost the part it would go by.
fn makes_their_health(base: u64, rvas: &RvaTable, ped: u64) -> u8 {
    u8::from(can_be_given_parts(base, rvas, ped))
}

/// Whether a character falls off what they ride: never, or as ever.
fn holds_on(base: u64, rvas: &RvaTable, ped: u64, always: bool) {
    ask(base, rvas, ped, Later::StaysOn(always));
}

fn holds_on_whole(base: u64, rvas: &RvaTable, whole: Whole, always: bool) {
    if rvas.fn_set_ped_can_be_knocked_off_vehicle != 0 {
        // SAFETY: the title's own call, for a character it is done making. 1: never; 0: as ever.
        let set: extern "system" fn(u64, u32) =
            unsafe { std::mem::transmute((base + rvas.fn_set_ped_can_be_knocked_off_vehicle) as usize) };
        set(whole.entity(), u32::from(always));
    }
}

/// Has a character take a weapon they have in hand, at once, wherever they are.
fn puts_in_hand(base: u64, rvas: &RvaTable, whole: Whole, weapon: u32, hand: i32) {
    if rvas.fn_equip_ped_weapon != 0 {
        // SAFETY: as above.
        let equip: extern "system" fn(u64, u32, u8, i32, u8, u8, u32) =
            unsafe { std::mem::transmute((base + rvas.fn_equip_ped_weapon) as usize) };
        equip(whole.entity(), weapon, 1, hand, 0, 1, 0);
    }
}

/// Locks a vehicle, or unlocks it.
fn lock_vehicle(base: u64, rvas: &RvaTable, veh: u64, on: bool) {
    ask(base, rvas, veh, Later::Locked(on));
}

fn locked_whole(base: u64, rvas: &RvaTable, whole: Whole, on: bool) {
    let has_its_part = || PartsOf::of(base, rvas).vehicle.is_none_or(|part_of| part_of(entity_number(rvas, whole.entity())) > 0x10000);
    if rvas.fn_veh_set_lock_flag == 0 || !has_its_part() {
        return;
    }
    if let Some(handle) = get_entity_script_handle(base, rvas, whole.entity()) {
        // SAFETY: as above.
        let set: extern "system" fn(*const trainer::ScriptHandle, u32) =
            unsafe { std::mem::transmute((base + rvas.fn_veh_set_lock_flag) as usize) };
        set(&handle, u32::from(veh_lock_flag_arg(on)));
    }
}

/// Has the harms in `bits` do nothing to an entity (`on`), or do again; the part of it that says so, 0 without one. This is
/// the one place where the title is asked to make that part.
fn harm_does(base: u64, rvas: &RvaTable, whole: Whole, bits: u32, on: bool) -> u64 {
    if rvas.fn_get_or_create_damage_proof_comp == 0 || rvas.fn_set_damage_proof_comp_flag == 0 {
        return 0;
    }
    // SAFETY: the title's own two calls, for an entity it is done making.
    let (make, set): (extern "system" fn(u64) -> u64, extern "system" fn(u64, u32, u8)) = unsafe {
        (
            std::mem::transmute((base + rvas.fn_get_or_create_damage_proof_comp) as usize),
            std::mem::transmute((base + rvas.fn_set_damage_proof_comp_flag) as usize),
        )
    };
    let part = make(whole.entity());
    if part > 0x10000 {
        (0..32u32).filter(|bit| bits & (1 << bit) != 0).for_each(|bit| set(part, bit, u8::from(on)));
    }
    part
}

/// The same for one that may still be being made: it is so as soon as it is made. The part, if there is one by now.
fn set_harm(base: u64, rvas: &RvaTable, entity: u64, bits: u32, on: bool) -> u64 {
    if bits == 0 || entity <= 0x10000 {
        return 0;
    }
    match when(base, rvas, entity) {
        When::Now(whole) => {
            is_done_now(rvas, entity, Later::Harm { bits, on });
            harm_does(base, rvas, whole, bits, on)
        }
        When::Later => {
            do_later(rvas, entity, Later::Harm { bits, on });
            0
        }
        When::Never => 0,
    }
}

/// Has an entity seen, or not. The title goes on to the wagon before, and to parts of it, without a look.
fn seen_whole(base: u64, rvas: &RvaTable, whole: Whole, on: bool) {
    // (No wagon the title cannot follow to the first of its train, `leonida_removal.rs`.)
    if rvas.fn_entity_set_visible == 0 || !sight_can_change(base, rvas, whole.entity()) {
        return;
    }
    if let Some(handle) = get_entity_script_handle(base, rvas, whole.entity()) {
        // SAFETY: the title's own call, for an entity it is done making.
        let set: extern "system" fn(*const trainer::ScriptHandle, u8) =
            unsafe { std::mem::transmute((base + rvas.fn_entity_set_visible) as usize) };
        set(&handle, u8::from(on));
    }
}

/// Has things run into an entity, or go through it.
fn solid_whole(base: u64, rvas: &RvaTable, whole: Whole, on: bool) {
    if rvas.fn_set_entity_collision != 0 {
        // SAFETY: as above.
        let set: extern "system" fn(u64, u8, u8, u8) =
            unsafe { std::mem::transmute((base + rvas.fn_set_entity_collision) as usize) };
        set(whole.entity(), u8::from(on), 1, 1);
    }
}

fn apply_entity_collision_native(base: u64, rvas: &RvaTable, ent: u64, enable: bool) {
    ask(base, rvas, ent, Later::Solid(enable));
}

fn apply_entity_visible_native(base: u64, rvas: &RvaTable, ent: u64, visible: bool) {
    ask(base, rvas, ent, Later::Seen(visible));
}

/// Puts an entity somewhere else, the title's own way for its kind. One the title is still making is there as soon as it is
/// made: that counts as done.
fn teleport_entity_native(
    base: u64,
    rvas: &RvaTable,
    ent: u64,
    pos: [f32; 3],
    basis_override: Option<([f32; 3], [f32; 3])>,
    reset_vel: bool,
) -> bool {
    if ent < 0x10000 || !pos.iter().all(|v| v.is_finite() && v.abs() < 100_000.0) {
        return false;
    }
    let place = Later::Place { to: pos, basis: basis_override, still: reset_vel };
    match when(base, rvas, ent) {
        When::Now(whole) => {
            is_done_now(rvas, ent, place);
            teleport_whole(base, rvas, whole, pos, basis_override, reset_vel)
        }
        When::Later => {
            do_later(rvas, ent, place);
            true
        }
        When::Never => false,
    }
}

/// What is asked of the title for one that may be its own is kept for whoever looks at a game that ended
/// (`leonida_loader::last_steps`): what, the entity's number, and the states it has and is to have.
fn keep_what_was_asked(rvas: &RvaTable, what: &str, entity: u64) {
    let States { has, asked } = States::of(entity as usize).unwrap_or(States { has: 0, asked: 0 });
    let ours = if made_here(rvas, entity) { "the session's" } else { "the title's" };
    leonida_loader::last_steps::said(format_args!("online: {what}: {ours} {:#x}, state {has} of {asked}", entity_number(rvas, entity)));
}

#[cfg(test)]
mod leonida_whole_tests {
    use super::fake_title::{self, BASE, Did, Kind, Title, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    fn fresh() -> (Title, u64) {
        let t = title();
        nobody_waits();
        BEING_MADE.lock().unwrap().clear();
        ASKED.lock().unwrap().clear();
        OUT_OF_SIGHT.lock().unwrap().clear();
        let me = t.player(HERE);
        (t, me)
    }

    /// (The tests' title fails where the real one ends the game: it takes nobody away that has no state.)
    #[test]
    fn a_passer_by_the_title_is_making_is_not_asked_away() {
        let (t, me) = fresh();
        let [made, new, car] = [(Kind::Ped, 20.0), (Kind::Ped, 25.0), (Kind::Vehicle, 40.0)].map(|(kind, m)| t.make(kind, at(m)));
        let look = |tick| take_own_streets_away(BASE, &t.table, tick, me, 0, 0, HERE, &[me], 0);
        fake_title::has_state(new, 0, 12);
        fake_title::has_state(car, 0, 20);
        look(0);
        assert_eq!(t.did(), [Did::Deleted(made)]);
        // The next update both are whole: one by one the title takes them.
        fake_title::has_state(new, 12, 12);
        fake_title::has_state(car, 20, 20);
        look(8);
        assert_eq!(t.deleted(), [car, new]);
    }

    /// Whoever asks reads the two states the same way: the loops, what is followed, the tables, what is asked away.
    #[test]
    fn a_new_vehicle_is_new_for_all_who_look() {
        let (t, _) = fresh();
        let car = t.make(Kind::Vehicle, at(10.0));
        let seen = |has, asked| {
            fake_title::has_state(car, has, asked);
            BEING_MADE.lock().unwrap().clear();
            let states = States::of(car as usize).unwrap();
            assert_eq!((states.has, states.asked), (has, asked));
            (is_made_whole(car as usize, None), leonida_is_being_made(BASE, &t.table, car), is_at_rest(BASE, &t.table, car))
        };
        assert_eq!(seen(0, 20), (false, true, false), "new");
        assert_eq!(seen(20, 20), (true, false, true), "there");
        // (On the way out of its last state, not new: the other way round it would be the new one.)
        assert_eq!(seen(20, 0), (false, false, false), "there, and asked for none");
    }

    #[test]
    fn what_is_being_made_is_not_found_in_the_titles_tables() {
        let (t, _) = fresh();
        let [ped, car] = [Kind::Ped, Kind::Vehicle].map(|kind| t.make(kind, at(10.0)));
        let found = |entity| {
            [t.table.ped_pool, t.table.vehicle_pool].into_iter().any(|pool| {
                trainer::find_nearby_entities_in_pool(BASE, &t.table, pool, HERE, 50.0, &[], 99).iter().any(|f| f.1 == entity)
            })
        };
        for one in [ped, car] {
            // (Has, is to have): none yet; asked away in that moment; there; on its way to another, as one that was there long.
            let seen = [(0, 12), (0, 0), (12, 12), (12, 3)].map(|(has, asked)| {
                fake_title::has_state(one, has, asked);
                (found(one), is_at_rest(BASE, &t.table, one))
            });
            assert_eq!(seen, [(false, false), (false, false), (true, true), (true, false)]);
        }
        // A character with its state that is not in the world yet.
        fake_title::has_state(ped, 12, 12);
        for (marks, there) in [(0, false), (BEGUN, false), (BEGUN | DONE, true)] {
            fake_title::set_in_the_world(ped, marks);
            assert_eq!((found(ped), is_at_rest(BASE, &t.table, ped)), (there, there), "{marks}");
        }
    }

    /// One that is known already: a friend's old car, a driver that was refused, somebody of the menu's.
    #[test]
    fn what_is_known_waits_until_it_is_whole_whoever_asks() {
        let (t, me) = fresh();
        let [car, menus] = [40.0, 60.0].map(|m| t.make(Kind::Vehicle, at(m)));
        let [driver, stands, called] = [40.0, 10.0, 15.0].map(|m| t.make(Kind::Ped, at(m)));
        t.sit(driver, car, 0);
        let all = [car, driver, stands, menus, called];
        all.iter().for_each(|one| fake_title::has_state(*one, 0, 12));
        despawn_any_entities(BASE, &t.table, &all[..3], me, 0, &[]);
        assert!(destroy_vehicle_safe(BASE, &t.table, menus) && destroy_ped_deferred_safe(BASE, &t.table, called), "they go, later");
        detach_ped_from_vehicle(BASE, &t.table, driver);
        put_out_of_sight(BASE, &t.table, stands);
        assert!(!ped_can_be_seated(BASE, &t.table, called, menus));
        take_who_waited(BASE, &t.table);
        assert_eq!((t.did(), fake_title::is_there_for_all(stands)), (vec![], [true; 2]));
        all.iter().for_each(|one| fake_title::has_state(*one, 12, 12));
        assert!(ped_can_be_seated(BASE, &t.table, called, menus));
        take_who_waited(BASE, &t.table);
        let mut gone = t.deleted();
        gone.sort_unstable();
        let mut whole = all.to_vec();
        whole.sort_unstable();
        assert_eq!(gone, whole);
        assert!(!ANY_WAITS.load(Ordering::SeqCst));
    }

    /// A character that has a state still and not the part everything of theirs goes by: asked for any other part of theirs,
    /// the title makes it by that one. They are nobody for whoever goes through the tables, however long they are there.
    #[test]
    fn who_is_half_gone_is_not_found_in_the_titles_tables() {
        let (t, me) = fresh();
        let [whole, half] = [10.0, 12.0].map(|m| t.make(Kind::Ped, at(m)));
        let found = || {
            let near = trainer::find_nearby_entities_in_pool(BASE, &t.table, t.table.ped_pool, HERE, 100.0, &[me], 64);
            near.iter().map(|one| one.1).collect::<Vec<u64>>()
        };
        assert_eq!(found().len(), 2);
        fake_title::take_parts(half);
        assert_eq!(found(), [whole]);
        BEING_MADE.lock().unwrap().iter_mut().for_each(|a| a.since_ms = 0);
        assert!(found() == [whole] && !is_at_rest(BASE, &t.table, half) && is_at_rest(BASE, &t.table, whole));
    }

    /// A guest hits a passer-by of the host's who dies there in the same moment; a friend whose health is looked at.
    #[test]
    fn nobody_who_is_half_gone_is_made_a_health() {
        let (t, me) = fresh();
        let ped = t.make(Kind::Ped, at(10.0));
        assert!(ensure_read_ped_health(BASE, &t.table, ped).is_some());
        fake_title::take_parts(ped);
        assert_eq!(ensure_read_ped_health(BASE, &t.table, ped), None);
        assert!(!apply_network_damage_to_ped(BASE, &t.table, ped, 50.0, false));
        assert!(!apply_attributed_network_damage_to_ped(BASE, &t.table, ped, me, 50.0, 0, true));
    }

    /// The title as it is for the tests of what it makes a part for.
    fn that_makes_parts() -> (Title, u64) {
        let (mut t, me) = fresh();
        fake_title::makes_parts(&mut t.table);
        done_later().clear();
        (t, me)
    }

    #[test]
    fn who_is_half_gone_is_not_told_to_stay_on_what_they_ride() {
        let (t, _) = that_makes_parts();
        let [ped, player] = [10.0, 12.0].map(|m| t.make(Kind::Ped, at(m)));
        [ped, player].into_iter().for_each(fake_title::take_parts);
        holds_on(BASE, &t.table, ped, true);
        // (The player's own, who was a passenger and is so no more: they died there.)
        COOP_LOCAL_PASSENGER_KNOCKOFF_LOCKED.store(true, Ordering::Release);
        unlock_local_passenger_knockoff(BASE, &t.table, player);
        do_what_waited(BASE, &t.table);
        assert!(done_later().is_empty() && !fake_title::rides_with(ped).0);
    }

    #[test]
    fn nothing_is_put_in_the_hand_of_who_is_half_gone() {
        let (t, _) = that_makes_parts();
        let ped = t.make(Kind::Ped, at(10.0));
        fake_title::take_parts(ped);
        assert_eq!(sync_coop_peer_weapon(BASE, &t.table, ped, 0), None, "asked again a little later");
        assert!(!arm_ped_with_weapon(BASE, &t.table, ped, 0xF157));
        do_what_waited(BASE, &t.table);
        assert!(done_later().is_empty() && fake_title::rides_with(ped).1 == 0);
    }

    /// `fights` says how somebody fights: of who is all there, and then of who is half gone, for whom nothing is asked.
    fn a_fighter_who_goes(fights: impl Fn(&RvaTable, u64, u64)) {
        let (t, me) = that_makes_parts();
        let ped = t.make(Kind::Ped, at(10.0));
        fights(&t.table, me, ped);
        fake_title::take_parts(ped);
        fights(&t.table, me, ped);
    }

    #[test]
    fn a_friend_who_shoots_and_is_half_gone_is_let_be() {
        a_fighter_who_goes(|table, _, ped| set_sure_shot(BASE, table, ped, true));
    }

    #[test]
    fn a_bodyguard_who_is_half_gone_is_let_be() {
        a_fighter_who_goes(|table, me, ped| apply_bodyguard_loyalty_state(BASE, table, me, ped));
    }

    #[test]
    fn a_zombie_who_is_half_gone_is_let_be() {
        a_fighter_who_goes(|table, me, ped| convert_ped_to_zombie(BASE, table, ped, me, false));
    }

    #[test]
    fn the_doors_of_a_vehicle_that_is_half_gone_are_left_alone() {
        let (t, _) = that_makes_parts();
        let car = t.make(Kind::Vehicle, at(20.0));
        fake_title::take_parts(car);
        ensure_warped_vehicle_ready(BASE, &t.table, car);
        do_what_waited(BASE, &t.table);
        assert!(!fake_title::is_unlocked(car));
    }

    /// The same of who is still being made: as soon as they are.
    #[test]
    fn who_is_being_made_rides_and_holds_as_told_once_made() {
        let (t, _) = that_makes_parts();
        let [ped, car] = [(Kind::Ped, 30.0), (Kind::Vehicle, 40.0)].map(|(kind, m)| t.make(kind, at(m)));
        [ped, car].iter().for_each(|one| fake_title::has_state(*one, 0, 12));
        holds_on(BASE, &t.table, ped, true);
        lock_vehicle(BASE, &t.table, car, false);
        assert_eq!(sync_coop_peer_weapon(BASE, &t.table, ped, 0), None);
        do_what_waited(BASE, &t.table);
        assert!(fake_title::rides_with(ped) == (false, 0) && !fake_title::is_unlocked(car), "nothing is asked for them yet");
        [ped, car].iter().for_each(|one| fake_title::has_state(*one, 12, 12));
        do_what_waited(BASE, &t.table);
        assert_eq!(sync_coop_peer_weapon(BASE, &t.table, ped, 0), Some(0));
        assert!(fake_title::rides_with(ped) == (true, 0xF157) && fake_title::is_unlocked(car) && done_later().is_empty());
    }

    /// Things a mission or the menu made, and the vehicles the menu's effects throw: they went past the gate.
    #[test]
    fn things_and_the_menus_vehicles_wait_as_well() {
        let (t, _) = fresh();
        ASKED_OUT.lock().unwrap().clear();
        let [thing, thrown, old, replaced, new] = [Kind::Object, Kind::Object, Kind::Vehicle, Kind::Vehicle, Kind::Vehicle]
            .map(|kind| t.make(kind, at(20.0)));
        [thing, thrown, old, replaced].iter().for_each(|one| fake_title::has_state(*one, 0, 12));
        assert!(!destroy_spooner_entity_by_kind_safe(BASE, &t.table, thing, 3));
        take_away(BASE, &t.table, thrown);
        *CHAOS_VEH_RING.lock().unwrap() = Default::default();
        let spec = |replace_old_veh| ChaosVehSpec {
            pos: at(20.0),
            right: [1.0, 0.0, 0.0],
            fwd: [0.0, 1.0, 0.0],
            paint_rgb: [0; 3],
            paint_preset: 0,
            replace_old_veh,
            is_police_swap: false,
        };
        apply_chaos_spawned_vehicle(BASE, &t.table, old, spec(0));
        apply_chaos_spawned_vehicle(BASE, &t.table, new, spec(replaced));
        take_who_waited(BASE, &t.table);
        assert_eq!(t.deleted(), [], "nothing that has no state goes");
        [thing, thrown, old, replaced].iter().for_each(|one| fake_title::has_state(*one, 12, 12));
        take_who_waited(BASE, &t.table);
        let mut gone = t.deleted();
        gone.sort_unstable();
        let mut whole = vec![thing, replaced];
        whole.sort_unstable();
        assert_eq!(gone, whole);
        // (The one in the air is asked for by its own look at each update.)
        take_away(BASE, &t.table, thrown);
        assert_eq!(t.deleted(), [thrown]);
        nobody_waits();
    }

    #[test]
    fn who_is_put_somewhere_while_being_made_is_there_once_made() {
        let (t, _) = fresh();
        done_later().clear();
        for kind in [Kind::Ped, Kind::Vehicle, Kind::Object] {
            let one = t.make(kind, at(10.0));
            fake_title::has_state(one, 0, 12);
            // The last word counts.
            assert!(teleport_entity_native(BASE, &t.table, one, at(50.0), None, true));
            assert!(teleport_entity_native(BASE, &t.table, one, at(60.0), None, true));
            do_what_waited(BASE, &t.table);
            assert_eq!((fake_title::place(one), t.did()), (at(10.0), vec![]), "{kind:?}");
            assert!(ANY_DONE_LATER.load(Ordering::SeqCst) && leonida_needs_tick());
            fake_title::has_state(one, 12, 12);
            do_what_waited(BASE, &t.table);
            assert!(length(minus(fake_title::place(one), at(60.0))) < 0.1, "{kind:?}: {:?}", fake_title::place(one));
            assert!(!ANY_DONE_LATER.load(Ordering::SeqCst));
            let _ = t.did();
        }
        // Never for one that goes, or whose place another has; and not for ever.
        let [goes, gone, never] = [10.0, 20.0, 30.0].map(|m| t.make(Kind::Ped, at(m)));
        [goes, gone, never].iter().for_each(|one| fake_title::has_state(*one, 0, 12));
        [goes, gone, never].iter().for_each(|one| _ = teleport_entity_native(BASE, &t.table, *one, at(50.0), None, true));
        fake_title::mark_going(goes);
        fake_title::renumber(gone);
        do_what_waited(BASE, &t.table);
        assert_eq!(done_later().iter().map(|l| l.entity).collect::<Vec<_>>(), [never]);
        let since = done_later()[0].since_ms;
        do_what_waited_by(BASE, &t.table, since + DONE_LATER_MS);
        assert!(done_later().is_empty() && t.did().is_empty());
        assert!(!teleport_entity_native(BASE, &t.table, goes, at(50.0), None, true));
    }

    /// The commands of an update are run before what waits: a thing may be whole by then, and be sent somewhere else.
    #[test]
    fn what_is_done_now_is_not_undone_by_what_waited() {
        let (t, _) = fresh();
        done_later().clear();
        let god: u32 = GOD_PROOF_FLAGS.iter().map(|flag| 1 << flag).sum();
        // A harm that is none of those.
        const OTHER: u32 = 1 << 7;
        assert_eq!(god & OTHER, 0);
        for kind in [Kind::Ped, Kind::Vehicle] {
            let one = t.make(kind, at(10.0));
            fake_title::has_state(one, 0, 12);
            assert!(teleport_entity_native(BASE, &t.table, one, at(50.0), None, true));
            call_damage_proof(BASE, &t.table, one, true);
            set_harm(BASE, &t.table, one, OTHER, true);
            fake_title::has_state(one, 12, 12);
            assert!(teleport_entity_native(BASE, &t.table, one, at(200.0), None, true));
            // (There is no part of it yet: nothing to turn off, but for what waits.)
            call_damage_proof(BASE, &t.table, one, false);
            do_what_waited(BASE, &t.table);
            assert!(length(minus(fake_title::place(one), at(200.0))) < 0.1, "{kind:?}: {:?}", fake_title::place(one));
            assert_eq!(fake_title::proofs(one), OTHER, "{kind:?}: what was not taken back is done");
            // The same of one it has; and of flames alone.
            fake_title::has_state(one, 12, 3);
            call_damage_proof(BASE, &t.table, one, true);
            assert_eq!(fake_title::proofs(one), god | OTHER);
            fake_title::has_state(one, 0, 12);
            apply_entity_fireproof_native(BASE, &t.table, one, true);
            fake_title::has_state(one, 12, 12);
            apply_entity_fireproof_native(BASE, &t.table, one, false);
            do_what_waited(BASE, &t.table);
            assert_eq!(fake_title::proofs(one) & 1 << 1, 0, "{kind:?}");
            assert!(done_later().is_empty());
        }
    }

    /// Asked for once, and early, of a character that is never put in the world: they count as whole after ten seconds.
    #[test]
    fn what_was_asked_for_early_waits_until_one_counts_as_whole() {
        let (t, _) = fresh();
        done_later().clear();
        let ped = t.make(Kind::Ped, at(10.0));
        fake_title::set_in_the_world(ped, 0);
        assert!(teleport_entity_native(BASE, &t.table, ped, at(50.0), None, true));
        let since = done_later()[0].since_ms;
        do_what_waited_by(BASE, &t.table, since + BEING_MADE_MOST_MS - 1);
        assert_eq!((done_later().len(), fake_title::place(ped)), (1, at(10.0)));
        BEING_MADE.lock().unwrap().iter_mut().for_each(|a| a.since_ms = 0);
        // (The clock of the machine may be young: it counts as whole once that is ten seconds.)
        if hook_monotonic_ms() >= BEING_MADE_MOST_MS {
            do_what_waited_by(BASE, &t.table, since + BEING_MADE_MOST_MS);
            assert!(length(minus(fake_title::place(ped), at(50.0))) < 0.1);
        }
        done_later().clear();
        const { assert!(DONE_LATER_MS > BEING_MADE_MOST_MS) };
    }

    /// What keeps something from harm is a part the title makes when it is asked for it.
    #[test]
    fn who_is_kept_from_harm_while_being_made_is_once_made() {
        let (t, _) = fresh();
        done_later().clear();
        let ped = t.make(Kind::Ped, at(10.0));
        fake_title::has_state(ped, 0, 12);
        call_damage_proof(BASE, &t.table, ped, true);
        set_harm(BASE, &t.table, ped, 1 << 9 | 1 << 11, true);
        // The last word on each harm counts.
        set_harm(BASE, &t.table, ped, 1 << 11, false);
        apply_entity_fireproof_native(BASE, &t.table, ped, true);
        assert_eq!((fake_title::proofs(ped), proofs_of(BASE, &t.table, fake_title::number(ped))), (0, None), "no part is made yet");
        fake_title::has_state(ped, 12, 12);
        do_what_waited(BASE, &t.table);
        let god: u32 = GOD_PROOF_FLAGS.iter().map(|flag| 1 << flag).sum();
        assert_ne!(god & 1 << 11, 0, "said with the rest first, and taken back since");
        assert_eq!(fake_title::proofs(ped), (god | 1 << 9 | 1 << 1) & !(1 << 11));
        assert!(done_later().is_empty());
        // And it is not asked of one that goes.
        let goes = t.make(Kind::Vehicle, at(20.0));
        fake_title::mark_going(goes);
        call_damage_proof(BASE, &t.table, goes, true);
        assert!(done_later().is_empty() && proofs_of(BASE, &t.table, fake_title::number(goes)).is_none());
    }

    #[test]
    fn who_is_hidden_while_being_made_is_once_made() {
        let (t, _) = fresh();
        done_later().clear();
        for kind in [Kind::Ped, Kind::Vehicle] {
            let one = t.make(kind, at(10.0));
            fake_title::has_state(one, 0, 12);
            apply_entity_visible_native(BASE, &t.table, one, false);
            apply_entity_collision_native(BASE, &t.table, one, true);
            apply_entity_collision_native(BASE, &t.table, one, false);
            do_what_waited(BASE, &t.table);
            assert_eq!(fake_title::is_there_for_all(one), [true; 2], "nothing is asked for it yet");
            fake_title::has_state(one, 12, 12);
            do_what_waited(BASE, &t.table);
            assert_eq!(fake_title::is_there_for_all(one), [false; 2]);
            // And it is shown before it was ever made: the last word.
            fake_title::has_state(one, 0, 12);
            apply_entity_visible_native(BASE, &t.table, one, false);
            apply_entity_visible_native(BASE, &t.table, one, true);
            fake_title::has_state(one, 12, 12);
            do_what_waited(BASE, &t.table);
            assert_eq!(fake_title::is_there_for_all(one), [false, true]);
            assert!(done_later().is_empty());
            // What waited does not undo what was done since: it is whole, and shown and solid, before what waits is looked at.
            fake_title::has_state(one, 0, 12);
            apply_entity_visible_native(BASE, &t.table, one, false);
            apply_entity_collision_native(BASE, &t.table, one, false);
            fake_title::has_state(one, 12, 12);
            apply_entity_visible_native(BASE, &t.table, one, true);
            apply_entity_collision_native(BASE, &t.table, one, true);
            do_what_waited(BASE, &t.table);
            assert_eq!(fake_title::is_there_for_all(one), [true; 2]);
        }
    }

    #[test]
    fn who_is_never_put_in_the_world_counts_as_whole_in_the_end() {
        let (mut all, never) = (Vec::new(), Made::NotInTheWorld);
        let made: Vec<bool> = (0..1_200u64).map(|i| is_still_made(&mut all, (0x5_0000, 7), never, 1_000 + 10 * i)).collect();
        assert_eq!(made.iter().filter(|m| **m).count(), 1_000);
        assert!(!made[1_199]);
        // Another at its address, and the same one after a while with nobody looking: from the beginning.
        assert!(is_still_made(&mut all, (0x5_0000, 8), never, 13_000) && is_still_made(&mut all, (0x5_0000, 7), never, 20_000));
        assert_eq!(all.len(), 1);
        // One that had no state for long, and has it at last, is not in the world for that.
        let mut all = Vec::new();
        assert!((0..2_000u64).all(|i| is_still_made(&mut all, (0x5_0000, 7), Made::NoState, 10 * i)));
        let made = (0..2_000u64).take_while(|i| is_still_made(&mut all, (0x5_0000, 7), never, 20_000 + 10 * i)).count();
        assert_eq!(made, 1_000);
    }

    /// However long it is there: the title would put it in the world without its parts. Its states are (0, 0) as well once
    /// somebody else has asked it away.
    #[test]
    fn what_has_no_state_is_never_taken_away() {
        let (t, me) = fresh();
        for (kind, asked) in [(Kind::Ped, 0), (Kind::Ped, 12), (Kind::Vehicle, 0), (Kind::Vehicle, 20)] {
            let one = t.make(kind, at(10.0));
            fake_title::has_state(one, 0, asked);
            assert!(leonida_is_being_made(BASE, &t.table, one));
            // Seen for much longer than anything takes.
            BEING_MADE.lock().unwrap().iter_mut().for_each(|a| a.since_ms = 0);
            assert!(leonida_is_being_made(BASE, &t.table, one) && !is_at_rest(BASE, &t.table, one), "{kind:?}, asked for {asked}");
            despawn_any_entities(BASE, &t.table, &[one], me, 0, &[]);
            let _ = destroy_vehicle_safe(BASE, &t.table, one);
            let _ = destroy_ped_deferred_safe(BASE, &t.table, one);
            (0..80).for_each(|tick| take_own_streets_away(BASE, &t.table, 8 * tick, me, 0, 0, HERE, &[me], 0));
            assert!(t.did().is_empty() && t.live(one));
            fake_title::remove(one);
        }
        nobody_waits();
    }
}
