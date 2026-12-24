//! What the players make appear with the F4 menu, for the others to see. Written for Leonida.
//!
//! Each player says all they have of a kind, again and again (`menyoo_mp_proto::share`); here is what
//! this game makes of it. The pure part, tested without the game: [`Mine`], what this player says,
//! and [`Theirs`], the copies of what the others said. The title is behind [`World`]
//! (`leonida_share.rs`), and what another player may say at all is `crate::guard`'s.
//!
//! A copy is this game's own thing: it stands where its maker says until somebody uses it. A
//! vehicle at whose wheel sits a player is that player's, whoever made it: the engine moves it, as
//! any vehicle of a player, and here it is left alone. It goes when its maker takes it away, leaves
//! or is not heard of any more, but never from under somebody: then once they are out of it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use menyoo_mp_proto::{ShareMsg, THING_DRIVEN, THING_WRECKED, Thing, ThingKind};

/// What a packet of another player says, on its way to the title's update.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedCmd {
    pub peer_id: u32,
    pub msg: ShareMsg,
}

/// A list is said this often, and this often while one of it moves by itself.
const SAID_EVERY: Duration = Duration::from_secs(1);
const MOVING_EVERY: Duration = Duration::from_millis(100);
/// After the last one of a kind went, that there is none is said this many times.
const NONE_SAID: u8 = 4;
const NONE_EVERY: Duration = Duration::from_millis(300);
/// What moves faster than this, in metres a second, moves.
const MOVES: f32 = 0.3;

/// A maker not heard of for this long has nothing any more: longer than a silent player is kept (twenty seconds). After six
/// all that a friend had made was gone here, and made again one by one, each time their line was quiet for that long.
const SILENCE: Duration = Duration::from_secs(25);
/// A copy is made within this distance of this player, and goes past the other, in metres: nearer
/// than the title takes the ground away.
const NEAR_M: f32 = 120.0;
const FAR_M: f32 = 170.0;
/// How long the title may take to make one, how long until it is asked again, and for how long
/// after several failures.
const MAKE_WAIT: Duration = Duration::from_secs(8);
const AGAIN: Duration = Duration::from_secs(10);
const LATER: Duration = Duration::from_secs(60);
const TRIES: u8 = 4;
/// How long a model may take to load before the thing is put off for a while.
const MODEL_WAIT: Duration = Duration::from_secs(20);
/// The models waited for at once, and for how long one is before those not asked for yet: a model that never comes is not
/// to keep the others from theirs.
const MODELS_AT_ONCE: usize = 6;
const MODEL_TURN: Duration = Duration::from_secs(2);
/// How long one that somebody used stays where they left it: the maker's game hears of it later.
const LEFT_ALONE: Duration = Duration::from_secs(3);
/// How long a copy stays that its maker says is driven while nobody is in it here: its driver has
/// another one.
const DRIVEN_ELSEWHERE: Duration = Duration::from_secs(2);
/// How far off its place one may be, in metres and degrees, before it is put back; how often, and
/// how many times for the same place (something of this world is in the way then).
const OFF_M: f32 = 0.5;
const OFF_DEG: f32 = 8.0;
const PUT_EVERY: Duration = Duration::from_secs(1);
const PUTS: u8 = 6;

fn index(kind: ThingKind) -> usize {
    kind as usize - 1
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn moves(t: &Thing) -> bool {
    apart(t.vel, [0.0; 3]) > MOVES
}

// ---- This player's own ---------------------------------------------------------------------------

/// One of this player's things as the title has it now. `mark` tells it from another that had the
/// same address before it.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub(crate) entity: u64,
    pub(crate) mark: u64,
    pub(crate) thing: Thing,
}

#[derive(Default)]
struct List {
    all: Vec<Seen>,
    said: Option<Instant>,
    changed: bool,
    none: u8,
}

/// What this player made appear, and when each kind was last said.
#[derive(Default)]
pub(crate) struct Mine {
    last_id: u16,
    lists: [List; ThingKind::ALL.len()],
}

impl Mine {
    /// All of `kind` this player has now; the numbers in `seen` are given here.
    pub(crate) fn look(&mut self, kind: ThingKind, seen: Vec<Seen>) {
        let list = &mut self.lists[index(kind)];
        let before = std::mem::take(&mut list.all);
        let driven = |t: &Thing| t.flags & THING_DRIVEN;
        for mut s in seen {
            match before.iter().find(|b| (b.entity, b.mark) == (s.entity, s.mark)) {
                Some(b) => {
                    s.thing.id = b.thing.id;
                    list.changed |= driven(&s.thing) != driven(&b.thing);
                }
                None => {
                    self.last_id = self.last_id.wrapping_add(1).max(1);
                    s.thing.id = self.last_id;
                    list.changed = true;
                }
            }
            list.all.push(s);
        }
        list.changed |= list.all.len() < before.len();
        if list.all.is_empty() && !before.is_empty() {
            list.none = NONE_SAID;
        }
    }

    /// What is to be said to the others now.
    pub(crate) fn say(&mut self, now: Instant) -> Vec<ShareMsg> {
        let mut out = Vec::new();
        for (kind, list) in ThingKind::ALL.into_iter().zip(&mut self.lists) {
            let since = list.said.map(|at| now.saturating_duration_since(at));
            let every = if list.all.is_empty() {
                if list.none == 0 {
                    continue;
                }
                NONE_EVERY
            } else if list.all.iter().any(|s| moves(&s.thing) && s.thing.flags & THING_DRIVEN == 0) {
                MOVING_EVERY
            } else {
                SAID_EVERY
            };
            let every = if list.changed { every.min(MOVING_EVERY) } else { every };
            if since.is_some_and(|d| d < every) {
                continue;
            }
            if list.all.is_empty() {
                list.none -= 1;
            }
            (list.said, list.changed) = (Some(now), false);
            out.push(ShareMsg::Things { kind, things: list.all.iter().map(|s| s.thing).collect() });
        }
        out
    }

    /// The things of `kind` as last looked at.
    pub(crate) fn all(&self, kind: ThingKind) -> &[Seen] {
        &self.lists[index(kind)].all
    }

    pub(crate) fn owns(&self, entity: u64) -> bool {
        self.lists.iter().any(|l| l.all.iter().any(|s| s.entity == entity))
    }
}

// ---- The others' ---------------------------------------------------------------------------------

/// What asking the title for a copy came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Make {
    /// Its model is on its way, or the title has no room now: asked again at another update.
    NotYet,
    /// It has a place in the session's line of characters: nothing else is asked for before it.
    InLine,
    /// The title makes it: [`Theirs::made`] will be told.
    Asked,
    Made(u64),
}

/// The title, as the copies need it. Every entity given to it was live an instant ago.
pub(crate) trait World {
    /// Whether the title has this model and it is of this kind.
    fn knows(&self, kind: ThingKind, thing: &Thing) -> bool;
    fn live(&self, kind: ThingKind, entity: u64) -> bool;
    /// The title's own number of what is at this address: another entity there has another.
    fn number(&self, entity: u64) -> u32;
    /// Where it is and how it is turned (heading, pitch, roll in degrees).
    fn place(&self, entity: u64) -> Option<([f32; 3], [f32; 3])>;
    /// Somebody sits in it, or it is the vehicle of a player.
    fn used(&self, kind: ThingKind, entity: u64) -> bool;
    fn wrecked(&self, kind: ThingKind, entity: u64) -> bool;
    /// The vehicle `owner` left here, if it is one of this model near this place: the engine keeps
    /// what a player drove.
    fn left_by(&self, owner: u32, thing: &Thing) -> Option<u64>;
    /// Whether nothing stands where it is to be.
    fn room(&self, kind: ThingKind, thing: &Thing) -> bool;
    fn make(&mut self, uid: u32, kind: ThingKind, thing: &Thing) -> Make;
    /// What was asked for as `uid`, and may be in line still, is not wanted any more.
    fn not_wanted(&mut self, uid: u32);
    fn put(&mut self, kind: ThingKind, entity: u64, thing: &Thing);
    /// Somebody made to appear walks as their maker's does, who said so `ago` seconds ago; at each
    /// update.
    fn walk(&mut self, uid: u32, entity: u64, thing: &Thing, ago: f32);
    fn remove(&mut self, kind: ThingKind, entity: u64);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// To be made, not before `from`; `begun`: since when the title is asked for its model.
    Wanted { from: Instant, begun: Option<Instant> },
    Asked { at: Instant },
    There,
    /// The title has no such model of its kind.
    Refused,
}

/// A copy of what another player made, or what is known of it while there is none here.
#[derive(Debug)]
struct Held {
    owner: u32,
    kind: ThingKind,
    thing: Thing,
    heard: Instant,
    /// This game's own number for it, never used again in a run.
    uid: u32,
    stage: Stage,
    entity: u64,
    /// The title's number of it: while its world changes, another may get the same address.
    number: u32,
    /// Somebody asked for, who has a place in the session's line of characters.
    in_line: bool,
    tries: u8,
    /// When somebody was last seen in it, and since when it is driven elsewhere.
    used: Option<Instant>,
    elsewhere: Option<Instant>,
    /// The last time it was put back, and how many times for this place.
    put: Option<Instant>,
    puts: u8,
}

/// What the others made appear, as far as this game was told.
#[derive(Default)]
pub(crate) struct Theirs {
    all: Vec<Held>,
    /// Copies to take away once nobody uses them: their address and the title's number of them.
    going: Vec<(ThingKind, u64, u32)>,
    /// People asked for whom nobody wants any more ([`World::not_wanted`]).
    dropped: Vec<u32>,
    last_uid: u32,
}

impl Held {
    fn is_there(&mut self, entity: u64, number: u32) {
        (self.entity, self.number, self.stage, self.tries) = (entity, number, Stage::There, 0);
        self.in_line = false;
    }
}

/// Whether the copy with this address and number is still in the title's world: not another that got its address.
fn still_there(w: &impl World, kind: ThingKind, entity: u64, number: u32) -> bool {
    w.live(kind, entity) && w.number(entity) == number
}

impl Theirs {
    /// `owner` has these of `kind`, and no other.
    pub(crate) fn hear(&mut self, owner: u32, kind: ThingKind, things: &[Thing], now: Instant) {
        let last = |h: &Held| h.owner == owner && h.kind == kind;
        let is = |h: &Held| things.iter().any(|t| (t.id, t.model) == (h.thing.id, h.thing.model));
        self.let_go(|h| last(h) && !is(h));
        for t in things {
            if let Some(h) = self.all.iter_mut().find(|h| last(h) && h.thing.id == t.id) {
                if apart(h.thing.pos, t.pos) > 0.2 {
                    h.puts = 0;
                }
                (h.thing, h.heard) = (*t, now);
                continue;
            }
            self.last_uid = self.last_uid.wrapping_add(1).max(1);
            self.all.push(Held {
                owner,
                kind,
                thing: *t,
                heard: now,
                uid: self.last_uid,
                stage: Stage::Wanted { from: now, begun: None },
                entity: 0,
                number: 0,
                in_line: false,
                tries: 0,
                used: None,
                elsewhere: None,
                put: None,
                puts: 0,
            });
        }
    }

    /// Forgets those `which` says; their copies go.
    fn let_go(&mut self, which: impl Fn(&Held) -> bool) {
        let (going, dropped) = (&mut self.going, &mut self.dropped);
        self.all.retain(|h| {
            let goes = which(h);
            if goes && h.entity != 0 {
                going.push((h.kind, h.entity, h.number));
            }
            dropped.extend((goes && h.in_line).then_some(h.uid));
            !goes
        });
    }

    /// Only the players `there` have anything still, and only while they say so.
    pub(crate) fn keep(&mut self, there: &[u32], now: Instant) {
        self.let_go(|h| {
            !there.contains(&h.owner) || now.saturating_duration_since(h.heard) > SILENCE
        });
    }

    pub(crate) fn clear(&mut self) {
        self.let_go(|_| true);
    }

    /// The vehicles that are here, and whose each is.
    pub(crate) fn vehicles(&self) -> Vec<(u32, u64)> {
        let there = |h: &&Held| h.kind == ThingKind::Vehicle && h.stage == Stage::There;
        self.all.iter().filter(there).map(|h| (h.owner, h.entity)).collect()
    }

    /// The title made the copy asked for as `uid`, and gave it this number. False when nobody wants it any more.
    pub(crate) fn made(&mut self, uid: u32, entity: u64, number: u32) -> bool {
        let asked = |h: &&mut Held| h.uid == uid && matches!(h.stage, Stage::Asked { .. });
        let Some(h) = self.all.iter_mut().find(asked) else { return false };
        h.is_there(entity, number);
        true
    }

    /// The thing the title was asked for as `uid`, while it is wanted.
    pub(crate) fn asked(&self, uid: u32) -> Option<Thing> {
        self.all.iter().find(|h| h.uid == uid).map(|h| h.thing)
    }

    /// The engine takes these away itself: not here a second time.
    pub(crate) fn taken_away(&mut self, entities: &[u64], now: Instant) {
        self.going.retain(|g| !entities.contains(&g.1));
        for h in self.all.iter_mut().filter(|h| h.entity != 0 && entities.contains(&h.entity)) {
            h.entity = 0;
            h.stage = Stage::Wanted { from: now + LEFT_ALONE, begun: None };
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_empty() && self.going.is_empty() && self.dropped.is_empty()
    }

    /// The copies there are, by what they are.
    pub(crate) fn there(&self) -> impl Iterator<Item = (ThingKind, u64)> + '_ {
        self.all.iter().filter(|h| h.entity != 0).map(|h| (h.kind, h.entity))
    }

    /// The copy of this kind nearest to `me`, within so many metres: whose it is, and what they say of it.
    pub(crate) fn nearest(&self, kind: ThingKind, me: [f32; 3], metres: f32) -> Option<(u32, Thing)> {
        let near = |h: &&Held| h.kind == kind && h.entity != 0 && apart(h.thing.pos, me) <= metres;
        let nearest = self.all.iter().filter(near);
        nearest.min_by(|a, b| apart(a.thing.pos, me).total_cmp(&apart(b.thing.pos, me))).map(|h| (h.owner, h.thing))
    }

    pub(crate) fn has(&self, entity: u64) -> bool {
        self.there().any(|t| t.1 == entity) || self.going.iter().any(|g| g.1 == entity)
    }

    /// How many things were said, how many have a copy here and how many copies wait to go.
    pub(crate) fn counts(&self) -> [usize; 3] {
        [self.all.len(), self.there().count(), self.going.len()]
    }

    /// One update of the game, for the player at `me`: what is to go goes, what is off its place is
    /// put back, and at most one copy is asked of the title, if it `may_make` one now.
    pub(crate) fn step(&mut self, w: &mut impl World, me: [f32; 3], now: Instant, may_make: bool) {
        self.dropped.drain(..).for_each(|uid| w.not_wanted(uid));
        let mut one_gone = false;
        self.going.retain(|&(kind, entity, number)| {
            if !still_there(w, kind, entity, number) {
                return false;
            }
            if one_gone || w.used(kind, entity) {
                return true;
            }
            one_gone = true;
            w.remove(kind, entity);
            false
        });
        for h in self.all.iter_mut().filter(|h| h.entity != 0) {
            if let Some(from) = step_copy(h, w, me, now) {
                if still_there(w, h.kind, h.entity, h.number) {
                    self.going.push((h.kind, h.entity, h.number));
                }
                (h.entity, h.elsewhere, h.used) = (0, None, None);
                h.stage = Stage::Wanted { from, begun: None };
            }
        }
        self.make_one(w, me, now, may_make);
    }

    fn make_one(&mut self, w: &mut impl World, me: [f32; 3], now: Instant, may_make: bool) {
        let mut waiting = false;
        for h in &mut self.all {
            if let Stage::Asked { at } = h.stage {
                if now.saturating_duration_since(at) > MAKE_WAIT {
                    put_off(h, now);
                } else {
                    waiting = true;
                }
            }
        }
        // Those far away wait, and their place in line goes to another.
        for h in self.all.iter_mut().filter(|h| h.in_line && apart(h.thing.pos, me) > NEAR_M) {
            w.not_wanted(h.uid);
            h.in_line = false;
            h.stage = Stage::Wanted { from: now, begun: None };
        }
        // The nearest first, but for one whose model had its time ([`MODEL_TURN`]); somebody in line is looked for first.
        let long = |at: Instant| now.saturating_duration_since(at) > MODEL_TURN;
        let had_its_turn =
            |h: &Held| !h.in_line && matches!(h.stage, Stage::Wanted { begun: Some(at), .. } if long(at));
        let mut near: Vec<((bool, bool), f32, usize)> = self
            .all
            .iter()
            .enumerate()
            .filter(|(_, h)| matches!(h.stage, Stage::Wanted { from, .. } if now >= from))
            // One with somebody at the wheel is that player's vehicle, which the engine makes.
            .filter(|(_, h)| h.thing.flags & THING_DRIVEN == 0)
            .map(|(i, h)| ((!h.in_line, had_its_turn(h)), apart(h.thing.pos, me), i))
            .filter(|n| n.1 <= NEAR_M)
            .collect();
        near.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut on_their_way = 0;
        for (.., i) in near {
            let h = &mut self.all[i];
            if !w.knows(h.kind, &h.thing) {
                h.stage = Stage::Refused;
                continue;
            }
            if h.kind == ThingKind::Vehicle
                && let Some(entity) = w.left_by(h.owner, &h.thing)
            {
                let tries = h.tries;
                h.is_there(entity, w.number(entity));
                h.tries = tries;
                continue;
            }
            if waiting || !may_make || !w.room(h.kind, &h.thing) {
                continue;
            }
            let Stage::Wanted { from, begun } = h.stage else { continue };
            let made = w.make(h.uid, h.kind, &h.thing);
            match made {
                Make::NotYet | Make::InLine => {
                    let begun = begun.unwrap_or(now);
                    h.stage = Stage::Wanted { from, begun: Some(begun) };
                    h.in_line = made == Make::InLine;
                    if now.saturating_duration_since(begun) > MODEL_WAIT {
                        if h.in_line {
                            w.not_wanted(h.uid);
                        }
                        put_off(h, now);
                    }
                    if made == Make::InLine && !long(begun) {
                        return;
                    }
                }
                Make::Asked => h.stage = Stage::Asked { at: now },
                Make::Made(entity) => h.is_there(entity, w.number(entity)),
            }
            on_their_way += 1;
            if matches!(made, Make::Asked | Make::Made(_)) || on_their_way >= MODELS_AT_ONCE {
                return;
            }
        }
    }
}

fn put_off(h: &mut Held, now: Instant) {
    h.tries = h.tries.saturating_add(1);
    let wait = if h.tries < TRIES { AGAIN } else { LATER };
    h.stage = Stage::Wanted { from: now + wait, begun: None };
    h.in_line = false;
}

/// One copy at an update. `Some`: it is not to be there any more, and when it may be made again.
fn step_copy(h: &mut Held, w: &mut impl World, me: [f32; 3], now: Instant) -> Option<Instant> {
    if !still_there(w, h.kind, h.entity, h.number) {
        return Some(now + LEFT_ALONE);
    }
    if w.used(h.kind, h.entity) {
        (h.used, h.elsewhere) = (Some(now), None);
        return None;
    }
    if h.thing.flags & THING_DRIVEN != 0 {
        let since = *h.elsewhere.get_or_insert(now);
        return (now.saturating_duration_since(since) > DRIVEN_ELSEWHERE).then_some(now);
    }
    h.elsewhere = None;
    if apart(h.thing.pos, me) > FAR_M {
        return Some(now);
    }
    if h.kind == ThingKind::Person {
        w.walk(h.uid, h.entity, &h.thing, now.saturating_duration_since(h.heard).as_secs_f32());
        return None;
    }
    if h.used.is_some_and(|at| now.saturating_duration_since(at) < LEFT_ALONE) {
        return None;
    }
    if h.thing.flags & THING_WRECKED == 0 && w.wrecked(h.kind, h.entity) {
        return Some(now + AGAIN);
    }
    let (pos, turn) = w.place(h.entity)?;
    let off = apart(pos, h.thing.pos);
    let turned = (0..3).any(|i| {
        let d = (turn[i] - h.thing.turn[i]).rem_euclid(360.0);
        d.min(360.0 - d) > OFF_DEG
    });
    if off <= OFF_M && !turned {
        return None;
    }
    let every = if moves(&h.thing) { MOVING_EVERY } else { PUT_EVERY };
    if h.puts < PUTS && h.put.is_none_or(|at| now.saturating_duration_since(at) >= every) {
        h.put = Some(now);
        h.puts += u8::from(!moves(&h.thing));
        w.put(h.kind, h.entity, &h.thing);
    }
    None
}

// ---- The one of the process ---------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct Shares {
    pub(crate) mine: Mine,
    pub(crate) theirs: Theirs,
}

static SHARES: Mutex<Option<Shares>> = Mutex::new(None);
/// Something is held or waits to go, readable without the lock.
static BUSY: AtomicBool = AtomicBool::new(false);
/// Whether this player wants to see what the others make appear.
static SEE: AtomicBool = AtomicBool::new(true);

/// (Also after a test that failed within.)
#[cfg(debug_assertions)]
struct Released;

#[cfg(debug_assertions)]
impl Drop for Released {
    fn drop(&mut self) {
        HELD.set(false);
    }
}

#[cfg(debug_assertions)]
thread_local! {
    static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` on the shares, made at the first use of a run. Never from within `f`: it would wait for itself, for ever (a
/// test says so instead).
pub(crate) fn with<R>(f: impl FnOnce(&mut Shares) -> R) -> R {
    #[cfg(debug_assertions)]
    assert!(!HELD.get(), "the shares are asked for by who holds them");
    let mut guard: MutexGuard<'_, _> = SHARES.lock().unwrap_or_else(|e| e.into_inner());
    let shares = guard.get_or_insert_with(Shares::default);
    #[cfg(debug_assertions)]
    let _held = {
        HELD.set(true);
        Released
    };
    let out = f(shares);
    BUSY.store(!shares.theirs.is_empty(), Ordering::Release);
    out
}

/// Whether a copy is here or waits to go. Lock-free.
pub(crate) fn busy() -> bool {
    BUSY.load(Ordering::Acquire)
}

pub fn sees() -> bool {
    SEE.load(Ordering::Acquire)
}

/// Whether what the others make appear is shown here. Off, what there is goes at the next update.
pub fn set_sees(on: bool) {
    SEE.store(on, Ordering::Release);
}

/// The engine is about to take these away.
pub(crate) fn taken_away(entities: &[u64]) {
    if busy() {
        with(|s| s.theirs.taken_away(entities, Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const VEHICLE: ThingKind = ThingKind::Vehicle;
    const ME: [f32; 3] = [100.0, 100.0, 10.0];

    #[derive(Default)]
    struct Fake {
        entities: HashMap<u64, ([f32; 3], [f32; 3])>,
        /// The numbers of those that have another than their address's own.
        numbers: HashMap<u64, u32>,
        used: Vec<u64>,
        wrecked: Vec<u64>,
        left: Option<u64>,
        blocked: bool,
        model_loads: bool,
        /// Models from this number on never load.
        mute_from: Option<u64>,
        /// People stand in line.
        line: bool,
        asked: Vec<u32>,
        not_wanted: Vec<u32>,
        put: Vec<u64>,
        walked: Vec<u64>,
        removed: Vec<u64>,
    }

    impl World for Fake {
        fn knows(&self, _: ThingKind, thing: &Thing) -> bool {
            thing.model < 100
        }
        fn live(&self, _: ThingKind, entity: u64) -> bool {
            self.entities.contains_key(&entity)
        }
        fn number(&self, entity: u64) -> u32 {
            self.numbers.get(&entity).copied().unwrap_or(entity as u32)
        }
        fn place(&self, entity: u64) -> Option<([f32; 3], [f32; 3])> {
            self.entities.get(&entity).copied()
        }
        fn used(&self, _: ThingKind, entity: u64) -> bool {
            self.used.contains(&entity)
        }
        fn wrecked(&self, _: ThingKind, entity: u64) -> bool {
            self.wrecked.contains(&entity)
        }
        fn left_by(&self, _: u32, _: &Thing) -> Option<u64> {
            self.left
        }
        fn room(&self, _: ThingKind, _: &Thing) -> bool {
            !self.blocked
        }
        fn not_wanted(&mut self, uid: u32) {
            self.not_wanted.push(uid);
        }
        fn make(&mut self, uid: u32, _: ThingKind, thing: &Thing) -> Make {
            if self.model_loads || self.mute_from.is_some_and(|from| thing.model >= from) {
                return Make::NotYet;
            }
            if self.line {
                return Make::InLine;
            }
            self.asked.push(uid);
            Make::Asked
        }
        fn put(&mut self, _: ThingKind, entity: u64, t: &Thing) {
            self.put.push(entity);
            if !self.blocked {
                self.entities.insert(entity, (t.pos, t.turn));
            }
        }
        fn walk(&mut self, _: u32, entity: u64, _: &Thing, _: f32) {
            self.walked.push(entity);
        }
        fn remove(&mut self, _: ThingKind, entity: u64) {
            self.entities.remove(&entity);
            self.removed.push(entity);
        }
    }

    fn car(id: u16) -> Thing {
        Thing { id, model: 7, pos: [110.0, 100.0 + f32::from(id), 10.0], ..Thing::default() }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// The copies asked for stand where they are to be.
    fn finish(t: &mut Theirs, w: &mut Fake) {
        for uid in std::mem::take(&mut w.asked) {
            let h = t.all.iter().find(|h| h.uid == uid).expect("asked for");
            let entity = 0x1000 + u64::from(uid);
            w.entities.insert(entity, (h.thing.pos, h.thing.turn));
            assert!(t.made(uid, entity, w.number(entity)));
        }
    }

    #[test]
    fn a_list_is_said_when_it_changes_and_then_each_second_and_that_it_is_empty() {
        let (mut m, t) = (Mine::default(), Instant::now());
        assert!(m.say(t).is_empty(), "nothing yet, nothing said");
        let seen = |entity, mark| Seen { entity, mark, thing: Thing::default() };
        m.look(VEHICLE, vec![seen(8, 1)]);
        let said = |m: &mut Mine, at| match &m.say(at)[..] {
            [] => None,
            [ShareMsg::Things { kind: VEHICLE, things }] => Some(things.iter().map(|t| t.id).collect::<Vec<_>>()),
            other => panic!("{other:?}"),
        };
        assert_eq!(said(&mut m, t), Some(vec![1]));
        m.look(VEHICLE, vec![seen(8, 1)]);
        assert_eq!(said(&mut m, t + ms(900)), None);
        assert_eq!(said(&mut m, t + ms(1_000)), Some(vec![1]), "for one who came, or lost it");
        // Another at the same address is another one.
        m.look(VEHICLE, vec![seen(8, 2)]);
        assert_eq!(said(&mut m, t + ms(1_050)), None, "not at each update");
        assert_eq!(said(&mut m, t + ms(1_100)), Some(vec![2]));
        // Moving by itself, more often; with somebody at the wheel their own packets say it.
        let mut rolls = seen(8, 2);
        rolls.thing.vel = [2.0, 0.0, 0.0];
        m.look(VEHICLE, vec![rolls.clone()]);
        assert_eq!(said(&mut m, t + ms(1_200)), Some(vec![2]));
        rolls.thing.flags = THING_DRIVEN;
        m.look(VEHICLE, vec![rolls.clone()]);
        assert_eq!(said(&mut m, t + ms(1_300)), Some(vec![2]), "that somebody got in, at once");
        m.look(VEHICLE, vec![rolls]);
        assert_eq!(said(&mut m, t + ms(1_500)), None);
        m.look(VEHICLE, vec![]);
        let empties: Vec<_> = (0..20).filter_map(|i| said(&mut m, t + ms(1_600 + 300 * i))).collect();
        assert_eq!(empties, vec![Vec::<u16>::new(); usize::from(NONE_SAID)]);
    }

    #[test]
    fn a_copy_is_made_once_and_goes_with_its_maker() {
        let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
        t.hear(5, VEHICLE, &[car(1), car(2)], now);
        t.step(&mut w, ME, now, false);
        assert!(w.asked.is_empty(), "not at an update the title makes something else in");
        for _ in 0..5 {
            t.step(&mut w, ME, now, true);
        }
        assert_eq!(w.asked, [1], "one at a time, the nearest first");
        finish(&mut t, &mut w);
        t.step(&mut w, ME, now, true);
        assert_eq!(w.asked, [2]);
        finish(&mut t, &mut w);
        // Said again: the same ones.
        t.hear(5, VEHICLE, &[car(1), car(2)], now + ms(1_000));
        t.step(&mut w, ME, now + ms(1_000), true);
        assert!(w.asked.is_empty() && w.put.is_empty() && w.removed.is_empty());
        // Taken away by its maker; the other of the same maker, and another's, stay.
        t.hear(6, VEHICLE, &[car(1)], now + ms(1_000));
        t.hear(5, VEHICLE, &[car(2)], now + ms(1_000));
        t.step(&mut w, ME, now + ms(1_000), true);
        assert_eq!(w.removed, [0x1001]);
        finish(&mut t, &mut w);
        assert_eq!(t.counts(), [2, 2, 0]);
        // Player 5 left, player 6 is not heard of any more.
        t.keep(&[6], now + ms(2_000));
        t.step(&mut w, ME, now + ms(2_000), true);
        assert_eq!(w.removed, [0x1001, 0x1002]);
        t.keep(&[6], now + ms(1_000) + SILENCE + ms(1));
        t.step(&mut w, ME, now + ms(8_000), true);
        assert!(w.entities.is_empty() && t.is_empty());
        // One that arrives for a maker who left is nobody's.
        assert!(!t.made(3, 0x9999, 1));
    }

    #[test]
    fn what_a_player_made_stays_while_their_line_is_quiet_for_ten_seconds() {
        let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
        t.hear(5, VEHICLE, &[car(1)], now);
        t.step(&mut w, ME, now, true);
        finish(&mut t, &mut w);
        t.keep(&[5], now + ms(10_000));
        t.step(&mut w, ME, now + ms(10_000), true);
        assert!(w.removed.is_empty() && !t.is_empty());
        // They left: at once.
        t.keep(&[], now + ms(10_100));
        t.step(&mut w, ME, now + ms(10_100), true);
        assert_eq!(w.removed, [0x1001]);
    }

    #[test]
    fn one_somebody_uses_is_left_alone_and_never_taken_from_under_them() {
        let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
        t.hear(5, VEHICLE, &[car(1)], now);
        t.step(&mut w, ME, now, true);
        finish(&mut t, &mut w);
        // This player gets in and drives off: not put back, whatever its maker says.
        w.used = vec![0x1001];
        w.entities.insert(0x1001, ([400.0, 100.0, 10.0], [0.0; 3]));
        t.step(&mut w, ME, now, true);
        // Out of it again: not at once either, then where its maker's game has it.
        w.used.clear();
        t.step(&mut w, ME, now + ms(2_900), true);
        assert!(w.put.is_empty());
        t.step(&mut w, ME, now + ms(3_100), true);
        assert_eq!(w.put, [0x1001]);
        // Taken away by its maker while this player is in it: once they got out.
        w.used = vec![0x1001];
        t.hear(5, VEHICLE, &[], now + ms(4_000));
        t.step(&mut w, ME, now + ms(60_000), true);
        assert!(w.removed.is_empty() && !t.is_empty());
        w.used.clear();
        t.step(&mut w, ME, now + ms(60_100), true);
        assert!(w.removed == [0x1001] && t.is_empty());
    }

    #[test]
    fn a_person_walks_at_each_update_and_is_never_put_back() {
        let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
        t.hear(5, ThingKind::Person, &[car(1)], now);
        t.step(&mut w, ME, now, true);
        finish(&mut t, &mut w);
        w.entities.insert(0x1001, ([111.0, 101.0, 10.0], [90.0; 3]));
        (0..3).for_each(|_| t.step(&mut w, ME, now, true));
        assert!(w.walked == [0x1001; 3] && w.put.is_empty());
    }

    #[test]
    fn a_driven_one_is_its_drivers_and_the_one_they_left_is_taken_over() {
        let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
        let driven = Thing { flags: THING_DRIVEN, ..car(1) };
        t.hear(5, VEHICLE, &[driven], now);
        t.step(&mut w, ME, now, true);
        assert!(w.asked.is_empty(), "the engine has the driver's own");
        // The maker got out: the engine's is there.
        w.entities.insert(0x77, (car(1).pos, [0.0; 3]));
        w.left = Some(0x77);
        t.hear(5, VEHICLE, &[car(1)], now);
        t.step(&mut w, ME, now, true);
        assert!(w.asked.is_empty() && t.has(0x77));
        // Driven again, and nobody is in this one: the driver has another here.
        t.hear(5, VEHICLE, &[driven], now);
        t.step(&mut w, ME, now, true);
        t.step(&mut w, ME, now + ms(1_900), true);
        assert!(w.removed.is_empty());
        t.step(&mut w, ME, now + ms(2_100), true);
        t.step(&mut w, ME, now + ms(2_200), true);
        assert_eq!(w.removed, [0x77]);
        // What the engine takes away itself is not taken away twice.
        w.left = None;
        t.hear(5, VEHICLE, &[car(1)], now + ms(3_000));
        t.step(&mut w, ME, now + ms(3_000), true);
        finish(&mut t, &mut w);
        t.taken_away(&[0x1001], now + ms(3_000));
        t.hear(5, VEHICLE, &[], now + ms(3_000));
        t.step(&mut w, ME, now + ms(3_000), true);
        assert!(w.removed == [0x77] && t.is_empty());
    }

    #[test]
    fn far_ones_wait_and_blocked_or_unknown_ones_do_not_stop_the_others() {
        let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
        let far = Thing { pos: [100.0 + NEAR_M + 5.0, 100.0, 10.0], ..car(1) };
        let unknown = Thing { model: 1_000, ..car(2) };
        t.hear(5, VEHICLE, &[far, unknown, car(3)], now);
        t.step(&mut w, ME, now, true);
        assert_eq!(w.asked, [3], "a model the title has not is not asked for");
        finish(&mut t, &mut w);
        // Something stands there: waited for.
        w.blocked = true;
        t.step(&mut w, far.pos, now, true);
        assert!(w.asked.is_empty());
        w.blocked = false;
        t.step(&mut w, far.pos, now, true);
        assert_eq!(w.asked, [1]);
        finish(&mut t, &mut w);
        // Far away from here they go, one an update, and come back with this player.
        (0..3).for_each(|_| t.step(&mut w, [2_000.0; 3], now, true));
        assert_eq!(w.removed.len(), 2);
        t.step(&mut w, ME, now, true);
        assert_eq!(w.asked, [3]);
        // A model that is loading lets another have its turn.
        let mut t = Theirs::default();
        w = Fake { mute_from: Some(50), ..Fake::default() };
        t.hear(5, VEHICLE, &[Thing { model: 50, ..car(1) }, car(2)], now);
        t.step(&mut w, ME, now, true);
        assert_eq!(w.asked, [2]);
        // One the title never tells of is asked again later, not at each update.
        t.step(&mut w, ME, now + MAKE_WAIT + ms(10), true);
        t.step(&mut w, ME, now + MAKE_WAIT + ms(20), true);
        assert_eq!(w.asked, [2]);
        w.mute_from = None;
        t.step(&mut w, ME, now + MAKE_WAIT + ms(30), true);
        assert_eq!(w.asked, [2, 1]);
        w.asked.remove(0);
        finish(&mut t, &mut w);
        t.step(&mut w, ME, now + MAKE_WAIT + AGAIN + ms(30), true);
        assert_eq!(w.asked, [2]);
    }

    /// The title emptied and filled its tables behind a black picture: something of the player's own world has the
    /// address of a friend's.
    #[test]
    fn what_got_a_copys_address_is_not_moved_nor_taken_away() {
        for kind in ThingKind::ALL {
            let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
            t.hear(5, kind, &[car(1), car(2)], now);
            for _ in 0..2 {
                t.step(&mut w, ME, now, true);
                finish(&mut t, &mut w);
            }
            w.walked.clear();
            // One the friend still has, and one that was to go when nobody was looking.
            t.hear(5, kind, &[car(1)], now + ms(4_000));
            let other = ([103.0, 90.0, 10.0], [45.0; 3]);
            for entity in [0x1001, 0x1002] {
                w.entities.insert(entity, other);
                w.numbers.insert(entity, 77);
            }
            for i in 0..100 {
                t.step(&mut w, ME, now + ms(4_000 + 33 * i), false);
            }
            assert!(w.put.is_empty() && w.walked.is_empty() && w.removed.is_empty(), "{kind:?}: {:?}", w.removed);
            assert_eq!([w.entities[&0x1001], w.entities[&0x1002]], [other; 2]);
            // The friend's own is made again, elsewhere, and goes with them.
            t.hear(5, kind, &[car(1)], now + ms(8_000));
            t.step(&mut w, ME, now + ms(8_000), true);
            assert_eq!(w.asked, [1]);
            t.clear();
            t.step(&mut w, ME, now + ms(8_000), true);
            assert!(w.removed.is_empty() && t.is_empty());
        }
    }

    /// Things nearer than a friend's car whose models never come: it is there within half a minute all the same.
    #[test]
    fn models_that_never_come_do_not_keep_the_others_from_theirs() {
        for mute in [1u16, 2, 5, 20, 80] {
            let (mut t, start) = (Theirs::default(), Instant::now());
            let mut w = Fake { mute_from: Some(50), ..Fake::default() };
            let all: Vec<_> = (1..=mute).map(|id| Thing { model: 50 + u64::from(id % 40), pos: ME, ..car(id) }).collect();
            let after = (0..60_000).step_by(100).find(|at| {
                let now = start + ms(*at);
                t.hear(5, ThingKind::Object, &all, now);
                t.hear(6, VEHICLE, &[Thing { pos: [170.0, 100.0, 10.0], ..car(1) }], now);
                t.step(&mut w, ME, now, true);
                !w.asked.is_empty()
            });
            assert!(after.is_some_and(|at| at <= 30_000), "{mute} of them: {after:?} ms");
            // And those are left alone for a while in the end, not asked for at each update for ever.
            assert!(t.all.iter().filter(|h| h.owner == 5).all(|h| h.entity == 0));
        }
    }

    #[test]
    fn somebody_nobody_wants_any_more_leaves_the_line() {
        let (mut t, start) = (Theirs::default(), Instant::now());
        let mut w = Fake { line: true, ..Fake::default() };
        t.hear(5, ThingKind::Person, &[car(1), car(2)], start);
        t.step(&mut w, ME, start, true);
        t.hear(5, ThingKind::Person, &[], start + ms(100));
        assert!(!t.is_empty(), "there is a step to do still");
        t.step(&mut w, ME, start + ms(100), true);
        assert!(w.not_wanted == [1] && t.is_empty(), "the other one was not asked for");
        // This player goes away before it was made.
        t.hear(5, ThingKind::Person, &[car(1)], start + ms(200));
        t.step(&mut w, ME, start + ms(200), true);
        t.step(&mut w, [2_000.0; 3], start + ms(300), true);
        assert_eq!(w.not_wanted, [1, 3]);
    }

    #[test]
    fn one_off_its_place_is_put_back_but_not_for_ever() {
        let (mut t, mut w, now) = (Theirs::default(), Fake::default(), Instant::now());
        t.hear(5, VEHICLE, &[car(1)], now);
        t.step(&mut w, ME, now, true);
        finish(&mut t, &mut w);
        w.entities.insert(0x1001, ([111.0, 101.0, 10.0], [0.0; 3]));
        w.blocked = true;
        (0..200).for_each(|i| t.step(&mut w, ME, now + ms(200 * i), true));
        assert_eq!(w.put.len(), usize::from(PUTS), "something is in the way");
        t.hear(5, VEHICLE, &[Thing { pos: [115.0, 100.0, 10.0], ..car(1) }], now + ms(50_000));
        t.step(&mut w, ME, now + ms(50_000), true);
        assert_eq!(w.put.len(), usize::from(PUTS) + 1, "its maker moved it");
        // Blown up here and whole there: another one, later.
        w.wrecked = vec![0x1001];
        t.step(&mut w, ME, now + ms(52_000), true);
        t.step(&mut w, ME, now + ms(52_100), true);
        assert!(w.removed == [0x1001] && w.asked.is_empty());
        t.step(&mut w, ME, now + ms(52_000) + AGAIN, true);
        assert!(w.asked.is_empty(), "still something there");
        w.blocked = false;
        t.step(&mut w, ME, now + ms(52_000) + AGAIN, true);
        assert_eq!(w.asked, [1]);
    }
}
