// The things a player throws, as the others see them fly and lie there: included into `hook.rs`. Written for Leonida.
//
// A bottle, a grenade, a charge, a rocket: those of this player are read in the title's list at every update
// ([`ThrownThings::note_own`], `leonida_air.rs`) and said to the others some times a second: where, how fast, whether it
// falls or lies there. In their games a plain object of the same model goes the same way ([`ThrownThings::show`]): it has
// none of the title's own part, so it hits nothing, hurts nobody and never bursts. A charge that holds on to a wall stays
// where it is until it is set off. What each does at its end is told on its own, once (`leonida_blasts.rs`,
// `leonida_flames.rs`), and its object goes at that moment.
//
// No script handle is asked of the title for any of this: it has only so many. A thing's speed is found from its places.
//
// `LEONIDA_ONLINE_THROWN=0`: only what the character of a friend throws by itself is seen, for 0.4 s, as before.

use menyoo_mp_proto::burns::{MAX_THROWN, THROWN_FALLS, THROWN_RESTS, Thrown as SaidThrown};

fn thrown_are_shared() -> bool {
    static SHARED: OnceLock<bool> = OnceLock::new();
    *SHARED.get_or_init(|| {
        blasts_are_found_at_home()
            && std::env::var("LEONIDA_ONLINE_THROWN").map_or(true, |v| !matches!(v.trim(), "0" | "off"))
    })
}

/// Slower than this for this long it lies there.
const LIES_M_S: f32 = 0.3;
const LIES_AFTER_MS: u64 = 250;
/// How fast a thing that falls gains speed, and how near that it has to be to be one.
const FALL_M_S2: f32 = 9.81;
const NEAR_FALL_M_S2: f32 = 5.0;
/// A word of a thing is carried on for this long at most, and one that flies and of which nothing is heard for that long is
/// gone.
const CARRIED_ON_MS: u32 = 300;
const UNHEARD_MS: u32 = 1_500;
/// What was foreseen wrong - it hit a wall there - fades within about this long, unless it is this much.
const FADES_S: f32 = 0.06;
const JUMPS_M: f32 = 5.0;
/// Shown up to this far, so many at once.
const SHOWN_WITHIN_M: f32 = 200.0;
const SHOWN_MOST: usize = 24;
/// How long the title may take to have an object there, in updates, and how often it is asked for one.
const MADE_WITHIN: u64 = 120;
const MADE_TRIES: u8 = 3;
/// So near a friend's explosion a thing of theirs has just burst.
const BURST_M: f32 = 4.0;
/// Marks the numbers these are asked of the title under, beside those of the things the players share.
const THROWN_UID: u32 = 1 << 31;
/// Asked for this high over where it is to be, each a little higher than the one before: the title does not say which
/// object it made, and at the place itself is a friend's hand, or this player's, that draws another of the same model.
const ASKED_OVER_M: f32 = 25.0;
const ASKED_APART_M: f32 = 6.0;
/// The one made for it is so near the place asked, and has fallen no further than this since.
const MADE_WITHIN_M: f32 = 0.5;
const FALLEN_M: f32 = 3.0;
/// Put back where it is to be once it is this far off, and asked for again this many updates after the title refused.
const BACK_FROM_M: f32 = 0.02;
const REFUSED_FOR: u64 = 30;

/// One of this player's.
#[derive(Clone, Copy, Debug)]
struct OwnThrown {
    object: u64,
    number: u32,
    id: u16,
    weapon: u32,
    model: u64,
    at: [f32; 3],
    at_ms: u64,
    vel: [f32; 3],
    falls: bool,
    slow_since_ms: Option<u64>,
}

impl OwnThrown {
    /// It is at `at` now.
    fn goes_on(&mut self, at: [f32; 3], now_ms: u64) {
        let s = now_ms.saturating_sub(self.at_ms) as f32 / 1000.0;
        if s > 0.5 {
            // (The game stood still.)
            (self.at, self.at_ms, self.vel, self.falls) = (at, now_ms, [0.0; 3], false);
            return;
        }
        if s < 0.004 {
            return;
        }
        // Between its two places it had this speed half way.
        let mut vel = minus(at, self.at).map(|d| d / s);
        let half_way_before = if self.falls { self.vel[2] + FALL_M_S2 * s / 2.0 } else { self.vel[2] };
        let gained = (vel[2] - half_way_before) / s;
        self.falls = length(vel) > LIES_M_S && (gained + FALL_M_S2).abs() < NEAR_FALL_M_S2;
        if self.falls {
            vel[2] -= FALL_M_S2 * s / 2.0;
        }
        (self.at, self.at_ms, self.vel) = (at, now_ms, vel);
        self.slow_since_ms = (length(vel) < LIES_M_S).then(|| self.slow_since_ms.unwrap_or(now_ms));
    }

    fn lies(&self) -> bool {
        self.slow_since_ms.is_some_and(|since| self.at_ms.saturating_sub(since) >= LIES_AFTER_MS)
    }

    fn said(&self, turn: [f32; 3]) -> SaidThrown {
        let lies = self.lies();
        SaidThrown {
            id: self.id,
            flags: if lies { THROWN_RESTS } else if self.falls { THROWN_FALLS } else { 0 },
            model: self.model,
            weapon: self.weapon,
            pos: self.at,
            vel: if lies { [0.0; 3] } else { self.vel },
            turn,
        }
    }
}

/// Where a thing is by now that was at the place said `age_ms` ago, and how fast it goes.
pub(crate) fn thrown_carried_on(t: &SaidThrown, age_ms: u32) -> ([f32; 3], [f32; 3]) {
    if t.flags & THROWN_RESTS != 0 {
        return (t.pos, [0.0; 3]);
    }
    let s = age_ms.min(CARRIED_ON_MS) as f32 / 1000.0;
    let fall = if t.flags & THROWN_FALLS != 0 { FALL_M_S2 } else { 0.0 };
    let mut at = along(t.pos, t.vel, s);
    at[2] -= fall * s * s / 2.0;
    (at, [t.vel[0], t.vel[1], t.vel[2] - fall * s])
}

/// What stands here for a friend's thing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Picture {
    /// To be asked of the title.
    Wanted,
    /// The title would not make it: asked again from this update on.
    Refused(u64),
    /// Asked for, at this update.
    Asked(u64),
    /// `held`: it lies there, and nothing moves it.
    There { object: u64, number: u32, held: bool },
    /// The title would not have it, or it has burst: nothing more is asked for it.
    Over,
}

/// One of a friend's.
#[derive(Clone, Copy, Debug)]
struct TheirThrown {
    peer: u32,
    id: u16,
    uid: u32,
    picture: Picture,
    tries: u8,
    /// Where it is shown.
    at: [f32; 3],
}

/// What asking the title for an object came to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AskedFor {
    /// Its model is on the way.
    Loads,
    /// It is no object's model, or the title would not make it.
    Refused,
    Later,
    Made(u64),
}

/// What the title is asked for these, so that the tests can stand in for it.
trait Sky {
    /// An object of the model of `t` to be at `at`, asked for as `uid`.
    fn make(&mut self, uid: u32, t: &SaidThrown, at: [f32; 3]) -> AskedFor;
    fn is_there(&self, object: u64, number: u32) -> bool;
    fn number(&self, object: u64) -> u32;
    /// Where it truly is.
    fn at(&self, object: u64) -> Option<[f32; 3]>;
    /// Nothing moves it any more, its own weight neither; or it may be moved again.
    fn hold(&mut self, object: u64, on: bool);
    fn place(&mut self, object: u64, at: [f32; 3], turn: [f32; 3], vel: [f32; 3]);
    fn take_away(&mut self, object: u64);
}

#[derive(Default)]
struct ThrownThings {
    own: Vec<OwnThrown>,
    last_id: u16,
    theirs: Vec<TheirThrown>,
    last_uid: u32,
}

static THROWN_THINGS: Mutex<Option<ThrownThings>> = Mutex::new(None);

fn thrown_things() -> std::sync::MutexGuard<'static, Option<ThrownThings>> {
    THROWN_THINGS.lock().unwrap_or_else(|e| e.into_inner())
}

impl ThrownThings {
    /// This player's own in the air: `words`, the title's for them and for the vehicle they drive.
    fn note_own(&mut self, rvas: &RvaTable, all: &[Flies], words: [Option<u32>; 2], now_ms: u64) {
        let mut now: Vec<OwnThrown> = Vec::new();
        for f in all.iter().filter(|f| words.contains(&Some(f.by))).take(MAX_THROWN) {
            let number = entity_number(rvas, f.object);
            let place = trainer::read_entity_basis_and_pos(f.object, rvas).map(|(_, _, _, p)| p);
            let Some(at) = place.filter(|p| number != 0 && p.iter().all(|c| c.is_finite())) else { continue };
            let one = match self.own.iter().find(|o| (o.object, o.number) == (f.object, number)) {
                Some(known) => {
                    let mut one = *known;
                    one.goes_on(at, now_ms);
                    one
                }
                None => {
                    self.last_id = self.last_id.wrapping_add(1).max(1);
                    OwnThrown {
                        object: f.object,
                        number,
                        id: self.last_id,
                        weapon: f.weapon,
                        model: read_entity_model_hash64(f.object),
                        at,
                        at_ms: now_ms,
                        vel: [0.0; 3],
                        falls: false,
                        slow_since_ms: None,
                    }
                }
            };
            now.push(one);
        }
        self.own = now;
    }

    fn said(&self, rvas: &RvaTable) -> Vec<SaidThrown> {
        let of = |o: &OwnThrown| {
            let turn = trainer::read_entity_basis_and_pos(o.object, rvas)
                .map(|(right, fwd, up, _)| extract_yaw_pitch_roll_from_basis(right, fwd, up));
            let (heading, pitch, roll) = turn.unwrap_or_default();
            o.said([heading, pitch, roll])
        };
        // (One seen for the first time has no speed yet: it is said at the next update.)
        self.own.iter().filter(|o| o.model != 0 && (o.vel != [0.0; 3] || o.lies())).map(of).collect()
    }

    /// The friends' things: an object for each, where theirs is by now. `said`: whose, how old the word of it is in ms, and
    /// the thing. `me`: where this player is.
    fn show(&mut self, sky: &mut impl Sky, said: &[(u32, u32, SaidThrown)], me: [f32; 3], tick: u64, dt_s: f32) {
        let flies = |(_, age, t): &&(u32, u32, SaidThrown)| *age < UNHEARD_MS || t.flags & THROWN_RESTS != 0;
        let near = |at: [f32; 3]| length(minus(at, me)) <= SHOWN_WITHIN_M;
        self.theirs.retain(|t| {
            let wanted = said.iter().filter(flies).any(|(peer, _, s)| (*peer, s.id) == (t.peer, t.id) && near(s.pos));
            if let (Picture::There { object, number, .. }, false) = (t.picture, wanted)
                && sky.is_there(object, number)
            {
                sky.take_away(object);
            }
            wanted
        });
        for (peer, age, s) in said.iter().filter(flies).filter(|(_, _, s)| near(s.pos)) {
            let (at, vel) = thrown_carried_on(s, *age);
            let i = self.theirs.iter().position(|t| (t.peer, t.id) == (*peer, s.id)).unwrap_or_else(|| {
                self.last_uid = self.last_uid.wrapping_add(1) & !THROWN_UID;
                let uid = self.last_uid | THROWN_UID;
                self.theirs.push(TheirThrown { peer: *peer, id: s.id, uid, picture: Picture::Wanted, tries: 0, at });
                self.theirs.len() - 1
            });
            let room = self.theirs.iter().filter(|t| matches!(t.picture, Picture::Asked(_) | Picture::There { .. })).count();
            let t = &mut self.theirs[i];
            match t.picture {
                Picture::Over => {}
                Picture::Asked(since) if tick.saturating_sub(since) < MADE_WITHIN => t.at = at,
                Picture::Asked(_) => t.picture = if t.tries < MADE_TRIES { Picture::Wanted } else { Picture::Over },
                Picture::Refused(until) if tick < until => {}
                Picture::Wanted | Picture::Refused(_) if room >= SHOWN_MOST => {}
                Picture::Wanted | Picture::Refused(_) => {
                    t.at = at;
                    let asked = sky.make(t.uid, s, at);
                    t.tries += u8::from(matches!(asked, AskedFor::Refused | AskedFor::Later));
                    t.picture = match asked {
                        AskedFor::Loads => Picture::Wanted,
                        AskedFor::Refused if t.tries >= MADE_TRIES => Picture::Over,
                        AskedFor::Refused => Picture::Refused(tick + REFUSED_FOR),
                        AskedFor::Later => Picture::Asked(tick),
                        AskedFor::Made(object) => Picture::There { object, number: sky.number(object), held: false },
                    };
                }
                Picture::There { object, number, held } if sky.is_there(object, number) => {
                    let off = minus(along(t.at, vel, dt_s), at);
                    let left = if length(off) < JUMPS_M { (-dt_s / FADES_S).exp() } else { 0.0 };
                    t.at = along(at, off, left);
                    let lies = s.flags & THROWN_RESTS != 0;
                    if held && !lies {
                        sky.hold(object, false);
                    }
                    // It runs into nothing, the ground neither, and has its weight: where it truly is counts.
                    let truly_off = sky.at(object).is_none_or(|is| length(minus(is, t.at)) > BACK_FROM_M);
                    if !lies || truly_off {
                        sky.place(object, t.at, s.turn, vel);
                    }
                    let settled = lies && length(minus(t.at, at)) < 0.001;
                    if settled && !held {
                        sky.hold(object, true);
                    }
                    t.picture = Picture::There { object, number, held: settled || held && lies };
                }
                // The title took it away.
                Picture::There { .. } => t.picture = Picture::Over,
            }
        }
    }

    /// The title made the object asked for as `uid`. False when nobody wants it any more.
    fn made(&mut self, uid: u32, object: u64, number: u32) -> bool {
        let asked = |t: &&mut TheirThrown| t.uid == uid && matches!(t.picture, Picture::Asked(_));
        self.theirs.iter_mut().find(asked).map(|t| t.picture = Picture::There { object, number, held: false }).is_some()
    }

    /// Player `peer` told of an explosion at `at`: the thing of theirs that burst there is over. The object that stood for
    /// it, and its number, to be taken away.
    fn bursts(&mut self, peer: u32, at: [f32; 3]) -> Option<(u64, u32)> {
        let off = |t: &TheirThrown| length(minus(t.at, at));
        let its = self.theirs.iter_mut().filter(|t| t.peer == peer && t.picture != Picture::Over && off(t) <= BURST_M);
        let one = its.min_by(|a, b| off(a).total_cmp(&off(b)))?;
        match std::mem::replace(&mut one.picture, Picture::Over) {
            Picture::There { object, number, .. } => Some((object, number)),
            _ => None,
        }
    }

    fn pictures(&self) -> impl Iterator<Item = (u32, u64, u32)> {
        self.theirs.iter().filter_map(|t| match t.picture {
            Picture::There { object, number, .. } => Some((t.peer, object, number)),
            _ => None,
        })
    }
}

/// The title's own part of it.
struct TheTitle<'a, 'b>(&'a Title<'b>);

impl Sky for TheTitle<'_, '_> {
    fn make(&mut self, uid: u32, t: &SaidThrown, at: [f32; 3]) -> AskedFor {
        let (base, rvas) = (self.0.base, self.0.rvas);
        if !is_object_model(base, rvas, resolve_model_id_any(base, rvas, t.model)) {
            return AskedFor::Refused;
        }
        let mut all = objects();
        OBJECTS_ON.store(true, Ordering::Release);
        if !model_ready(self.0, &mut all, t.model) {
            return AskedFor::Loads;
        }
        let over = ASKED_OVER_M + ASKED_APART_M * (uid % 8) as f32;
        let thing = Thing { model: t.model, pos: [at[0], at[1], at[2] + over], turn: t.turn, ..Thing::default() };
        match make_object(self.0, &mut all, uid, &thing) {
            Make::NotYet => AskedFor::Refused,
            Make::Asked | Make::InLine => AskedFor::Later,
            Make::Made(object) => {
                is_a_picture_only(base, rvas, object);
                AskedFor::Made(object)
            }
        }
    }

    fn at(&self, object: u64) -> Option<[f32; 3]> {
        trainer::read_entity_basis_and_pos(object, self.0.rvas).map(|(_, _, _, p)| p)
    }

    fn hold(&mut self, object: u64, on: bool) {
        let call = if on { self.0.rvas.fn_phys_freeze } else { self.0.rvas.fn_phys_unfreeze };
        if call != 0 {
            // SAFETY: the title's own call, on an object of its that is there.
            let call: extern "system" fn(u64) = unsafe { std::mem::transmute((self.0.base + call) as usize) };
            call(object);
        }
    }

    fn is_there(&self, object: u64, number: u32) -> bool {
        trainer::is_entity_live_in_pool(self.0.base, self.0.rvas, self.0.rvas.object_pool, object)
            && entity_number(self.0.rvas, object) == number
    }

    fn number(&self, object: u64) -> u32 {
        entity_number(self.0.rvas, object)
    }

    fn place(&mut self, object: u64, at: [f32; 3], turn: [f32; 3], vel: [f32; 3]) {
        let (right, fwd, up) = build_basis_from_yaw_pitch_roll(turn[0], turn[1], turn[2]);
        let _ = write_entity_matrix_3d_safe(self.0.base, self.0.rvas, object, right, fwd, up, at);
        set_entity_velocity_native(self.0.base, self.0.rvas, object, vel);
    }

    fn take_away(&mut self, object: u64) {
        take_away(self.0.base, self.0.rvas, object);
    }
}

/// Of the `new` objects of its model, the one the title made for what was asked at `pos`: the nearest, right there or fallen
/// a little since, and none that somebody holds or threw.
fn thrown_made_at(base: u64, rvas: &RvaTable, pos: [f32; 3], new: impl Iterator<Item = u64>) -> Option<u64> {
    let theirs = all_that_is_thrown(base, rvas);
    let off = |object: &u64| {
        let (_, _, _, is) = trainer::read_entity_basis_and_pos(*object, rvas)?;
        let [x, y, z] = minus(is, pos);
        (x.hypot(y) <= MADE_WITHIN_M && (-FALLEN_M..=MADE_WITHIN_M).contains(&z)).then(|| x.hypot(y))
    };
    new.filter(|object| theirs.iter().all(|t| t.0.object != *object))
        .filter_map(|object| Some((off(&object)?, object)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, object)| object)
}

/// Runs into nothing, and nothing into it.
fn is_a_picture_only(base: u64, rvas: &RvaTable, object: u64) {
    apply_entity_collision_native(base, rvas, object, false);
}

/// An object asked for one of these is there (`step_objects`). False when it is not wanted any more.
fn thrown_is_there(title: &Title<'_>, uid: u32, object: u64) -> bool {
    let wanted = thrown_things().as_mut().is_some_and(|t| t.made(uid, object, title.number(object)));
    if wanted {
        is_a_picture_only(title.base, title.rvas, object);
    }
    wanted
}

/// Once an update of a session.
fn step_thrown(title: &Title<'_>, me: [f32; 3]) {
    let (base, rvas) = (title.base, title.rvas);
    if !thrown_are_shared() || rvas.leonida_rva("thrown_pool") == 0 {
        return;
    }
    let mut things = thrown_things();
    let things = things.get_or_insert_default();
    let drives = title.local_veh > 0x10000 && read_ped_seat_index_in_veh(base, rvas, title.local_veh, title.local_ped) == 0;
    let words = [
        title_word(base, rvas, rvas.ped_pool, title.local_ped),
        if drives { title_word(base, rvas, rvas.vehicle_pool, title.local_veh) } else { None },
    ];
    things.note_own(rvas, &all_that_flies(base, rvas), words, hook_monotonic_ms());
    crate::coop::leonida_say_thrown(things.said(rvas));
    let said = crate::coop::leonida_thrown_of_the_others();
    things.show(&mut TheTitle(title), &said, me, title.tick, title.dt_s);
    *PICTURED.lock().unwrap_or_else(|e| e.into_inner()) = things.pictures().map(|(peer, ..)| peer).collect();
    log_thrown(things, said.len());
}

/// The friends who have something in the air that is shown here: what their character throws by itself is one too many.
static PICTURED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn is_pictured(peer: u32) -> bool {
    PICTURED.lock().unwrap_or_else(|e| e.into_inner()).contains(&peer)
}

/// The explosion a friend told of at `at` is about to be made here: their thing there has burst.
fn thrown_bursts(base: u64, rvas: &RvaTable, peer: u32, at: [f32; 3]) {
    let burst = thrown_things().as_mut().and_then(|t| t.bursts(peer, at));
    if let Some((object, _)) = burst.filter(|(object, number)| entity_number(rvas, *object) == *number) {
        take_away(base, rvas, object);
    }
}

/// The session is over.
fn forget_thrown(base: u64, rvas: &RvaTable) {
    PICTURED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let Some(things) = thrown_things().take() else { return };
    for (_, object, number) in things.pictures() {
        if entity_number(rvas, object) == number {
            take_away(base, rvas, object);
        }
    }
}

/// For the log, when it has changed: how many are this player's and the others', and how many of these are shown.
fn log_thrown(things: &ThrownThings, said: usize) {
    static SAID: Mutex<[usize; 4]> = Mutex::new([0; 4]);
    let over = things.theirs.iter().filter(|t| t.picture == Picture::Over).count();
    let now = [things.own.len(), said, things.pictures().count(), over];
    let mut last = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if *last != now {
        *last = now;
        tracing::info!(
            target: "leonida_coop::meter",
            "online: in the air: {} of this player's; {said} of the others', {} of them shown and {over} over or not made",
            now[0], now[2]
        );
    }
}

#[cfg(test)]
mod leonida_thrown_tests {
    use super::*;

    const ME: [f32; 3] = [100.0, 100.0, 20.0];
    const FRIEND: u32 = 7;

    /// A sky with objects of its own; what was asked of it.
    #[derive(Default)]
    struct Fake {
        there: Vec<(u64, u32, [f32; 3])>,
        asked: Vec<u32>,
        gone: Vec<u64>,
        held: Vec<u64>,
        placed: usize,
        /// What it answers instead of making it at once.
        answers: Option<AskedFor>,
    }

    impl Sky for Fake {
        fn make(&mut self, uid: u32, _: &SaidThrown, at: [f32; 3]) -> AskedFor {
            self.asked.push(uid);
            if let Some(answer) = self.answers {
                return answer;
            }
            let object = 0x10_0000 + 0x1000 * self.asked.len() as u64;
            self.there.push((object, self.asked.len() as u32, at));
            AskedFor::Made(object)
        }

        fn at(&self, object: u64) -> Option<[f32; 3]> {
            self.there.iter().find(|t| t.0 == object).map(|t| t.2)
        }

        fn hold(&mut self, object: u64, on: bool) {
            self.held.retain(|h| *h != object);
            if on {
                self.held.push(object);
            }
        }

        fn is_there(&self, object: u64, number: u32) -> bool {
            self.there.iter().any(|t| (t.0, t.1) == (object, number))
        }

        fn number(&self, object: u64) -> u32 {
            self.there.iter().find(|t| t.0 == object).map_or(0, |t| t.1)
        }

        fn place(&mut self, object: u64, at: [f32; 3], _: [f32; 3], _: [f32; 3]) {
            assert!(!self.held.contains(&object), "it is let go before it is moved, or was not to be moved");
            self.placed += 1;
            self.there.iter_mut().find(|t| t.0 == object).unwrap().2 = at;
        }

        fn take_away(&mut self, object: u64) {
            self.there.retain(|t| t.0 != object);
            self.gone.push(object);
        }
    }

    fn off(x: f32) -> [f32; 3] {
        [ME[0] + x, ME[1], ME[2]]
    }

    fn own(at: [f32; 3], at_ms: u64) -> OwnThrown {
        OwnThrown {
            object: 1,
            number: 1,
            id: 1,
            weapon: 5,
            model: 0xB0,
            at,
            at_ms,
            vel: [0.0; 3],
            falls: false,
            slow_since_ms: None,
        }
    }

    /// A grenade `ms` after it left the hand: it falls, bounces once at half its speed, and lies there after the second.
    fn grenade(ms: u64) -> [f32; 3] {
        let s = ms as f32 / 1000.0;
        let up = |v: f32, s: f32| v * s - FALL_M_S2 * s * s / 2.0;
        let (first, second) = (2.0 * 6.0 / FALL_M_S2, 2.0 * 3.0 / FALL_M_S2);
        let (x, z) = if s < first {
            (9.0 * s, up(6.0, s))
        } else if s < first + second {
            (9.0 * first + 4.0 * (s - first), up(3.0, s - first))
        } else {
            (9.0 * first + 4.0 * second, 0.0)
        };
        [ME[0] + 5.0 + x, ME[1], ME[2] + z]
    }

    #[test]
    fn how_a_thing_goes_is_found_from_its_places() {
        // At a frame rate that is not even.
        let steps = [30u64, 41, 33, 50, 36, 29, 44];
        let follow = |place: &dyn Fn(u64) -> [f32; 3], until: u64| {
            let (mut t, mut one) = (0, own(place(0), 0));
            for step in steps.iter().cycle() {
                t += step;
                if t > until {
                    break;
                }
                one.goes_on(place(t), t);
            }
            one
        };
        let flies = follow(&grenade, 700);
        assert!(flies.falls && !flies.lies());
        let s = flies.at_ms as f32 / 1000.0;
        assert!((flies.vel[0] - 9.0).abs() < 0.1 && (flies.vel[2] - (6.0 - FALL_M_S2 * s)).abs() < 0.3, "{flies:?}");
        let rests = follow(&grenade, 2_600);
        assert!(rests.lies() && !rests.falls);
        assert_eq!((rests.said([0.0; 3]).flags, rests.said([0.0; 3]).vel), (THROWN_RESTS, [0.0; 3]));
        // A rocket does not fall, and a charge on a car that drives neither falls nor lies there.
        for v in [60.0, 12.0] {
            let one = follow(&|ms| off(v * ms as f32 / 1000.0), 2_000);
            assert!(!one.falls && !one.lies() && (one.vel[0] - v).abs() < 0.1, "{one:?}");
            assert_eq!(one.said([0.0; 3]).flags, 0);
        }
    }

    /// The friend's grenade here, at 28 frames a second on both PCs, said fifteen times a second on a line that takes 25 to
    /// 60 ms: where it is at theirs, but for a tenth of a second after it has hit something.
    #[test]
    fn a_friends_grenade_goes_the_way_it_goes_at_theirs() {
        let mut dice = 9u32;
        let mut roll = |most: u64| {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            u64::from(dice >> 8) % most
        };
        let (mut thrower, mut said_ms, mut words) = (own(grenade(0), 0), 0, Vec::new());
        let mut t = 0;
        while t < 4_000 {
            t += 30 + roll(12);
            thrower.goes_on(grenade(t), t);
            if t - said_ms >= 66 {
                said_ms = t;
                words.push((t + 25 + roll(35), t, thrower.said([0.0; 3])));
            }
        }
        let (mut things, mut sky, mut heard) = (ThrownThings::default(), Fake::default(), None);
        let (mut now, mut tick, mut worst, mut lands) = (0u64, 0, (0.0f32, 0), Vec::new());
        for ms in 1..4_000u64 {
            if grenade(ms)[2] <= ME[2] + 0.02 && lands.last().is_none_or(|l| ms - l > 200) {
                lands.push(ms);
            }
        }
        let mut before: Option<[f32; 3]> = None;
        while now < 4_000 {
            let dt = 30 + roll(12);
            (now, tick) = (now + dt, tick + 1);
            heard = words.iter().filter(|w| w.0 <= now).max_by_key(|w| w.1).copied().or(heard);
            let said: Vec<_> = heard.iter().map(|w| (FRIEND, (now - w.1) as u32, w.2)).collect();
            things.show(&mut sky, &said, ME, tick, dt as f32 / 1000.0);
            let Some(shown) = sky.there.first().map(|t| t.2) else { continue };
            let off = length(minus(shown, grenade(now)));
            if lands.iter().all(|l| now < *l || now > l + 220) && off > worst.0 {
                worst = (off, now);
            }
            if let Some(was) = before {
                let step = length(minus(shown, was));
                assert!(step < 11.0 * dt as f32 / 1000.0 + 0.75, "a jump of {step} m at {now}");
            }
            before = Some(shown);
        }
        assert_eq!(sky.asked.len(), 1, "one object for it all");
        assert!(worst.0 < 0.3, "{} m off at {}", worst.0, worst.1);
        assert!(length(minus(before.unwrap(), grenade(4_000))) < 0.01, "it lies where theirs does");
    }

    fn lies(id: u16, x: f32) -> SaidThrown {
        SaidThrown { id, flags: THROWN_RESTS, model: 0xB0, weapon: 5, pos: off(x), ..SaidThrown::default() }
    }

    /// A charge on a wall is seen until it is set off, however seldom it is spoken of, and is gone with its explosion.
    #[test]
    fn a_charge_stays_until_it_is_set_off() {
        let (mut things, mut sky) = (ThrownThings::default(), Fake::default());
        let charges = [lies(1, 8.0), lies(2, 12.0)];
        for tick in 0..600u64 {
            let age = (tick * 36 % 2_000) as u32;
            things.show(&mut sky, &charges.map(|c| (FRIEND, age, c)), ME, tick, 0.036);
        }
        assert_eq!((sky.asked.len(), sky.there.len()), (2, 2));
        // One is set off: its explosion is heard before the list without it.
        let (object, number) = things.bursts(FRIEND, off(12.3)).expect("the one that burst");
        assert_eq!(sky.there.iter().find(|t| (t.0, t.1) == (object, number)).unwrap().2, off(12.0));
        sky.take_away(object);
        assert_eq!(things.bursts(FRIEND, off(60.0)), None, "nothing of theirs is there");
        assert_eq!(things.bursts(9, off(8.0)), None, "another one's explosion");
        things.show(&mut sky, &charges.map(|c| (FRIEND, 0, c)), ME, 601, 0.036);
        assert_eq!((sky.asked.len(), sky.there.len()), (2, 1), "it is not made again");
        things.show(&mut sky, &[(FRIEND, 0, charges[0])], ME, 602, 0.036);
        things.show(&mut sky, &[], ME, 603, 0.036);
        assert!(sky.there.is_empty() && things.theirs.is_empty(), "taken back by its player");
        assert_eq!(sky.gone.len(), 2);
    }

    /// The object runs into nothing, the ground neither, and has its weight.
    #[test]
    fn a_charge_does_not_sink_into_the_ground() {
        let (mut things, mut sky) = (ThrownThings::default(), Fake::default());
        let mut one = lies(1, 8.0);
        let mut worst = 0.0f32;
        let mut fall = 0.0;
        for tick in 0..300u64 {
            things.show(&mut sky, &[(FRIEND, 0, one)], ME, tick, 0.036);
            worst = worst.max(length(minus(sky.there[0].2, one.pos)));
            let object = sky.there[0].0;
            fall = if sky.held.contains(&object) { 0.0 } else { fall + 0.036 * FALL_M_S2 };
            sky.there[0].2[2] -= fall * 0.036;
        }
        assert!(worst < 0.03 && !sky.held.is_empty() && sky.placed < 5, "{worst} m off, put back {} times", sky.placed);
        // Something of this game moves it all the same.
        sky.held.clear();
        sky.there[0].2[2] -= 1.0;
        if let Picture::There { held, .. } = &mut things.theirs[0].picture {
            *held = false;
        }
        things.show(&mut sky, &[(FRIEND, 0, one)], ME, 300, 0.036);
        assert!(length(minus(sky.there[0].2, one.pos)) < 0.01);
        // The wall it holds on to is a car that drives off.
        (one.flags, one.vel) = (0, [10.0, 0.0, 0.0]);
        for tick in 301..331 {
            one.pos[0] += 0.36;
            things.show(&mut sky, &[(FRIEND, 0, one)], ME, tick, 0.036);
        }
        assert!(sky.held.is_empty() && length(minus(sky.there[0].2, one.pos)) < 0.05);
    }

    /// The title says of no object that it is the one that was asked for: at that moment a friend draws a grenade of the
    /// same model, and so does this player.
    #[test]
    fn nobody_elses_grenade_is_taken_for_the_one_asked_for() {
        use super::fake_air::{sky, throws};
        use super::fake_title::{BASE, Did, Kind, set_place, title};
        const MODEL: u64 = 0xB0;
        static KNOWN: OnceLock<[usize; 3]> = OnceLock::new();
        static ASKED: Mutex<Option<[f32; 3]>> = Mutex::new(None);
        extern "system" fn number_of(_: u64, to: *mut u32, _: u32) {
            // SAFETY: what the engine gives the title.
            unsafe { *to = 5 };
        }
        extern "system" fn is_loaded(_: u32) -> u8 {
            1
        }
        extern "system" fn begin(params: *mut trainer::ObjectCreationParams, _: u64, _: u32) -> *mut u8 {
            params.cast()
        }
        extern "system" fn create(params: *mut trainer::ObjectCreationParams, _: u64, _: u64, _: u64, _: u64) -> i32 {
            // SAFETY: as above.
            let raw = unsafe { &(*params).raw };
            let at = |i: usize| f32::from_le_bytes(raw[0x30 + 4 * i..0x34 + 4 * i].try_into().unwrap());
            *ASKED.lock().unwrap() = Some([at(0), at(1), at(2)]);
            3
        }
        // One model, an object's: its record has its kind at 0 and its key at 0x60; then the table and what is used of it.
        let [record, table, used] = *KNOWN.get_or_init(|| {
            let record = Box::leak(Box::new([0u64; 0x10])).as_mut_ptr();
            // SAFETY: a block that is never freed.
            unsafe { record.add(0x60 / 8).write(MODEL) };
            let table = Box::leak(Box::new([record as u64; 8])).as_ptr() as usize;
            [record as usize, Box::leak(Box::new([table as u64, 8])).as_ptr() as usize, Box::leak(Box::new([Box::leak(Box::new([!0u64; 2])).as_ptr() as u64])).as_ptr() as usize]
        });
        let mut t = title();
        sky(&mut t);
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_model_id_from_hash64 = of(number_of as *const ());
        t.table.fn_is_model_loaded_by_id = of(is_loaded as *const ());
        t.table.fn_object_params_init = of(begin as *const ());
        t.table.fn_create_object_direct = of(create as *const ());
        t.table.model_info_bitset = used as u64 - BASE;
        t.table.model_info_array = table as u64 - BASE;
        t.table.model_info_stride = table as u64 + 8 - BASE;
        let object = |at: [f32; 3]| {
            let object = t.make(Kind::Object, at);
            assert!(trainer::safe_write::<u64>(object as usize + 0x20, record as u64));
            object
        };
        let (me, friend) = (t.player(ME), t.make(Kind::Ped, off(10.0)));
        let one = [(FRIEND, 0, SaidThrown { model: MODEL, ..lies(1, 10.0) })];
        let mut things = ThrownThings::default();
        let update = |things: &mut ThrownThings, tick: u64| {
            let title = Title {
                base: BASE,
                rvas: &t.table,
                tick,
                dt_s: 0.036,
                local_ped: me,
                local_veh: 0,
                players: Vec::new(),
                gone: Vec::new(),
                copies: Vec::new(),
            };
            // What the title made is looked for before anything is asked of it.
            std::mem::swap(thrown_things().get_or_insert_default(), things);
            step_objects(&title, true, true);
            std::mem::swap(thrown_things().get_or_insert_default(), things);
            things.show(&mut TheTitle(&title), &one, ME, tick, 0.036);
        };
        let pictures = |things: &ThrownThings| things.pictures().map(|p| p.1).collect::<Vec<_>>();
        update(&mut things, 1);
        let asked = ASKED.lock().unwrap().take().expect("asked of the title");
        assert!(asked[2] > ME[2] + 20.0, "away from every hand: {asked:?}");
        // The friend's character and this player draw one each, where the thing is to be; this player throws another that
        // passes by the place asked for.
        let hands = [object(off(10.2)), object(off(0.4))];
        let passes = object([asked[0], asked[1], asked[2] + 0.1]);
        throws(passes, title_word(BASE, &t.table, t.table.ped_pool, me).unwrap(), 5);
        update(&mut things, 2);
        assert!(pictures(&things).is_empty(), "none of those is the one asked for");
        // The title makes it now; it has fallen a little by the next update.
        let made = object([asked[0], asked[1], asked[2] - 0.2]);
        update(&mut things, 3);
        assert_eq!(pictures(&things), [made]);
        update(&mut things, 4);
        assert!(length(minus(super::fake_title::place(made), off(10.0))) < 0.05, "and it is where it is to be");
        for (hand, at) in hands.into_iter().zip([10.2, 0.4]) {
            assert!(t.live(hand) && length(minus(super::fake_title::place(hand), off(at))) < 0.01, "theirs is let be");
        }
        assert!(t.live(passes) && t.live(friend));
        // Nothing else is asked for, and it goes once.
        assert_eq!(*ASKED.lock().unwrap(), None);
        assert_eq!(things.bursts(FRIEND, off(10.0)).map(|b| b.0), Some(made));
        assert!(t.did().iter().all(|d| !matches!(d, Did::Deleted(_))));
        set_place(made, off(10.0));
        *objects() = Objects { making: Vec::new(), models: Vec::new(), placed: Vec::new(), next: None };
        OBJECTS_ON.store(false, Ordering::Release);
        *thrown_things() = None;
    }

    #[test]
    fn what_flies_and_is_not_heard_of_any_more_is_gone() {
        let (mut things, mut sky) = (ThrownThings::default(), Fake::default());
        let rocket = SaidThrown { flags: 0, vel: [40.0, 0.0, 0.0], ..lies(1, 10.0) };
        things.show(&mut sky, &[(FRIEND, 50, rocket)], ME, 1, 0.036);
        assert_eq!(sky.there[0].2, off(12.0));
        things.show(&mut sky, &[(FRIEND, UNHEARD_MS + 1, rocket)], ME, 40, 0.036);
        assert!(sky.there.is_empty());
        // Too far to be seen, it is not made.
        things.show(&mut sky, &[(FRIEND, 0, lies(2, 260.0))], ME, 41, 0.036);
        assert_eq!(sky.asked.len(), 1);
    }

    /// The title may make the object later, or not at all, or take it away.
    #[test]
    fn the_title_is_not_asked_for_ever() {
        let (mut things, mut sky) =
            (ThrownThings::default(), Fake { answers: Some(AskedFor::Later), ..Fake::default() });
        let one = [(FRIEND, 0, lies(1, 8.0))];
        things.show(&mut sky, &one, ME, 1, 0.036);
        let uid = sky.asked[0];
        assert!(uid & THROWN_UID != 0 && !things.made(uid ^ 1, 0x5000, 3), "another number");
        assert!(things.made(uid, 0x5000, 3) && !things.made(uid, 0x6000, 4), "once");
        sky.there.push((0x5000, 3, off(8.0)));
        things.show(&mut sky, &one, ME, 2, 0.036);
        assert_eq!(things.pictures().collect::<Vec<_>>(), [(FRIEND, 0x5000, 3)]);
        // The title takes it away: it is let be.
        sky.there.clear();
        (3..400).for_each(|tick| things.show(&mut sky, &one, ME, tick, 0.036));
        assert_eq!(sky.asked.len(), 1);
        // One it never makes is asked for three times.
        (400..2_000).for_each(|tick| things.show(&mut sky, &[(FRIEND, 0, lies(2, 9.0))], ME, tick, 0.036));
        assert_eq!(sky.asked.len(), 1 + usize::from(MADE_TRIES));
        // While its model is on the way it is asked for again at each update; nothing is there meanwhile.
        sky.answers = Some(AskedFor::Loads);
        (2_000..2_010).for_each(|tick| things.show(&mut sky, &[(FRIEND, 0, lies(3, 9.0))], ME, tick, 0.036));
        sky.answers = None;
        things.show(&mut sky, &[(FRIEND, 0, lies(3, 9.0))], ME, 2_010, 0.036);
        assert_eq!(sky.there.len(), 1);
        // One the title will not make, its model being there: three times as well, and not at each update.
        (sky.answers, sky.asked) = (Some(AskedFor::Refused), Vec::new());
        (3_000..3_020).for_each(|tick| things.show(&mut sky, &[(FRIEND, 0, lies(4, 9.0))], ME, tick, 0.036));
        assert_eq!(sky.asked.len(), 1);
        (3_020..9_000).for_each(|tick| things.show(&mut sky, &[(FRIEND, 0, lies(4, 9.0))], ME, tick, 0.036));
        assert_eq!(sky.asked.len(), usize::from(MADE_TRIES));
    }

    #[test]
    fn there_are_never_too_many_objects() {
        let (mut things, mut sky) = (ThrownThings::default(), Fake::default());
        let many: Vec<_> = (0..40u16).map(|i| (FRIEND + u32::from(i % 4), 0, lies(i + 1, f32::from(i)))).collect();
        (0..9).for_each(|tick| things.show(&mut sky, &many, ME, tick, 0.036));
        assert_eq!(sky.there.len(), SHOWN_MOST);
    }

    /// This player's in the title's list: theirs, and what the vehicle they drive fired.
    #[test]
    fn this_players_own_are_told_and_nobody_elses() {
        use super::fake_air::{is_over, sky, throws};
        use super::fake_title::{BASE, Kind, set_place, title};
        let mut t = title();
        sky(&mut t);
        let (me, friend, tank) = (t.player(ME), t.make(Kind::Ped, off(9.0)), t.make(Kind::Vehicle, ME));
        let word = |e, pool| title_word(BASE, &t.table, pool, e);
        let words = [word(me, t.table.ped_pool), word(tank, t.table.vehicle_pool)];
        let [mine, fired, theirs] = [1.0, 2.0, 3.0].map(|x| t.make(Kind::Object, off(x)));
        let first = throws(mine, words[0].unwrap(), 5);
        throws(fired, words[1].unwrap(), 6);
        throws(theirs, word(friend, t.table.ped_pool).unwrap(), 5);
        let mut things = ThrownThings::default();
        let mut look = |ms: u64| {
            things.note_own(&t.table, &all_that_flies(BASE, &t.table), words, ms);
            things.own.iter().map(|o| (o.object, o.id, o.at)).collect::<Vec<_>>()
        };
        assert_eq!(look(1_000), [(mine, 1, off(1.0)), (fired, 2, off(2.0))]);
        set_place(mine, off(1.5));
        assert_eq!(look(1_036), [(mine, 1, off(1.5)), (fired, 2, off(2.0))]);
        is_over(first);
        assert_eq!(look(1_072), [(fired, 2, off(2.0))]);
    }
}
