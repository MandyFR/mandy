// What the players make appear, in the title: included into `hook.rs` so it can use the engine's calls into it.
// Written for Leonida. What is to be there, and when, is `share.rs`'s; here a copy is made, moved and taken away, and
// this player's own things are read.
//
// A vehicle's copy is made the way another player's vehicle is ([`request_coop_peer_vehicle_spawn`], the title's own
// creation, which does not wait), under a number of its own, and leaves as one does ([`despawn_coop_entities`]).

use crate::share::{Make, Seen, World};
use menyoo_mp_proto::{THING_COLOUR, THING_COLOUR_2, THING_DRIVEN, THING_WRECKED, Thing, ThingKind};

/// Marks the engine's number of an asked creation as a copy's: neither a player's (32 bits) nor the traffic's (bit 63).
const COPY_KEY: u64 = 1 << 62;

/// This player's own vehicle of the F4 menu, as the application last told: its address, 0 for none.
static OWN_VEHICLE: AtomicU64 = AtomicU64::new(0);
/// The last session step had copies or things to say: one more is due after the session.
static SHARE_ON: AtomicBool = AtomicBool::new(false);

/// The vehicle the title keeps as its spawn's last one, 0 for none: told on the title's thread before each step.
pub fn leonida_own_vehicle(entity: u64) {
    OWN_VEHICLE.store(entity, Ordering::Release);
}

/// For tests: what the others said, what of it is here or waits to go, and what this player says.
pub fn leonida_share_line() -> String {
    crate::share::with(|s| {
        let [said, here, going] = s.theirs.counts();
        let own: usize = ThingKind::ALL.iter().map(|k| s.mine.all(*k).len()).sum();
        format!("others: {said} said, {here} here, {going} to go; own: {own}")
    })
}

/// The updates of the game between two looks at this player's own things: a vehicle that rolls is said ten times a
/// second.
const LOOK_EVERY: u64 = 3;
/// And between two looks at whether a vehicle is wrecked.
const WRECK_EVERY: u64 = 30;

/// Whether the copies have something to do still, in a session or after it. Lock-free.
fn share_waits() -> bool {
    SHARE_ON.load(Ordering::Acquire) || crate::share::busy() || OBJECTS_ON.load(Ordering::Acquire)
}

struct Title<'a> {
    base: u64,
    rvas: &'a RvaTable,
    tick: u64,
    /// Since the last step, in seconds.
    dt_s: f32,
    local_ped: u64,
    local_veh: u64,
    players: Vec<crate::coop::SharePlayer>,
    /// What goes at the end of the step, once the copies' state says so.
    gone: Vec<u64>,
    /// The copies there are: none stands in the way of itself.
    copies: Vec<u64>,
}

impl Title<'_> {
    fn pool(&self, kind: ThingKind) -> u64 {
        match kind {
            ThingKind::Vehicle => self.rvas.vehicle_pool,
            ThingKind::Person => self.rvas.ped_pool,
            ThingKind::Object | ThingKind::Weapon => self.rvas.object_pool,
        }
    }

    fn read(&self, entity: u64, kind: ThingKind) -> Option<Thing> {
        let (pos, turn) = self.place(entity)?;
        let vel = read_entity_velocity_direct(self.base, self.rvas, entity).unwrap_or([0.0; 3]);
        let model = read_entity_model_hash64(entity);
        let still = vel.iter().all(|v| v.is_finite());
        (model != 0 && pos.iter().all(|v| v.is_finite()) && pos != [0.0; 3]).then(|| Thing {
            model,
            pos,
            turn,
            vel: if still { vel } else { [0.0; 3] },
            ..self.look_of(entity, kind)
        })
    }

    /// Its colours, and whether it is driven or wrecked.
    fn look_of(&self, entity: u64, kind: ThingKind) -> Thing {
        let mut t = Thing::default();
        if kind != ThingKind::Vehicle {
            return t;
        }
        let (base, rvas) = (self.base, self.rvas);
        let first = read_vehicle_primary_rgb_2tier(base, rvas, entity).map(|c| (c, 0, THING_COLOUR));
        let second = read_vehicle_secondary_rgb_2tier(base, rvas, entity).map(|c| (c, 1, THING_COLOUR_2));
        for (colour, at, flag) in [first, second].into_iter().flatten() {
            t.colours[at] = colour;
            t.flags |= flag;
        }
        if read_veh_driver_ped_safe(base, rvas, entity).is_some_and(|d| d > 0x10000) {
            t.flags |= THING_DRIVEN;
        }
        if self.is_wreck(entity) {
            t.flags |= THING_WRECKED;
        }
        t
    }

    fn is_wreck(&self, entity: u64) -> bool {
        let snap = read_veh_damage_snapshot(self.base, self.rvas, entity, false);
        snap.damage_flags & crate::coop::VEH_DMG_FLAG_WRECKED != 0
    }

    fn in_vehicle_of(&self, entity: u64) -> bool {
        entity == self.local_veh || self.players.iter().any(|p| p.in_vehicle == entity)
    }
}

impl World for Title<'_> {
    fn knows(&self, kind: ThingKind, thing: &Thing) -> bool {
        let id = resolve_model_id_any(self.base, self.rvas, thing.model);
        match kind {
            ThingKind::Vehicle => is_vehicle_model(self.base, self.rvas, id),
            ThingKind::Object => is_object_model(self.base, self.rvas, id),
            // A weapon on the ground is shown as the object it is.
            ThingKind::Weapon => thing.item != 0 && is_object_model(self.base, self.rvas, id),
            ThingKind::Person => is_ped_model(self.base, self.rvas, id),
        }
    }

    fn live(&self, kind: ThingKind, entity: u64) -> bool {
        trainer::is_entity_live_in_pool(self.base, self.rvas, self.pool(kind), entity)
    }

    fn number(&self, entity: u64) -> u32 {
        entity_number(self.rvas, entity)
    }

    fn place(&self, entity: u64) -> Option<([f32; 3], [f32; 3])> {
        let (right, fwd, up, pos) = trainer::read_entity_basis_and_pos(entity, self.rvas)?;
        let (heading, pitch, roll) = extract_yaw_pitch_roll_from_basis(right, fwd, up);
        Some((pos, [heading, pitch, roll]))
    }

    fn used(&self, kind: ThingKind, entity: u64) -> bool {
        kind == ThingKind::Vehicle
            && (self.in_vehicle_of(entity) || coop_vehicle_has_other_occupant(self.base, self.rvas, entity, 0))
    }

    fn wrecked(&self, kind: ThingKind, entity: u64) -> bool {
        kind == ThingKind::Vehicle && self.tick % WRECK_EVERY == 0 && self.is_wreck(entity)
    }

    fn left_by(&self, owner: u32, thing: &Thing) -> Option<u64> {
        let left = self.players.iter().find(|p| p.id == owner).map(|p| p.left)?;
        let near = |at: [f32; 3]| (0..3).map(|i| (at[i] - thing.pos[i]).powi(2)).sum::<f32>() < 100.0;
        (left > 0x10000
            // (Not one of this world they had borrowed.)
            && made_here(self.rvas, left)
            && !self.copies.contains(&left)
            && self.live(ThingKind::Vehicle, left)
            && read_entity_model_hash64(left) == thing.model
            && self.place(left).is_some_and(|(at, _)| near(at)))
        .then_some(left)
    }

    fn room(&self, kind: ThingKind, thing: &Thing) -> bool {
        // A vehicle made inside another throws both about.
        let nothing_near = |pool, metres| {
            trainer::find_nearby_entities_in_pool(self.base, self.rvas, pool, thing.pos, metres, &[], 1).is_empty()
        };
        kind != ThingKind::Vehicle
            || nothing_near(self.rvas.vehicle_pool, 2.5) && nothing_near(self.rvas.ped_pool, 1.5)
    }

    fn make(&mut self, uid: u32, kind: ThingKind, thing: &Thing) -> Make {
        if kind == ThingKind::Person {
            return make_person(self, uid, thing);
        }
        if kind != ThingKind::Vehicle {
            let made = make_object(self, &mut objects(), uid, thing);
            OBJECTS_ON.store(true, Ordering::Release);
            return made;
        }
        let [heading, pitch, roll] = thing.turn;
        let key = COPY_KEY | u64::from(uid);
        let (base, rvas, model) = (self.base, self.rvas, thing.model);
        if coop_veh_is_inflight(key, self.tick) {
            return Make::Asked;
        }
        match request_coop_peer_vehicle_spawn(base, rvas, key, model, thing.pos, heading, pitch, roll, self.tick) {
            true => Make::Asked,
            false => Make::NotYet,
        }
    }

    fn not_wanted(&mut self, uid: u32) {
        person_not_wanted(uid);
    }

    fn put(&mut self, _kind: ThingKind, entity: u64, thing: &Thing) {
        let [heading, pitch, roll] = thing.turn;
        let (right, fwd, _) = build_basis_from_yaw_pitch_roll(heading, pitch, roll);
        let still = thing.vel.iter().all(|v| v.abs() < 0.3);
        if teleport_entity_native(self.base, self.rvas, entity, thing.pos, Some((right, fwd)), still) && !still {
            set_entity_velocity_native(self.base, self.rvas, entity, thing.vel);
        }
    }

    fn walk(&mut self, uid: u32, entity: u64, thing: &Thing, ago: f32) {
        walk_person(self, uid, entity, thing, ago);
    }

    fn remove(&mut self, kind: ThingKind, entity: u64) {
        if kind == ThingKind::Vehicle {
            self.gone.push(entity);
        } else {
            destroy_object(self, entity);
        }
    }
}

/// Whether an asked creation that has ended is a copy's.
fn is_copy_key(key: u64) -> bool {
    key & (COPY_KEY | COOP_WS_TAG_BIT) == COPY_KEY
}

/// Whether the copy asked for as `key` is still to be made.
fn copy_is_wanted(key: u64) -> bool {
    crate::share::with(|s| s.theirs.asked(coop_spawn_key_id32(key)).is_some())
}

/// The title made the vehicle asked for as `key`: ready to be used, in its maker's colours. False when nobody wants it
/// any more: the engine takes it away.
fn copy_made(base: u64, rvas: &RvaTable, key: u64, entity: u64) -> bool {
    let uid = coop_spawn_key_id32(key);
    let Some(thing) = crate::share::with(|s| {
        let thing = s.theirs.asked(uid);
        thing.filter(|_| s.theirs.made(uid, entity, entity_number(rvas, entity)))
    }) else {
        return false;
    };
    let _ = set_vehicle_pop_type_safe(base, rvas, entity, VEH_POP_TYPE_PERMANENT);
    ensure_warped_vehicle_ready(base, rvas, entity);
    ensure_coop_vehicle_visible_and_lod0(base, rvas, entity, false);
    let _ = disarm_vehicle_theft_alarm_and_tracker(base, rvas, entity, false);
    for (at, flag) in [(0u8, THING_COLOUR), (1, THING_COLOUR_2)] {
        if thing.flags & flag != 0 {
            apply_vehicle_body_paint_rgb(base, rvas, entity, at, thing.colours[usize::from(at)], 0, true);
        }
    }
    tracing::debug!("online: another player's vehicle is here");
    true
}

/// The share's part of an update, after the engine's: what the others said was taken in it
/// ([`crate::share::SharedCmd`]). Runs after a session too, until every copy is gone.
fn step_share(base: u64, rvas: &RvaTable, tick: u64) {
    let session = crate::coop::is_active() && crate::guard::mode() != crate::guard::Mode::Door;
    if !session && !share_waits() {
        return;
    }
    let Some(local_ped) = read_local_ped(base, rvas) else { return };
    let Some((_, _, _, me)) = trainer::read_entity_basis_and_pos(local_ped, rvas) else { return };
    let Some(players) = crate::coop::leonida_share_players() else { return };
    SHARE_ON.store(session, Ordering::Release);
    let now = Instant::now();
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
    let mut title = Title {
        base,
        rvas,
        tick,
        dt_s: last.map_or(1.0 / 30.0, |at| (now - at).as_secs_f32().clamp(1.0 / 240.0, 0.1)),
        local_ped,
        local_veh: read_current_vehicle(base, rvas).unwrap_or(0),
        players,
        gone: Vec::new(),
        copies: Vec::new(),
    };
    let me = if title.local_veh > 0x10000 {
        trainer::read_entity_basis_and_pos(title.local_veh, rvas).map_or(me, |(_, _, _, p)| p)
    } else {
        me
    };
    WEAPON_IN_HAND.store(weapon_in_hand(base, rvas, local_ped), Ordering::Relaxed);
    let settled = !is_world_transition_or_loading_live(base, rvas)
        && (!session || COOP_TRANSITION_SETTLE_TICKS.load(Ordering::Relaxed) == 0);
    // One entity asked of the title in an update, the players' own before the copies.
    let free = settled && !crate::creation::queued() && no_vehicle_asked();
    if settled {
        step_objects(&title, session, free);
    }
    let own = (session && tick % LOOK_EVERY == 0)
        .then(|| {
            [
                (ThingKind::Vehicle, own_vehicle(&title)),
                (ThingKind::Object, own_objects(&title)),
                (ThingKind::Weapon, own_weapons(&title, me)),
                (ThingKind::Person, own_people(&title)),
            ]
        });
    if session {
        give_dropped(&title, crate::gifts::asked_for());
        crate::gifts::at_feet(weapon_at_feet(&title, me));
    } else {
        forget_ground();
    }
    let there: Vec<u32> = title.players.iter().map(|p| p.id).collect();
    let mut say = crate::share::with(|s| {
        if !session {
            s.mine = Default::default();
            s.theirs.clear();
        } else {
            for (kind, own) in own.into_iter().flatten() {
                s.mine.look(kind, own);
            }
            if crate::share::sees() {
                s.theirs.keep(&there, now);
            } else {
                s.theirs.clear();
            }
        }
        title.copies = s.theirs.there().map(|(_, e)| e).collect();
        // While the title changes its world nothing is moved or made in it.
        if settled {
            s.theirs.step(&mut title, me, now, free);
        }
        if session { s.mine.say(now) } else { Vec::new() }
    });
    if session {
        say.extend(crate::gifts::say(&there));
    }
    crate::coop::leonida_share(say);
    let gone = std::mem::take(&mut title.gone);
    if !gone.is_empty() {
        for &entity in &gone {
            crate::coop::leonida_forget_vehicle(entity);
            if let Ok(mut last) = COOP_LAST_LOCAL_VEH.try_lock()
                && last.0 == entity
            {
                *last = (0, [0.0; 3], 0);
            }
        }
        despawn_coop_entities(base, rvas, &gone, local_ped, title.local_veh, &[]);
        tracing::debug!("online: {} things of other players taken away", gone.len());
    }
}

/// Whether the engine waits for no vehicle it asked the title for.
fn no_vehicle_asked() -> bool {
    COOP_VEH_INFLIGHT_MAP.try_lock().is_ok_and(|asked| asked.is_empty())
}

/// This player's vehicle of the F4 menu, unless it is a copy of another's.
fn own_vehicle(title: &Title<'_>) -> Vec<Seen> {
    let entity = OWN_VEHICLE.load(Ordering::Acquire);
    if entity < 0x10000 || !title.live(ThingKind::Vehicle, entity) || crate::share::with(|s| s.theirs.has(entity)) {
        return Vec::new();
    }
    let mark = u64::from(title.number(entity));
    title.read(entity, ThingKind::Vehicle).map(|thing| Seen { entity, mark, thing }).into_iter().collect()
}

/// What the others said this step, as `crate::guard` left it.
fn take_shared(shared: Vec<crate::share::SharedCmd>) {
    for crate::share::SharedCmd { peer_id, msg } in shared {
        match msg {
            menyoo_mp_proto::ShareMsg::Things { kind, things } if crate::share::sees() => {
                crate::share::with(|s| s.theirs.hear(peer_id, kind, &things, Instant::now()));
            }
            menyoo_mp_proto::ShareMsg::Things { .. } => {}
            msg => crate::gifts::hear(peer_id, &msg),
        }
    }
}
