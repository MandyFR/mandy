// The objects of what the players make appear: included into `hook.rs`, for `leonida_share.rs`. Written for Leonida.
//
// The names of the title's objects are not known here, so the F4 menu makes another of the one in front of the player.
// An object is made as the engine makes a mission's: at once or some updates later, and without a word, so it is looked
// for where it was asked for. It is taken away when the session ends, this player's own ones too.

/// What the F4 menu asks of this player's objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ObjectAsk {
    /// Another of the closest one in front of the player.
    Copy = 1,
    /// The last one placed goes.
    TakeBack = 2,
    /// All of them go.
    Clear = 3,
}

/// How that went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectSaid {
    Placed,
    /// No object close enough in front of the player.
    Nothing,
    TooMany,
    /// The title did not make it.
    Not,
}

static OBJECT_ASKED: AtomicU8 = AtomicU8::new(0);
static OBJECT_SAID: Mutex<Option<ObjectSaid>> = Mutex::new(None);

/// Asks something of this player's objects: done at the title's next update of a session.
pub fn leonida_ask_object(what: ObjectAsk) {
    OBJECT_ASKED.store(what as u8, Ordering::Release);
}

/// How the last thing asked went, once.
pub fn leonida_object_said() -> Option<ObjectSaid> {
    OBJECT_SAID.try_lock().ok().and_then(|mut said| said.take())
}

/// An object the title was asked for and that is not there yet: for the copy with this number, or for this player (0).
struct ObjectMaking {
    uid: u32,
    model: u64,
    pos: [f32; 3],
    /// Those of its model that were there before.
    before: Vec<u64>,
    at: u64,
}

struct Objects {
    making: Vec<ObjectMaking>,
    /// The models asked of the title: the model, the title's token, and the last update it was wanted in.
    models: Vec<(u64, u32, u64)>,
    /// This player's own, the last placed last: the entity and the title's number of it.
    placed: Vec<(u64, u32)>,
    /// The one to place, and since when.
    next: Option<(Thing, u64)>,
}

static OBJECTS: Mutex<Objects> =
    Mutex::new(Objects { making: Vec::new(), models: Vec::new(), placed: Vec::new(), next: None });
/// Something of [`OBJECTS`] is still to be taken away or let go. Lock-free.
static OBJECTS_ON: AtomicBool = AtomicBool::new(false);

/// This player's own objects at most: what `crate::guard` takes of one player.
const PLACED_MOST: usize = 20;
/// In updates of the game: how long one may take to appear, one to be placed waits, and a model is kept after its use.
const MAKING_FOR: u64 = 900;
const NEXT_FOR: u64 = 300;
const MODEL_FOR: u64 = 300;
/// The models asked for at once.
const MODELS_MOST: usize = 8;

fn objects() -> std::sync::MutexGuard<'static, Objects> {
    OBJECTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the title has this model in memory; if not it is asked for, and kept until some updates after its last use.
fn model_ready(title: &Title<'_>, objects: &mut Objects, model: u64) -> bool {
    let (base, rvas) = (title.base, title.rvas);
    let id = resolve_model_id_any(base, rvas, model);
    if id & 0x3F_FFFF == 0x3F_FFFF || rvas.fn_is_model_loaded_by_id == 0 {
        return false;
    }
    // SAFETY: the title's own look at a model's state, by its number, as the engine calls it.
    let is_loaded: extern "system" fn(u32) -> u8 =
        unsafe { std::mem::transmute((base + rvas.fn_is_model_loaded_by_id) as usize) };
    let ready = is_loaded(id) != 0;
    if let Some(asked) = objects.models.iter_mut().find(|m| m.0 == model) {
        asked.2 = title.tick;
    } else if !ready && has_model_request_api(rvas) {
        if objects.models.len() >= MODELS_MOST {
            // The one not wanted for the longest makes room, if it has not been wanted just now.
            let Some(oldest) = (0..objects.models.len()).min_by_key(|i| objects.models[*i].2) else { return ready };
            if title.tick.saturating_sub(objects.models[oldest].2) < 2 {
                return ready;
            }
            let (_, mut token, _) = objects.models.swap_remove(oldest);
            release_str_request(base, rvas, &mut token);
        }
        let mut token = 0u32;
        let _ = request_model_nonblocking(base, rvas, &mut token, id);
        objects.models.push((model, token, title.tick));
    }
    ready
}

/// How far from where it was asked for a new object is looked for.
const NEW_WITHIN_M: f32 = 4.0;

/// The object asked for as `uid`, once it is there: one of its model that was not among those `before`. The title does not
/// say which it made; for what flies that is not enough (`thrown_made_at`).
fn new_object(title: &Title<'_>, uid: u32, pos: [f32; 3], model: u64, before: &[u64]) -> Option<u64> {
    let (base, rvas) = (title.base, title.rvas);
    let all = trainer::collect_objects_in_pool_by_hash(base, rvas, pos, NEW_WITHIN_M, model);
    let mut new = all.into_iter().filter(|e| !before.contains(e));
    if uid & THROWN_UID != 0 { thrown_made_at(base, rvas, pos, new) } else { new.next() }
}

/// Asks the title for an object, as the engine asks for a mission's.
fn make_object(title: &Title<'_>, objects: &mut Objects, uid: u32, thing: &Thing) -> Make {
    let (base, rvas) = (title.base, title.rvas);
    if rvas.fn_object_params_init == 0
        || rvas.fn_create_object_direct == 0
        || !model_ready(title, objects, thing.model)
    {
        return Make::NotYet;
    }
    let before = trainer::collect_objects_in_pool_by_hash(base, rvas, thing.pos, NEW_WITHIN_M, thing.model);
    let [heading, pitch, roll] = thing.turn;
    let (right, fwd, up) = build_basis_from_yaw_pitch_roll(heading, pitch, roll);
    // SAFETY: the title's own defaults and creation of an object, called on its main thread with the parameters filled
    // as the engine fills them for a mission's object.
    let made = unsafe {
        let init: extern "system" fn(*mut trainer::ObjectCreationParams, u64, u32) -> *mut u8 =
            std::mem::transmute((base + rvas.fn_object_params_init) as usize);
        let create: extern "system" fn(
            *mut trainer::ObjectCreationParams,
            *const TitleCallback,
            *const TitleCallback,
            *const TitleCallback,
            *const TitleCallback,
        ) -> i32 = std::mem::transmute((base + rvas.fn_create_object_direct) as usize);
        let mut params = trainer::ObjectCreationParams::default();
        let _ = init(&mut params, thing.model, 5);
        for (at, column) in [(0x00, right), (0x10, fwd), (0x20, up), (0x30, thing.pos)] {
            for (i, v) in column.iter().enumerate() {
                params.raw[at + i * 4..at + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        params.raw[0x40] = 2;
        params.raw[0x4c..0x50].copy_from_slice(&resolve_model_id_any(base, rvas, thing.model).to_le_bytes());
        params.raw[0x6c..0x70].fill(0);
        params.raw[0x91] |= 1;
        let none = TitleCallback::default();
        create(&mut params, &none, &none, &none, &none) != -1
    };
    if !made {
        return Make::NotYet;
    }
    if let Some(new) = new_object(title, uid, thing.pos, thing.model, &before) {
        return Make::Made(new);
    }
    objects.making.push(ObjectMaking { uid, model: thing.model, pos: thing.pos, before, at: title.tick });
    Make::Asked
}

fn destroy_object(title: &Title<'_>, entity: u64) {
    let _ = destroy_spooner_entity_by_kind_safe(title.base, title.rvas, entity, 0);
}

/// The object in front of the player to make another of, and where to put it: 2.5 m ahead, as high over the ground as
/// it is.
fn object_ahead(title: &Title<'_>) -> Option<Thing> {
    let (base, rvas) = (title.base, title.rvas);
    let (_, fwd, _, me) = trainer::read_entity_basis_and_pos(title.local_ped, rvas)?;
    let length = fwd[0].hypot(fwd[1]);
    if length < 0.01 {
        return None;
    }
    let ahead = |d: f32| [me[0] + fwd[0] / length * d, me[1] + fwd[1] / length * d, me[2]];
    let near = |pool, at, metres, most| trainer::find_nearby_entities_in_pool(base, rvas, pool, at, metres, &[], most);
    // What somebody holds or wears is an object too: not that.
    let people: Vec<[f32; 3]> =
        near(rvas.ped_pool, me, 10.0, 32).into_iter().filter_map(|p| Some(title.place(p.1)?.0)).collect();
    let apart = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
    let mut found: Vec<(f32, u64)> = near(rvas.object_pool, ahead(2.0), 5.0, 48);
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut thing = found.into_iter().find_map(|(_, entity)| {
        let thing = title.read(entity, ThingKind::Object)?;
        let free = people.iter().all(|p| apart(*p, thing.pos) > 1.2);
        let id = resolve_model_id_any(base, rvas, thing.model);
        (free && is_object_model(base, rvas, id)).then_some(thing)
    })?;
    let ground = |at: [f32; 3]| {
        let from = [at[0], at[1], at[2] + 1.0];
        worldprobe_raycast_with_flags(base, rvas, title.local_ped, from, [0.0, 0.0, -1.0], 6.0, 0x01)
            .map(|hit| hit.0[2])
    };
    let to = ahead(2.5);
    let z = match (ground(thing.pos), ground(to)) {
        (Some(under_it), Some(under)) => under + (thing.pos[2] - under_it).clamp(-0.5, 4.0),
        _ => thing.pos[2],
    };
    thing.pos = [to[0], to[1], z];
    thing.vel = [0.0; 3];
    Some(thing)
}

/// The objects' part of an update: what was asked for and is there now, what the F4 menu asks, and in no `session`
/// this player's own away and the models let go. `free`: the title may be asked for something now.
fn step_objects(title: &Title<'_>, session: bool, free: bool) {
    let asked = OBJECT_ASKED.swap(0, Ordering::AcqRel);
    if asked == 0 && !OBJECTS_ON.load(Ordering::Acquire) {
        return;
    }
    let mut guard = objects();
    let objects = &mut *guard;
    let (base, rvas, tick) = (title.base, title.rvas, title.tick);
    let say = |what| *OBJECT_SAID.lock().unwrap_or_else(|e| e.into_inner()) = Some(what);

    let mut arrived = Vec::new();
    objects.making.retain(|m| {
        if let Some(new) = new_object(title, m.uid, m.pos, m.model, &m.before) {
            arrived.push((m.uid, new));
            return false;
        }
        tick.saturating_sub(m.at) < MAKING_FOR
    });
    for (uid, entity) in arrived {
        let wanted = match uid {
            0 if session => {
                objects.placed.push((entity, title.number(entity)));
                say(ObjectSaid::Placed);
                true
            }
            0 => false,
            uid if uid & THROWN_UID != 0 => thrown_is_there(title, uid, entity),
            uid => crate::share::with(|s| s.theirs.made(uid, entity, title.number(entity))),
        };
        if !wanted {
            destroy_object(title, entity);
        }
    }

    objects.placed.retain(|&(e, id)| title.live(ThingKind::Object, e) && title.number(e) == id);
    match asked {
        1 if session && objects.placed.len() >= PLACED_MOST => say(ObjectSaid::TooMany),
        1 if session => match object_ahead(title) {
            Some(thing) => objects.next = Some((thing, tick)),
            None => say(ObjectSaid::Nothing),
        },
        2 => {
            if let Some((entity, _)) = objects.placed.pop() {
                destroy_object(title, entity);
            }
        }
        3 => objects.placed.drain(..).for_each(|(entity, _)| destroy_object(title, entity)),
        _ => {}
    }
    if !session {
        objects.next = None;
        // One an update: the title has the rest of the session to take away as well.
        if let Some((entity, _)) = objects.placed.pop() {
            destroy_object(title, entity);
        }
    }
    if free && let Some((thing, since)) = objects.next {
        let made = make_object(title, objects, 0, &thing);
        if let Make::Made(entity) = made {
            objects.placed.push((entity, title.number(entity)));
            say(ObjectSaid::Placed);
        }
        let late = tick.saturating_sub(since) > NEXT_FOR;
        if made != Make::NotYet || late {
            objects.next = None;
        }
        if made == Make::NotYet && late {
            say(ObjectSaid::Not);
        }
    }

    let over = !session && objects.making.is_empty();
    objects.models.retain_mut(|(_, token, used)| {
        let keep = !over && tick.saturating_sub(*used) < MODEL_FOR;
        if !keep {
            release_str_request(base, rvas, token);
        }
        keep
    });
    let none = objects.making.is_empty() && objects.models.is_empty() && objects.placed.is_empty();
    OBJECTS_ON.store(!none || objects.next.is_some(), Ordering::Release);
}

/// This player's own objects, as they stand now.
fn own_objects(title: &Title<'_>) -> Vec<Seen> {
    let placed = objects().placed.clone();
    let seen = |(entity, id): (u64, u32)| {
        Some(Seen { entity, mark: u64::from(id), thing: title.read(entity, ThingKind::Object)? })
    };
    placed.into_iter().filter_map(seen).collect()
}
