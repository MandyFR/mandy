// The people and animals of the F4 menu among what the players make appear: included into `hook.rs`, for
// `leonida_share.rs`. Written for Leonida.
//
// One is made through the session's queue of characters (`crate::creation`, one an update, after the players' own), and
// walks as the engine has the host's passers-by walk. Who died is not said any more, and goes at the others'.

/// This player's own people, as the application last told.
static OWN_PEOPLE: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// How many of them the others are told of: what `crate::guard` takes of one player.
const PEOPLE_MOST: usize = 20;
/// Set apart from the numbers of the host's passers-by in the engine's walking.
const PERSON_NUMBER: u32 = 0xC0B0_0000;
/// How far ahead of the last word of its maker one walks on, in seconds.
const WALKS_ON_S: f32 = 0.3;

/// The people this player made appear and that are still there, by their addresses: told on the title's thread.
pub fn leonida_own_people(people: &[usize]) {
    if let Ok(mut own) = OWN_PEOPLE.try_lock() {
        own.clear();
        own.extend(people.iter().map(|p| *p as u64));
    }
}

fn own_people(title: &Title<'_>) -> Vec<Seen> {
    let own = OWN_PEOPLE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let seen = |entity: u64| {
        let there = title.live(ThingKind::Person, entity) && !is_ped_dead_safe(title.base, title.rvas, entity);
        let thing = there.then(|| title.read(entity, ThingKind::Person)).flatten()?;
        Some(Seen { entity, mark: u64::from(title.number(entity)), thing })
    };
    own.into_iter().filter_map(seen).take(PEOPLE_MOST).collect()
}

/// Asks for a person, or gets the one made since.
fn make_person(title: &Title<'_>, uid: u32, thing: &Thing) -> Make {
    if !model_ready(title, &mut objects(), thing.model) {
        OBJECTS_ON.store(true, Ordering::Release);
        return Make::NotYet;
    }
    let order = crate::creation::Order {
        key: COPY_KEY | u64::from(uid),
        model: thing.model,
        place: thing.pos,
        heading: thing.turn[0],
        // (It is there because a player had it made: it does not wait for a place behind the street.)
        rank: if places_are_shared_out() { crate::creation::Rank::Pinned } else { crate::creation::Rank::Passerby },
    };
    match made_for(title.base, title.rvas, order) {
        crate::creation::Poll::Pending => Make::InLine,
        crate::creation::Poll::Ready { entity, .. } => {
            lockdown_coop_proxy_ped_ai(title.base, title.rvas, entity);
            Make::Made(entity)
        }
    }
}

/// Nobody wants the person asked for as `uid` any more: not made, or taken away if they were.
fn person_not_wanted(uid: u32) {
    crate::creation::cancel(COPY_KEY | u64::from(uid));
}

/// One walks on as its maker's does; `ago`: how long since they said so, in seconds.
fn walk_person(title: &Title<'_>, uid: u32, entity: u64, thing: &Thing, ago: f32) {
    let on = ago.min(WALKS_ON_S);
    let to = std::array::from_fn(|i| thing.pos[i] + thing.vel[i] * on);
    apply_coop_ped_clone_reset_flags(title.base, title.rvas, entity);
    let (heading, number) = (thing.turn[0], PERSON_NUMBER | uid & 0xFFFF);
    drive_world_sync_npc_locomotion(title.base, title.rvas, number, entity, to, heading, thing.vel, 0.0, title.dt_s);
}
