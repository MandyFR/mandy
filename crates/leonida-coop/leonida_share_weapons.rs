// The weapons the players put down for each other: included into `hook.rs`, for `leonida_share.rs`. Written for Leonida.
//
// A weapon that leaves this player's hands and is no longer theirs lies on the ground, whoever took it out of them (the
// title's own gesture, the F4 menu): the object it became is looked for beside the player and said to the others, whose
// games show the same. One of them who comes to it asks for it; the first one gets it, once, by the same yes as a gift.
//
// The title's own pickup is never touched: this player may still take theirs back afterwards.

/// One of this player's weapons on the ground.
struct Dropped {
    entity: u64,
    number: u32,
    weapon: u32,
    since: u64,
    /// Who got it: the others are told no, and it is not said any more.
    by: Option<u32>,
}

#[derive(Clone, Copy, Default)]
struct Hand {
    weapon: u32,
    /// The object in the hand and its model, once the title has one there.
    object: u64,
    model: u64,
}

/// A weapon that is no longer in the hand: whether it is still carried is asked of the title, then it is looked for.
struct Lost {
    hand: Hand,
    at: u64,
    /// The objects of its model that were there while it was still held.
    before: Vec<u64>,
    /// No longer carried.
    gone: bool,
}

struct Ground {
    hand: Hand,
    /// The objects of the held weapon's model around the player at the last look.
    around: Vec<u64>,
    lost: Option<Lost>,
    dropped: Vec<Dropped>,
}

static GROUND: Mutex<Ground> = Mutex::new(Ground {
    hand: Hand { weapon: 0, object: 0, model: 0 },
    around: Vec::new(),
    lost: None,
    dropped: Vec::new(),
});

/// How far from the player a weapon put down is looked for, in metres, and for how many updates of the game.
const DROPPED_M: f32 = 6.0;
const LOST_FOR: u64 = 240;
/// How many of this player's lie there for the others, and for how many updates one does.
const DROPPED_MOST: usize = 6;
const DROPPED_FOR: u64 = 20_000;
/// The rounds that go with one: how many the title left in it is not known.
const DROPPED_ROUNDS: u16 = 100;
/// How near a weapon is at a player's feet, and how near the one who asks for this player's has to be: their place here
/// is a moment old.
const AT_FEET_M: f32 = 1.8;
const TAKER_M: f32 = 6.0;

fn ground() -> std::sync::MutexGuard<'static, Ground> {
    GROUND.lock().unwrap_or_else(|e| e.into_inner())
}

/// A weapon that left the hand, for the application to ask the title whether the player still carries it
/// ([`leonida_weapon_gone`]).
pub fn leonida_weapon_put_away() -> Option<u32> {
    let ground = GROUND.try_lock().ok()?;
    ground.lost.as_ref().filter(|l| !l.gone).map(|l| l.hand.weapon)
}

/// The title's answer: the player no longer carries `weapon`, or still does.
pub fn leonida_weapon_gone(weapon: u32, gone: bool) {
    let mut ground = ground();
    if ground.lost.as_ref().is_some_and(|l| l.hand.weapon == weapon) {
        if gone {
            ground.lost.iter_mut().for_each(|l| l.gone = true);
        } else {
            ground.lost = None;
        }
    }
}

/// The object in the character's hand, 0 for none.
fn held_object(title: &Title<'_>) -> u64 {
    if title.rvas.fn_get_ped_held_weapon_obj == 0 {
        return 0;
    }
    let Some(ped) = get_entity_script_handle(title.base, title.rvas, title.local_ped) else { return 0 };
    // SAFETY: the title's own look at a character's weapon object, by the reference the engine makes of it.
    let held: extern "system" fn(*const trainer::ScriptHandle) -> u64 =
        unsafe { std::mem::transmute((title.base + title.rvas.fn_get_ped_held_weapon_obj) as usize) };
    let object = held(&ped);
    if object > 0x10000 && title.live(ThingKind::Weapon, object) { object } else { 0 }
}

/// A look at the hand and the ground, and this player's weapons there as they are now.
fn own_weapons(title: &Title<'_>, me: [f32; 3]) -> Vec<Seen> {
    let mut guard = ground();
    let ground = &mut *guard;
    let tick = title.tick;
    let around = |model| trainer::collect_objects_in_pool_by_hash(title.base, title.rvas, me, DROPPED_M, model);

    let on_foot = title.local_veh <= 0x10000;
    let weapon = if on_foot { weapon_in_hand(title.base, title.rvas, title.local_ped) } else { 0 };
    if weapon != ground.hand.weapon {
        let (hand, before) = (ground.hand, std::mem::take(&mut ground.around));
        if on_foot && hand.weapon != 0 && hand.model != 0 {
            ground.lost = Some(Lost { hand, at: tick, before, gone: false });
        }
        ground.hand = Hand { weapon, ..Hand::default() };
    }
    if weapon != 0 {
        if ground.hand.model == 0 {
            let object = held_object(title);
            (ground.hand.object, ground.hand.model) = (object, if object == 0 { 0 } else { read_entity_model_hash64(object) });
        }
        if ground.hand.model != 0 {
            ground.around = around(ground.hand.model);
        }
    }

    if let Some(lost) = &ground.lost {
        // A new object, or the one that was in the hand, let go.
        let Hand { weapon, object, model } = lost.hand;
        let known = |e: &u64| {
            *e != object && lost.before.contains(e) || ground.dropped.iter().any(|d| d.entity == *e)
        };
        let found = if lost.gone { around(model).into_iter().find(|e| !known(e)) } else { None };
        if let Some(entity) = found {
            if ground.dropped.len() >= DROPPED_MOST {
                ground.dropped.remove(0);
            }
            ground.dropped.push(Dropped { entity, number: title.number(entity), weapon, since: tick, by: None });
            ground.lost = None;
        } else if tick.saturating_sub(lost.at) > LOST_FOR {
            ground.lost = None;
        }
    }

    ground.dropped.retain(|d| {
        let there = title.live(ThingKind::Weapon, d.entity) && title.number(d.entity) == d.number;
        there && tick.saturating_sub(d.since) < DROPPED_FOR
    });
    let seen = |d: &Dropped| {
        let thing = title.read(d.entity, ThingKind::Weapon)?;
        let thing = Thing { item: d.weapon, amount: DROPPED_ROUNDS, vel: [0.0; 3], ..thing };
        Some(Seen { entity: d.entity, mark: u64::from(d.number), thing })
    };
    ground.dropped.iter().filter(|d| d.by.is_none()).filter_map(seen).collect()
}

/// Players ask for weapons of this one's: the first one there gets it. `mine`: what they are called.
fn give_dropped(title: &Title<'_>, asked: Vec<(u32, u16)>) {
    for (by, id) in asked {
        let one = crate::share::with(|s| s.mine.all(ThingKind::Weapon).iter().find(|w| w.thing.id == id).cloned());
        let Some(one) = one else { continue };
        let near = title.players.iter().find(|p| p.id == by).and_then(|p| p.at).is_some_and(|at| {
            (0..3).map(|i| (at[i] - one.thing.pos[i]).powi(2)).sum::<f32>() < TAKER_M * TAKER_M
        });
        let mut ground = ground();
        let Some(dropped) = ground.dropped.iter_mut().find(|d| d.entity == one.entity && near) else { continue };
        if *dropped.by.get_or_insert(by) == by {
            crate::gifts::hand_over(by, id);
        }
    }
}

/// The other player's weapon at this one's feet, on foot.
fn weapon_at_feet(title: &Title<'_>, me: [f32; 3]) -> Option<(u32, Thing)> {
    if title.local_veh > 0x10000 {
        return None;
    }
    crate::share::with(|s| s.theirs.nearest(ThingKind::Weapon, me, AT_FEET_M))
}

/// After a session: nothing of it is left. (The objects are the title's own.)
fn forget_ground() {
    if let Ok(mut ground) = GROUND.try_lock() {
        (ground.lost, ground.hand) = (None, Hand::default());
        ground.dropped.clear();
        ground.around.clear();
    }
}
