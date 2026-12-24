//! One queue for every character the session makes in the title. Written for Leonida.
//!
//! The engine used to make a remote player's character, and each passer-by, on the spot, several in
//! the same update. The title ended the game about a tenth of a second after the second one (a
//! guest with two remote players, a guest with twelve passers-by; a lone character was fine). Now
//! the engine only asks here ([`poll`]); the title's update makes at most one character per update
//! ([`Queue::next`]), the players' before the passers-by, and the engine dresses it when it asks
//! again, an update later at the soonest.
//!
//! The queue holds no call into the title: it is the pure part ([`Queue`]), tested without the game.
//! Who makes the character is told by what drains it: the title's own asynchronous creation, from the
//! application (`leonida_hle::online::creation`), or, while the application does not drain, the
//! engine's direct creation at the end of its own step (`leonida_tick`).
//!
//! Time is counted in updates ([`Queue::begin_update`], once per update of the title).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// Updates a model may take to arrive, once the title was asked for it, before it is given up ([`Queue::model_wait`]), and
/// before it is asked again.
pub const MODEL_WAIT: u64 = 1500;
pub const MODEL_RETRY: u64 = 3600;
/// Updates the title may take to make what was asked of it.
pub const MAKE_WAIT: u64 = 1800;
/// Updates a character may wait for the engine to take it, and an order for the engine to ask again.
pub const KEEP: u64 = 600;
/// The same for who sits in a car, whose order is made anew at each update.
pub const RIDER_KEEP: u64 = 4;
/// And one that is made and that nobody asks for any more, whose car went meanwhile: they stand in the road where it was.
pub const RIDER_MADE_KEEP: u64 = 30;
/// A passer-by is asked for every six updates for as long as they are to be made.
const ASKED_LATELY: u64 = 12;
/// Updates a refused order is not taken again.
pub const REFUSED_PAUSE: u64 = 120;
/// How many updates apart the application's last drain may be for it to count as there.
const ASYNC_FRESH: u64 = 3;

/// Who an order is for: the players' characters are made before the passers-by, and of those whom a player has to do with
/// (`leonida_pinned.rs`) before the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    Player,
    Pinned,
    /// Who sits at a wheel: the car goes by empty until they come. Then who is on foot near the player, then who sits beside a
    /// driver, and then all others.
    Rider,
    Near,
    Passenger,
    Passerby,
}

/// Which of those who wait are asked of the title now, by their rank. It has so many places for people (`leonida_places.rs`):
/// whom there is none for waits here, and nobody else behind them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub rider: bool,
    pub near: bool,
    pub passenger: bool,
    pub passerby: bool,
    /// A passer-by nobody asked for lately has gone far off meanwhile, and is not made.
    pub lately: bool,
}

impl Room {
    /// Everybody, in their order.
    pub const ALL: Self = Self { rider: true, near: true, passenger: true, passerby: true, lately: false };
}

impl Default for Room {
    fn default() -> Self {
        Self::ALL
    }
}

/// A character to make: `key` is the engine's spawn key (a remote player's, or a passer-by's), `model` the
/// model's hash, the heading in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Order {
    pub key: u64,
    pub model: u64,
    pub place: [f32; 3],
    pub heading: f32,
    pub rank: Rank,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Poll {
    /// Not there yet: asked again later.
    Pending,
    /// Made, in an update before this one, and in the world. `direct`: by the engine's direct creation, else by the
    /// title's own asynchronous creation.
    Ready { entity: u64, direct: bool },
}

/// Whether the one that was made is the one to hand over: the engine looks at it at the moment it is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Here,
    /// The title is still at it: asked again later.
    NotYet,
    /// It is not there any more, or another is at its address by now: one is made anew, and that one is let be.
    Gone,
}

/// What waiting for a model comes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModelWait {
    Keep,
    /// The wait ran out, this once: said, the model's pin to let go.
    GiveUp,
    /// Given up earlier, not to be asked again for now.
    Given,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Queued,
    /// Taken by the drain; `id` is the asking's, once the title gave it.
    Asked { id: Option<i32> },
    Made { entity: u64, direct: bool },
}

#[derive(Clone, Debug)]
struct Entry {
    order: Order,
    stage: Stage,
    /// The update the entry took its stage.
    since: u64,
    /// The update the engine last asked about it.
    last: u64,
    seq: u64,
    /// The player went while the title was making it: removed when it arrives, unless they are back.
    cancelled: bool,
}

#[derive(Clone, Copy, Debug)]
struct Wait {
    key: u64,
    model: u64,
    /// When it was given up.
    since: u64,
    last: u64,
    /// How many updates the title has been asked for it.
    waited: u64,
    given_up: bool,
}

#[derive(Debug, Default)]
pub struct Queue {
    now: u64,
    seq: u64,
    entries: Vec<Entry>,
    waits: Vec<Wait>,
    /// Askings the title was given up on here, and when: what arrives for them is removed.
    orphans: Vec<(i32, u64)>,
    /// Refused orders: (key, update they may come back).
    paused: Vec<(u64, u64)>,
    /// Characters to take away.
    removals: Vec<u64>,
    asked_at: Option<u64>,
    async_at: Option<u64>,
    room: Room,
}

impl Queue {
    pub const fn new() -> Queue {
        Queue {
            now: 0,
            seq: 0,
            entries: Vec::new(),
            waits: Vec::new(),
            orphans: Vec::new(),
            paused: Vec::new(),
            removals: Vec::new(),
            asked_at: None,
            async_at: None,
            room: Room::ALL,
        }
    }

    /// Whether there is room for that one now.
    fn may_come(&self, e: &Entry) -> bool {
        match e.order.rank {
            Rank::Player | Rank::Pinned => true,
            Rank::Rider => self.room.rider,
            Rank::Near => self.room.near && self.was_asked_lately(e),
            Rank::Passenger => self.room.passenger,
            Rank::Passerby => self.room.passerby && self.was_asked_lately(e),
        }
    }

    fn was_asked_lately(&self, e: &Entry) -> bool {
        !self.room.lately || self.now - e.last <= ASKED_LATELY
    }

    /// One update of the title has begun: what waited too long goes.
    pub fn begin_update(&mut self) {
        self.now += 1;
        let now = self.now;
        let mut lost = Vec::new();
        let mut gone = Vec::new();
        self.entries.retain(|e| {
            let keep = match e.stage {
                // (A car that is not there any more has nobody asking for who sits in it.)
                Stage::Queued if matches!(e.order.rank, Rank::Rider | Rank::Passenger) => now - e.last <= RIDER_KEEP,
                Stage::Queued => now - e.last <= KEEP,
                Stage::Asked { id } => {
                    let late = now - e.since >= MAKE_WAIT;
                    if late && let Some(id) = id {
                        lost.push(id);
                    }
                    !late
                }
                Stage::Made { entity, .. } => {
                    let unasked = now - e.last.max(e.since);
                    let rides = matches!(e.order.rank, Rank::Rider | Rank::Passenger);
                    let late = now - e.since > KEEP || rides && unasked > RIDER_MADE_KEEP;
                    if late {
                        gone.push(entity);
                    }
                    !late
                }
            };
            if !keep {
                tracing::debug!(key = e.order.key, "online: a character was given up: nobody came for it");
            }
            keep
        });
        self.orphans.extend(lost.into_iter().map(|id| (id, now)));
        self.removals.extend(gone);
        self.orphans.retain(|(_, at)| now - at < MAKE_WAIT * 4);
        self.paused.retain(|(_, until)| *until > now);
        self.waits.retain(|w| now - w.last <= KEEP);
    }

    /// The engine wants the character of `order.key`. Asked every time it looks for one: the same key is one
    /// entry, whatever the number of asks.
    pub fn poll(&mut self, order: Order) -> Poll {
        self.poll_when(order, |_| Fit::Here)
    }

    /// The same, `fit` being asked of the one that was made before it is handed over. (It may have been made some updates
    /// ago, and the title uses an address again.)
    pub fn poll_when(&mut self, order: Order, fit: impl FnOnce(u64) -> Fit) -> Poll {
        let now = self.now;
        let Some(i) = self.entries.iter().position(|e| e.order.key == order.key) else {
            if self.paused.iter().all(|(k, _)| *k != order.key) {
                self.seq += 1;
                self.entries.push(Entry {
                    order,
                    stage: Stage::Queued,
                    since: now,
                    last: now,
                    seq: self.seq,
                    cancelled: false,
                });
            }
            return Poll::Pending;
        };
        let e = &mut self.entries[i];
        e.last = now;
        // The player is back: what the title is making is theirs again.
        e.cancelled = false;
        match e.stage {
            Stage::Queued => {
                e.order = order;
                Poll::Pending
            }
            Stage::Asked { .. } => Poll::Pending,
            Stage::Made { entity, direct } if e.order.model == order.model => match fit(entity) {
                Fit::Here => {
                    self.entries.remove(i);
                    Poll::Ready { entity, direct }
                }
                Fit::NotYet => Poll::Pending,
                Fit::Gone => {
                    (e.order, e.stage, e.since) = (order, Stage::Queued, now);
                    Poll::Pending
                }
            },
            // Made for another model than the one wanted now: not that one.
            Stage::Made { entity, .. } => {
                self.removals.push(entity);
                e.order = order;
                e.stage = Stage::Queued;
                e.since = now;
                Poll::Pending
            }
        }
    }

    /// The one of `key`, if it waits to be made, is somebody who sits in a car, at its wheel or not.
    pub fn before_the_passersby(&mut self, key: u64, at_the_wheel: bool) {
        let rank = if at_the_wheel { Rank::Rider } else { Rank::Passenger };
        self.entries.iter_mut().filter(|e| e.order.key == key).for_each(|e| e.order.rank = rank);
    }

    /// The passer-by of `key`, if they wait to be made, come as one of `rank`: somebody of a mission's as whom a player has to do
    /// with, or who is near.
    pub fn comes_as(&mut self, key: u64, rank: Rank) {
        let passers_by = self.entries.iter_mut().filter(|e| e.order.key == key && e.order.rank == Rank::Passerby);
        passers_by.for_each(|e| e.order.rank = rank);
    }

    /// The player is gone (or the passer-by): what they waited for is not made, or removed.
    pub fn cancel(&mut self, key: u64) {
        self.waits.retain(|w| w.key != key);
        let Some(i) = self.entries.iter().position(|e| e.order.key == key) else { return };
        match self.entries[i].stage {
            Stage::Queued => {
                self.entries.remove(i);
            }
            Stage::Asked { .. } => self.entries[i].cancelled = true,
            Stage::Made { entity, .. } => {
                self.removals.push(entity);
                self.entries.remove(i);
            }
        }
    }

    /// The next character to make, if the title has not been asked for one in this update already: the
    /// players' first, then the oldest. `min_age`: updates an order must have waited. `ready`: whether its model is
    /// there.
    pub fn next(&mut self, min_age: u64, ready: impl Fn(&Order) -> bool) -> Option<Order> {
        if self.asked_at == Some(self.now) {
            return None;
        }
        let now = self.now;
        let i = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.stage == Stage::Queued && now - e.since >= min_age && self.may_come(e) && ready(&e.order))
            .min_by_key(|(_, e)| (e.order.rank, e.seq))
            .map(|(i, _)| i)?;
        let e = &mut self.entries[i];
        e.stage = Stage::Asked { id: None };
        e.since = now;
        self.asked_at = Some(now);
        Some(e.order)
    }

    /// The title took the asking for `key`, with this id.
    pub fn asked(&mut self, key: u64, id: i32) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.order.key == key && matches!(e.stage, Stage::Asked { .. })) {
            e.stage = Stage::Asked { id: Some(id) };
        }
    }

    /// `key` could not be asked for now (the title's queue is full): back in line, for the next update.
    pub fn requeue(&mut self, key: u64) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.order.key == key && matches!(e.stage, Stage::Asked { id: None })) {
            e.stage = Stage::Queued;
        }
    }

    /// `key` was refused: left alone for a while.
    pub fn refuse(&mut self, key: u64) {
        self.entries.retain(|e| e.order.key != key);
        self.paused.push((key, self.now + REFUSED_PAUSE));
    }

    /// The title made what it was asked for as `id`. Whether it is kept for the engine; if not, it goes.
    pub fn made(&mut self, id: i32, entity: u64) -> bool {
        let found = self.entries.iter().position(|e| e.stage == Stage::Asked { id: Some(id) });
        self.orphans.retain(|(o, _)| *o != id);
        let Some(i) = found else {
            self.removals.push(entity);
            return false;
        };
        if self.entries[i].cancelled {
            self.entries.remove(i);
            self.removals.push(entity);
            return false;
        }
        let e = &mut self.entries[i];
        e.stage = Stage::Made { entity, direct: false };
        e.since = self.now;
        true
    }

    /// The engine made the character of `key` itself.
    pub fn made_direct(&mut self, key: u64, entity: u64) {
        let Some(i) = self.entries.iter().position(|e| e.order.key == key && matches!(e.stage, Stage::Asked { .. })) else {
            self.removals.push(entity);
            return;
        };
        if self.entries[i].cancelled {
            self.entries.remove(i);
            self.removals.push(entity);
            return;
        }
        self.entries[i].stage = Stage::Made { entity, direct: true };
        self.entries[i].since = self.now;
    }

    /// The title gave up what it was asked as `id`.
    pub fn ended(&mut self, id: i32) {
        self.orphans.retain(|(o, _)| *o != id);
        self.entries.retain(|e| e.stage != Stage::Asked { id: Some(id) });
    }

    /// The session closed: nothing more is made; what was made goes, what the title is making goes when it arrives.
    /// The keys whose models are to be let go.
    pub fn clear(&mut self) -> Vec<u64> {
        let now = self.now;
        let mut keys: Vec<u64> = self.waits.iter().map(|w| w.key).collect();
        for e in self.entries.drain(..) {
            keys.push(e.order.key);
            match e.stage {
                Stage::Made { entity, .. } => self.removals.push(entity),
                Stage::Asked { id: Some(id) } => self.orphans.push((id, now)),
                _ => {}
            }
        }
        self.waits.clear();
        self.paused.clear();
        self.room = Room::ALL;
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// Whether the model wanted for `key` is worth waiting for still. Called each time it is asked for and has not
    /// arrived. `asked`: the title has been asked for it. Only so many are asked for at a time, and with a street of two
    /// hundred people the last ones stood in line for longer than a model may take: that is not counted.
    pub fn model_wait(&mut self, key: u64, model: u64, asked: bool) -> ModelWait {
        let now = self.now;
        let anew = Wait { key, model, since: now, last: now, waited: 0, given_up: false };
        let Some(w) = self.waits.iter_mut().find(|w| w.key == key) else {
            self.waits.push(anew);
            return ModelWait::Keep;
        };
        let passed = now - std::mem::replace(&mut w.last, now);
        if w.model != model {
            *w = anew;
            return ModelWait::Keep;
        }
        if w.given_up {
            if now - w.since >= MODEL_RETRY {
                *w = anew;
                return ModelWait::Keep;
            }
            return ModelWait::Given;
        }
        if asked {
            w.waited += passed;
        }
        if w.waited >= MODEL_WAIT {
            w.given_up = true;
            w.since = now;
            return ModelWait::GiveUp;
        }
        ModelWait::Keep
    }

    /// The model of `key` arrived.
    pub fn model_ready(&mut self, key: u64) {
        self.waits.retain(|w| w.key != key);
    }

    /// The characters to take away, once.
    pub fn drain_removals(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.removals)
    }

    /// Whether the title's update has anything of the queue's to do.
    pub fn busy(&self) -> bool {
        !self.entries.is_empty() || !self.orphans.is_empty() || !self.removals.is_empty()
    }

    /// Whether the queue holds anything at all (the clock only runs then).
    pub fn live(&self) -> bool {
        self.busy() || !self.waits.is_empty() || !self.paused.is_empty()
    }

    /// Whether an order waits for the title to be asked (not one already asked).
    pub fn queued(&self) -> bool {
        self.entries.iter().any(|e| e.stage == Stage::Queued && self.may_come(e))
    }

    /// The application's drain looked here in this update.
    pub fn async_seen(&mut self) {
        self.async_at = Some(self.now);
    }

    #[cfg(test)]
    fn forget_the_drain(&mut self) {
        self.async_at = None;
    }

    /// Whether the application's drain was here a moment ago.
    pub fn async_there(&self) -> bool {
        self.async_at.is_some_and(|at| self.now - at <= ASYNC_FRESH)
    }

    /// How many are waiting, being made or made and not taken.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// How many characters the title is asked for in one update, all origins together (the session's and the NPC
/// menu's): one. The frame of the last asking; frames count from 1.
#[derive(Debug, Default)]
pub struct Budget(AtomicU64);

impl Budget {
    pub const fn new() -> Budget {
        Budget(AtomicU64::new(0))
    }

    /// Whether nothing was asked for in `frame` yet.
    pub fn free(&self, frame: u64) -> bool {
        self.0.load(Ordering::Acquire) != frame
    }

    /// A character was asked for in `frame`.
    pub fn claim(&self, frame: u64) {
        self.0.store(frame, Ordering::Release);
    }
}

/// The creation of the title's update, shared by the session and the NPC page.
pub static BUDGET: Budget = Budget::new();

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
/// What the queue holds, readable without its lock: a session-less game takes no lock at all.
static BUSY: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicBool = AtomicBool::new(false);
static QUEUED: AtomicBool = AtomicBool::new(false);

fn sync(q: &Queue) {
    BUSY.store(q.busy(), Ordering::Release);
    LIVE.store(q.live(), Ordering::Release);
    QUEUED.store(q.queued(), Ordering::Release);
}

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Hands what is to go to the engine's own removal of its characters (at its next step).
fn flush(q: &mut Queue) {
    sync(q);
    let gone = q.drain_removals();
    if !gone.is_empty() {
        crate::coop::queue_pending_despawns(gone);
    }
    sync(q);
}

pub fn begin_update() {
    // Nothing held: no lock, and the clock waits.
    if !LIVE.load(Ordering::Acquire) {
        return;
    }
    let mut q = queue();
    q.begin_update();
    flush(&mut q);
}

pub fn poll(order: Order) -> Poll {
    poll_when(order, |_| Fit::Here)
}

pub fn poll_when(order: Order, fit: impl FnOnce(u64) -> Fit) -> Poll {
    let mut q = queue();
    let out = q.poll_when(order, fit);
    flush(&mut q);
    out
}

/// The application's drain was never there, for the next test.
#[cfg(test)]
pub fn nobody_drains() {
    queue().forget_the_drain();
}

pub fn before_the_passersby(key: u64, at_the_wheel: bool) {
    queue().before_the_passersby(key, at_the_wheel);
}

/// For whom there is room from now on. (Found out before: it is not asked with the queue in hand.)
pub fn room_is(room: Room) {
    let mut q = queue();
    q.room = room;
    sync(&q);
}

pub fn comes_as(key: u64, rank: Rank) {
    queue().comes_as(key, rank);
}

pub fn cancel(key: u64) {
    let mut q = queue();
    q.cancel(key);
    flush(&mut q);
}

pub fn model_wait(key: u64, model: u64, asked: bool) -> ModelWait {
    let mut q = queue();
    let out = q.model_wait(key, model, asked);
    sync(&q);
    out
}

pub fn model_ready(key: u64) {
    if !LIVE.load(Ordering::Acquire) {
        return;
    }
    let mut q = queue();
    q.model_ready(key);
    sync(&q);
}

/// Lock-free.
pub fn busy() -> bool {
    BUSY.load(Ordering::Acquire)
}

/// How many the title was asked for and has not made yet.
pub fn on_their_way() -> usize {
    if !BUSY.load(Ordering::Acquire) {
        return 0;
    }
    queue().entries.iter().filter(|e| matches!(e.stage, Stage::Asked { .. })).count()
}

/// Whom the title is making, or has made and nobody has taken yet: in order.
pub fn coming() -> Vec<u64> {
    if !BUSY.load(Ordering::Acquire) {
        return Vec::new();
    }
    let mut keys: Vec<u64> = queue().entries.iter().filter(|e| e.stage != Stage::Queued).map(|e| e.order.key).collect();
    keys.sort_unstable();
    keys
}

/// How many drivers and how many passengers the title is making, or has made and nobody has taken yet.
pub fn riders_coming() -> (usize, usize) {
    if !BUSY.load(Ordering::Acquire) {
        return (0, 0);
    }
    let q = queue();
    let of = |rank: Rank| q.entries.iter().filter(|e| e.stage != Stage::Queued && e.order.rank == rank).count();
    (of(Rank::Rider), of(Rank::Passenger))
}

/// Whether an order waits to be made that the title can be asked for now. Lock-free.
pub fn queued() -> bool {
    QUEUED.load(Ordering::Acquire)
}

/// The next to make, for the application's drain (which is then known to be there).
pub fn next_async(ready: impl Fn(&Order) -> bool) -> Option<Order> {
    let mut q = queue();
    q.async_seen();
    let out = q.next(0, ready);
    sync(&q);
    out
}

/// The next to make, for the engine's own direct creation: only when the application's drain is not there, and
/// only what has waited an update (the drain had its look at it).
pub fn next_direct(ready: impl Fn(&Order) -> bool) -> Option<Order> {
    let mut q = queue();
    if q.async_there() {
        return None;
    }
    let out = q.next(1, ready);
    sync(&q);
    out
}

pub fn asked(key: u64, id: i32) {
    let mut q = queue();
    q.asked(key, id);
    sync(&q);
}

pub fn requeue(key: u64) {
    let mut q = queue();
    q.requeue(key);
    sync(&q);
}

pub fn refuse(key: u64) {
    let mut q = queue();
    q.refuse(key);
    sync(&q);
}

pub fn made(id: i32, entity: u64) {
    crate::hook::leonida_note_made(entity);
    let mut q = queue();
    q.made(id, entity);
    flush(&mut q);
}

pub fn made_direct(key: u64, entity: u64) {
    crate::hook::leonida_note_made(entity);
    let mut q = queue();
    q.made_direct(key, entity);
    flush(&mut q);
}

pub fn ended(id: i32) {
    if !LIVE.load(Ordering::Acquire) {
        return;
    }
    let mut q = queue();
    q.ended(id);
    sync(&q);
}

/// The session closed: the models to let go (by key) are let go by the caller; what was made is returned
/// to be taken away.
pub fn clear() -> (Vec<u64>, Vec<u64>) {
    let mut q = queue();
    let keys = q.clear();
    let gone = q.drain_removals();
    sync(&q);
    (keys, gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYER: u64 = 7;
    const PLAYER2: u64 = 8;
    const WS: u64 = (1 << 63) | 5;
    const WS2: u64 = (1 << 63) | 6;
    const MODEL: u64 = 0xAAAA;

    fn order(key: u64) -> Order {
        let rank = if key & (1 << 63) != 0 { Rank::Passerby } else { Rank::Player };
        Order { key, model: MODEL, place: [1.0, 2.0, 3.0], heading: 90.0, rank }
    }

    fn all(_: &Order) -> bool {
        true
    }

    /// A queue in which each key is asked for and the first update has begun.
    fn queue_of(keys: &[u64]) -> Queue {
        let mut q = Queue::new();
        q.begin_update();
        for k in keys {
            assert_eq!(q.poll(order(*k)), Poll::Pending);
        }
        q
    }

    #[test]
    fn one_creation_at_most_per_update() {
        let mut q = queue_of(&[PLAYER, PLAYER2, WS, WS2]);
        let mut made = Vec::new();
        for _ in 0..4 {
            q.begin_update();
            // Asked twice in the same update: the second finds nothing.
            let first = q.next(0, all);
            assert!(first.is_some());
            assert!(q.next(0, all).is_none(), "a second creation in the same update");
            made.push(first.unwrap().key);
        }
        assert_eq!(made.len(), 4);
        q.begin_update();
        assert!(q.next(0, all).is_none(), "nothing is left to ask for");
    }

    #[test]
    fn the_title_is_asked_once_per_update_whoever_asks() {
        let b = Budget::new();
        // The NPC page asks first in update 5: the session waits for update 6.
        assert!(b.free(5));
        b.claim(5);
        assert!(!b.free(5), "a second asking in the same update");
        assert!(b.free(6));
        b.claim(6);
        assert!(!b.free(6));
    }

    #[test]
    fn an_empty_queue_holds_nothing() {
        let mut q = Queue::new();
        assert!(!q.live() && !q.busy() && !q.queued());
        q.begin_update();
        q.poll(order(PLAYER));
        assert!(q.live() && q.busy() && q.queued());
        q.cancel(PLAYER);
        assert!(!q.live());
    }

    #[test]
    fn the_players_come_before_the_passers_by() {
        // The passers-by asked first.
        let mut q = queue_of(&[WS, WS2, PLAYER, PLAYER2]);
        let mut order_made = Vec::new();
        for _ in 0..4 {
            q.begin_update();
            order_made.push(q.next(0, all).unwrap().key);
        }
        assert_eq!(order_made, vec![PLAYER, PLAYER2, WS, WS2]);
    }

    /// Somebody who waits in line turns out to be the one a player strikes: made next, after the players.
    #[test]
    fn whom_a_player_has_to_do_with_comes_before_the_other_passers_by() {
        let mut q = queue_of(&[WS, WS2, PLAYER]);
        q.begin_update();
        q.poll(Order { rank: Rank::Pinned, ..order(WS2) });
        let mut order_made = Vec::new();
        for _ in 0..3 {
            q.begin_update();
            order_made.push(q.next(0, all).unwrap().key);
        }
        assert_eq!(order_made, vec![PLAYER, WS2, WS]);
    }

    #[test]
    fn the_same_key_is_one_entry() {
        let mut q = queue_of(&[PLAYER]);
        for _ in 0..5 {
            q.begin_update();
            q.poll(order(PLAYER));
        }
        assert_eq!(q.len(), 1);
        q.begin_update();
        assert!(q.next(0, all).is_some());
        q.begin_update();
        assert!(q.next(0, all).is_none(), "asked once, not once more");
    }

    #[test]
    fn what_is_made_is_given_once_in_a_later_update() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 11);
        assert!(q.made(11, 0x5000));
        assert_eq!(q.poll(order(PLAYER)), Poll::Ready { entity: 0x5000, direct: false });
        // Given: asking again begins a new one.
        assert_eq!(q.poll(order(PLAYER)), Poll::Pending);
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn a_player_who_leaves_while_waiting_is_not_made() {
        let mut q = queue_of(&[PLAYER, PLAYER2]);
        q.cancel(PLAYER);
        q.begin_update();
        assert_eq!(q.next(0, all).unwrap().key, PLAYER2);
        q.begin_update();
        assert!(q.next(0, all).is_none());
        assert!(q.drain_removals().is_empty());
    }

    #[test]
    fn a_player_who_leaves_while_the_title_makes_theirs_has_it_removed() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 3);
        q.cancel(PLAYER);
        assert!(q.drain_removals().is_empty(), "nothing exists yet");
        assert!(!q.made(3, 0x6000), "not kept");
        assert_eq!(q.drain_removals(), vec![0x6000]);
        assert_eq!(q.poll(order(PLAYER)), Poll::Pending, "a new entry, not the removed one");
    }

    #[test]
    fn a_player_who_leaves_after_theirs_was_made_has_it_removed() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 3);
        assert!(q.made(3, 0x6000));
        q.cancel(PLAYER);
        assert_eq!(q.drain_removals(), vec![0x6000]);
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn a_player_who_comes_back_has_one_character_not_two() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 3);
        q.cancel(PLAYER);
        // Back before the title is done.
        q.begin_update();
        assert_eq!(q.poll(order(PLAYER)), Poll::Pending);
        assert_eq!(q.len(), 1, "no second entry");
        assert!(q.made(3, 0x6000), "kept: theirs again");
        assert!(q.drain_removals().is_empty());
        assert_eq!(q.poll(order(PLAYER)), Poll::Ready { entity: 0x6000, direct: false });
        q.begin_update();
        assert!(q.next(0, all).is_none(), "nothing more to make");
    }

    #[test]
    fn a_player_who_comes_back_after_theirs_was_removed_is_made_anew_once() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 3);
        assert!(q.made(3, 0x6000));
        q.cancel(PLAYER);
        assert_eq!(q.drain_removals(), vec![0x6000]);
        q.begin_update();
        assert_eq!(q.poll(order(PLAYER)), Poll::Pending);
        q.poll(order(PLAYER));
        assert_eq!(q.len(), 1);
        assert_eq!(q.next(0, all).unwrap().key, PLAYER);
    }

    #[test]
    fn the_session_closing_with_a_full_queue_empties_all_of_it() {
        let mut q = queue_of(&[PLAYER, PLAYER2, WS, WS2]);
        // One made, one being made, two waiting; a model being waited for.
        q.begin_update();
        let a = q.next(0, all).unwrap();
        q.asked(a.key, 1);
        assert!(q.made(1, 0x7000));
        q.begin_update();
        let b = q.next(0, all).unwrap();
        q.asked(b.key, 2);
        assert_eq!(q.model_wait(99, MODEL, true), ModelWait::Keep);
        let keys = q.clear();
        assert_eq!(keys, vec![PLAYER, PLAYER2, 99, WS, WS2]);
        assert_eq!(q.len(), 0);
        assert_eq!(q.drain_removals(), vec![0x7000]);
        assert!(q.busy(), "the title still has one to make");
        q.begin_update();
        assert!(q.next(0, all).is_none(), "nothing more is asked for");
        // What the title was making arrives after the end: removed.
        assert!(!q.made(2, 0x7100));
        assert_eq!(q.drain_removals(), vec![0x7100]);
        assert!(!q.busy());
    }

    #[test]
    fn an_asking_the_title_never_answers_is_forgotten_and_what_comes_late_is_removed() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 4);
        for _ in 0..MAKE_WAIT {
            q.begin_update();
        }
        assert_eq!(q.len(), 0);
        assert!(!q.made(4, 0x8000));
        assert_eq!(q.drain_removals(), vec![0x8000]);
    }

    #[test]
    fn an_asking_the_title_ends_is_dropped_and_asked_again() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 4);
        q.ended(4);
        assert_eq!(q.len(), 0);
        q.begin_update();
        assert_eq!(q.poll(order(PLAYER)), Poll::Pending);
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn an_ended_asking_does_not_undo_a_made_one() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 4);
        assert!(q.made(4, 0x9000));
        q.ended(4);
        assert_eq!(q.poll(order(PLAYER)), Poll::Ready { entity: 0x9000, direct: false });
    }

    #[test]
    fn a_model_that_never_arrives_is_given_up_once_and_the_queue_goes_on() {
        let mut q = queue_of(&[PLAYER, PLAYER2]);
        let mut given_up = 0;
        let mut given = 0;
        for _ in 0..MODEL_WAIT + 200 {
            q.begin_update();
            match q.model_wait(WS, 0xBAD, true) {
                ModelWait::GiveUp => given_up += 1,
                ModelWait::Given => given += 1,
                ModelWait::Keep => {}
            }
            // Meanwhile the others are made.
            q.poll(order(PLAYER2));
        }
        assert_eq!(given_up, 1, "said once");
        assert!(given > 0);
        assert!(q.next(0, all).is_some(), "the line was not held");
        // Asked again after a while.
        for _ in 0..MODEL_RETRY {
            q.begin_update();
            q.model_wait(WS, 0xBAD, true);
        }
        assert_eq!(q.model_wait(WS, 0xBAD, true), ModelWait::Keep);
    }

    /// A hundred and sixty models, sixteen asked for at a time, two hundred updates each: the last ones stand in line for longer than a
    /// model may take, and none is given up. One that never comes is, by the updates it was asked for alone.
    #[test]
    fn standing_in_line_is_no_wait_for_a_model() {
        let mut q = Queue::new();
        let mut asked: Vec<(u64, u64)> = Vec::new();
        let mut waits: Vec<u64> = (1..=160).collect();
        let mut updates = 0;
        while !waits.is_empty() && updates < 10_000 {
            q.begin_update();
            updates += 1;
            asked.iter_mut().for_each(|a| a.1 += 1);
            for came in asked.extract_if(.., |a| a.1 >= 200) {
                q.model_ready(came.0);
                waits.retain(|key| *key != came.0);
            }
            for key in &waits {
                let is_asked = asked.iter().any(|a| a.0 == *key);
                assert_eq!(q.model_wait(*key, *key, is_asked), ModelWait::Keep, "{key} after {updates}");
                if !is_asked && asked.len() < 16 {
                    asked.push((*key, 0));
                }
            }
        }
        assert!(waits.is_empty() && updates > MODEL_WAIT, "{updates}");
        // In line for as long, then asked for by turns, and it never comes.
        let mut was_asked = 0;
        for update in 0..20_000 {
            q.begin_update();
            let is_asked = update > 3_000 && update % 1_000 < 480;
            was_asked += u64::from(is_asked);
            if q.model_wait(7_000, 1, is_asked) == ModelWait::GiveUp {
                assert_eq!(was_asked, MODEL_WAIT);
                return;
            }
        }
        panic!("it was never given up");
    }

    #[test]
    fn a_model_that_arrives_ends_its_wait() {
        let mut q = Queue::new();
        q.begin_update();
        for _ in 0..MODEL_WAIT - 1 {
            q.begin_update();
            assert_eq!(q.model_wait(PLAYER, MODEL, true), ModelWait::Keep);
        }
        q.model_ready(PLAYER);
        for _ in 0..MODEL_WAIT - 1 {
            q.begin_update();
            assert_eq!(q.model_wait(PLAYER, MODEL, true), ModelWait::Keep);
        }
    }

    #[test]
    fn a_model_not_there_when_its_turn_comes_waits_and_the_next_is_made() {
        let mut q = queue_of(&[PLAYER, PLAYER2]);
        q.begin_update();
        let o = q.next(0, |o| o.key != PLAYER).unwrap();
        assert_eq!(o.key, PLAYER2);
        q.begin_update();
        assert!(q.next(0, |o| o.key != PLAYER).is_none());
        q.begin_update();
        assert_eq!(q.next(0, all).unwrap().key, PLAYER);
    }

    #[test]
    fn a_refusal_pauses_the_order() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.refuse(o.key);
        assert_eq!(q.len(), 0);
        q.begin_update();
        q.poll(order(PLAYER));
        assert_eq!(q.len(), 0, "left alone for a while");
        for _ in 0..REFUSED_PAUSE {
            q.begin_update();
        }
        q.poll(order(PLAYER));
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn a_full_title_queue_puts_it_back_in_line() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.requeue(o.key);
        q.begin_update();
        assert_eq!(q.next(0, all).unwrap().key, PLAYER);
    }

    #[test]
    fn what_nobody_comes_for_goes() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 1);
        assert!(q.made(1, 0xA000));
        for _ in 0..KEEP + 1 {
            q.begin_update();
        }
        assert_eq!(q.drain_removals(), vec![0xA000]);
        assert_eq!(q.len(), 0);
    }

    /// A guest who changes streets quickly: the cars are gone, and those who were to sit in them stood in the road for ten
    /// seconds.
    #[test]
    fn who_was_made_for_a_car_that_went_goes_soon() {
        let mut q = queue_of(&[1, 2]);
        q.before_the_passersby(1, true);
        for _ in 0..2 {
            q.begin_update();
            let key = q.next(0, all).unwrap().key;
            q.asked(key, key as i32);
        }
        q.made(1, 0x1000);
        q.made(2, 0x2000);
        for _ in 0..RIDER_MADE_KEEP {
            q.begin_update();
        }
        assert!(q.drain_removals().is_empty(), "they may be asked for again");
        q.begin_update();
        assert_eq!((q.drain_removals(), q.len()), (vec![0x1000], 1), "another is asked for less often");
    }

    #[test]
    fn an_order_nobody_asks_about_any_more_is_dropped() {
        let mut q = queue_of(&[PLAYER]);
        for _ in 0..KEEP + 1 {
            q.begin_update();
        }
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn made_for_another_model_than_the_one_wanted_now_is_not_given() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        let o = q.next(0, all).unwrap();
        q.asked(o.key, 1);
        assert!(q.made(1, 0xB000));
        let other = Order { model: 0xBBBB, ..order(PLAYER) };
        assert_eq!(q.poll(other), Poll::Pending);
        assert_eq!(q.drain_removals(), vec![0xB000]);
        q.begin_update();
        assert_eq!(q.next(0, all).unwrap().model, 0xBBBB);
    }

    #[test]
    fn the_engines_own_creation_waits_an_update_and_for_the_application() {
        let mut q = queue_of(&[PLAYER]);
        // Just asked for: the application's drain has not had its look.
        assert!(q.next(1, all).is_none());
        q.begin_update();
        assert!(q.next(1, all).is_some());
        q.made_direct(PLAYER, 0xC000);
        assert_eq!(q.poll(order(PLAYER)), Poll::Ready { entity: 0xC000, direct: true });
        // The application's drain was there a moment ago.
        q.async_seen();
        assert!(q.async_there());
        for _ in 0..4 {
            q.begin_update();
        }
        assert!(!q.async_there());
    }

    #[test]
    fn a_direct_creation_for_a_player_who_left_is_removed() {
        let mut q = queue_of(&[PLAYER]);
        q.begin_update();
        q.next(1, all).unwrap();
        q.cancel(PLAYER);
        q.made_direct(PLAYER, 0xD000);
        assert_eq!(q.drain_removals(), vec![0xD000]);
        assert_eq!(q.len(), 0);
    }
}
