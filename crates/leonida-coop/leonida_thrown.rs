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
// Who throws is seen to: a player who draws back their arm is said to aim, and to fire as the arm goes ([`Throwing`]); the
// title says neither of who throws. Their character here turns to where they throw before that ([`faces_the_throw`]) and
// does what the title has one do that is told to shoot with such a thing in its hand. What it lets go goes at once
// (`leonida_air.rs`): the picture of the true one leaves its hand instead.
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
/// It has flown for some time already when it is heard of: it leaves the hand of their character, this near, and is on its
/// way within about this long.
const FROM_HAND_M: f32 = 6.0;
const FROM_HAND_S: f32 = 0.12;
/// Shown up to this far, so many at once.
const SHOWN_WITHIN_M: f32 = 200.0;
const SHOWN_MOST: usize = 24;
/// How long the title may take to have an object there, in updates, and how often it is asked for one.
const MADE_WITHIN: u64 = 120;
const MADE_TRIES: u8 = 3;
/// How many of one friend's may begin in a second: a grenade launcher fires five. Who gives what they have other numbers all
/// the time would have the title make and take away twelve at each picture.
const BEGUN_A_SECOND: usize = 8;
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

/// What began lately, whose and when.
#[derive(Debug, Default)]
struct Pace(Vec<(u32, u64)>);

impl Pace {
    /// Whether one more of player `peer`'s may begin now, of `most` in a second: then it does.
    fn may(&mut self, peer: u32, most: usize, now_ms: u64) -> bool {
        self.0.retain(|b| now_ms.saturating_sub(b.1) < 1_000);
        let may = self.0.iter().filter(|b| b.0 == peer).count() < most;
        if may {
            self.0.push((peer, now_ms));
        }
        may
    }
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
    weapon: u32,
    uid: u32,
    picture: Picture,
    /// Its turn has come, of all that its player threw ([`Pace`]).
    begun: bool,
    tries: u8,
    /// Where it is, and how far off that it is shown at first, and for how long it has been known.
    at: [f32; 3],
    from_hand: [f32; 3],
    known_s: f32,
}

impl TheirThrown {
    /// How much of the way back to the hand it is shown at now.
    fn towards_hand(&self) -> f32 {
        (-self.known_s / FROM_HAND_S).exp()
    }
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
    /// The hand of the character that stands for a friend.
    fn hand(&self, peer: u32) -> Option<[f32; 3]>;
}

#[derive(Default)]
struct ThrownThings {
    own: Vec<OwnThrown>,
    last_id: u16,
    theirs: Vec<TheirThrown>,
    last_uid: u32,
    pace: Pace,
    /// How long these are shown, in ms.
    shown_ms: u64,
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
                    // (A tank's shell leaves no hand.)
                    if Some(f.by) == words[0] {
                        LEFT_THE_HAND_MS.store(now_ms, Ordering::Relaxed);
                    }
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
        self.shown_ms += (dt_s * 1000.0) as u64;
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
                let flies = s.flags & THROWN_RESTS == 0;
                let hand = sky.hand(*peer).filter(|hand| flies && length(minus(*hand, at)) <= FROM_HAND_M);
                let from_hand = hand.map_or([0.0; 3], |hand| minus(hand, at));
                let one = TheirThrown { peer: *peer, id: s.id, weapon: s.weapon, uid, picture: Picture::Wanted, begun: false, tries: 0, at, from_hand, known_s: 0.0 };
                self.theirs.push(one);
                self.theirs.len() - 1
            });
            let room = self.theirs.iter().filter(|t| matches!(t.picture, Picture::Asked(_) | Picture::There { .. })).count();
            let t = &mut self.theirs[i];
            t.known_s += dt_s;
            if !t.begun && t.picture == Picture::Wanted && room < SHOWN_MOST {
                t.begun = self.pace.may(*peer, BEGUN_A_SECOND, self.shown_ms);
            }
            match t.picture {
                Picture::Wanted if !t.begun => {}
                Picture::Over => {}
                Picture::Asked(since) if tick.saturating_sub(since) < MADE_WITHIN => t.at = at,
                Picture::Asked(_) => t.picture = if t.tries < MADE_TRIES { Picture::Wanted } else { Picture::Over },
                Picture::Refused(until) if tick < until => {}
                Picture::Wanted | Picture::Refused(_) if room >= SHOWN_MOST => {}
                Picture::Wanted | Picture::Refused(_) => {
                    t.at = at;
                    let asked = sky.make(t.uid, s, along(at, t.from_hand, t.towards_hand()));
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
                    let shown = along(t.at, t.from_hand, t.towards_hand());
                    let lies = s.flags & THROWN_RESTS != 0;
                    if held && !lies {
                        sky.hold(object, false);
                    }
                    // It runs into nothing, the ground neither, and has its weight: where it truly is counts.
                    let truly_off = sky.at(object).is_none_or(|is| length(minus(is, shown)) > BACK_FROM_M);
                    if !lies || truly_off {
                        sky.place(object, shown, s.turn, vel);
                    }
                    let settled = lies && length(minus(shown, at)) < 0.001;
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

    /// The weapon of what player `peer` had there, if they had something.
    fn weapon_at(&self, peer: u32, at: [f32; 3]) -> Option<u32> {
        let off = |t: &TheirThrown| length(minus(t.at, at));
        let its = self.theirs.iter().filter(|t| t.peer == peer && t.weapon != 0 && off(t) <= BURST_M);
        its.min_by(|a, b| off(a).total_cmp(&off(b))).map(|t| t.weapon)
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

    fn hand(&self, peer: u32) -> Option<[f32; 3]> {
        let i = STAND_FOR.iter().position(|p| peer != 0 && p.load(Ordering::Acquire) == peer)?;
        let (base, rvas, character) = (self.0.base, self.0.rvas, STAND_FOR_THE_OTHERS[i].load(Ordering::Acquire));
        if character <= 0x10000 || !trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, character) {
            return None;
        }
        let place = |entity| trainer::read_entity_basis_and_pos(entity, rvas).map(|(_, _, _, p)| p);
        let is = place(character)?;
        let holds = held_weapon_object(base, rvas, character).and_then(place).filter(|h| length(minus(*h, is)) < 2.5);
        Some(holds.unwrap_or([is[0], is[1], is[2] + SHOULDER_M]))
    }
}

/// The hand that throws is about this high over a character's place, if it holds nothing by then.
const SHOULDER_M: f32 = 0.6;

/// When something of this player's was last seen leaving their hand (`hook_monotonic_ms`), 0 for never.
static LEFT_THE_HAND_MS: AtomicU64 = AtomicU64::new(0);

/// A thing to throw, as this player has it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum InHand {
    Nothing,
    Held,
    /// The arm is drawn back with it: it is in the title's list, and no more what the character holds.
    DrawnBack,
}

/// How this player throws, from one update to the next. The title says of nobody who throws that they aim, or that they
/// fire: the arm goes when the trigger is let go, and the thing leaves the hand some tenths of a second later.
#[derive(Clone, Copy, Debug)]
struct Throwing {
    pulled: bool,
    let_go_ms: u64,
    arm_goes_ms: u64,
    /// In a vehicle or not, and since when: getting in or out ends it, and what had left the hand before does not count.
    sits: bool,
    since_ms: u64,
}

/// What the others are to be told of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Throws {
    aims: bool,
    fires: bool,
}

/// The arm is said to go for this long, and they are said to look there for this long after it went, or after the thing
/// left the hand: the character needs it for the whole movement.
const ARM_GOES_MS: u64 = 200;
const LOOKS_THERE_MS: u64 = 900;
/// The trigger may be let go before the arm was drawn back: it is within this long, or nothing is thrown.
const DRAWN_BACK_WITHIN_MS: u64 = 500;

impl Throwing {
    const NONE: Self = Self { pulled: false, let_go_ms: 0, arm_goes_ms: 0, sits: false, since_ms: 0 };

    /// `pulls`, `aims`: the trigger, and the sight. `left_ms`: when one last left the hand.
    fn goes_on(&mut self, hand: InHand, pulls: bool, aims: bool, left_ms: u64, now_ms: u64) -> Throws {
        let within = |since: u64, ms: u64| since != 0 && now_ms.saturating_sub(since) < ms;
        let holds = hand != InHand::Nothing;
        if self.pulled && !pulls && holds {
            self.let_go_ms = now_ms;
        } else if pulls {
            self.let_go_ms = 0;
        }
        // (One that is held as before by then was not drawn back, or was put away again: the arm does not go for it.)
        if hand == InHand::DrawnBack && within(self.let_go_ms, DRAWN_BACK_WITHIN_MS) {
            (self.arm_goes_ms, self.let_go_ms) = (now_ms, 0);
        }
        self.pulled = pulls && (holds || self.pulled);
        // (Thrown some other way: it is out of the hand, so the arm went.)
        if within(left_ms, ARM_GOES_MS) && !within(self.arm_goes_ms, LOOKS_THERE_MS + ARM_GOES_MS) {
            self.arm_goes_ms = left_ms;
        }
        let looks = within(self.arm_goes_ms, LOOKS_THERE_MS) || within(left_ms, LOOKS_THERE_MS) && self.arm_goes_ms != 0;
        Throws { aims: holds && (pulls || aims) || looks, fires: within(self.arm_goes_ms, ARM_GOES_MS) }
    }
}

/// This player, at this update: `chosen` is the weapon they have chosen, `in_hand` whether it is in their hand, `sits`
/// whether they are in a vehicle, or getting into one. And whether a thing to throw is in the hand.
fn own_throw(
    base: u64,
    rvas: &RvaTable,
    ped: u64,
    (chosen, in_hand): (u32, bool),
    sits: bool,
    now_ms: u64,
) -> (Throws, bool) {
    static THROWING: Mutex<Throwing> = Mutex::new(Throwing::NONE);
    let mut throwing = THROWING.lock().unwrap_or_else(|e| e.into_inner());
    if throwing.sits != sits {
        *throwing = Throwing { sits, since_ms: now_ms, ..Throwing::NONE };
    }
    if !thrown_are_shared() || !is_to_throw(base, rvas, chosen) {
        *throwing = Throwing { sits, since_ms: throwing.since_ms, ..Throwing::NONE };
        return (Throws::default(), false);
    }
    let me = title_word(base, rvas, rvas.ped_pool, ped);
    let is_drawn_back = |(f, marks): &(Flies, u32)| Some(f.by) == me && marks & (IS_OUT | IS_OVER) == 0;
    let hand = if all_that_is_thrown(base, rvas).iter().any(is_drawn_back) {
        InHand::DrawnBack
    } else if in_hand {
        InHand::Held
    } else {
        InHand::Nothing
    };
    let holds = hand != InHand::Nothing;
    let left_ms = Some(LEFT_THE_HAND_MS.load(Ordering::Relaxed)).filter(|at| *at >= throwing.since_ms).unwrap_or(0);
    let was = throwing.arm_goes_ms;
    let throws = throwing.goes_on(hand, input_fire_held(), input_aim_held(), left_ms, now_ms);
    if throwing.arm_goes_ms != was {
        let how = if throwing.arm_goes_ms == left_ms { "it had left the hand" } else { "the trigger was let go" };
        tracing::info!(target: "leonida_coop::meter", "online: this player throws, as the others are told: {how}");
    }
    (throws, holds)
}

/// A bottle, a grenade, a charge.
fn is_to_throw(base: u64, rvas: &RvaTable, weapon: u32) -> bool {
    rvas.wep_group_thrown != 0 && weapon_group(base, rvas, weapon) == rvas.wep_group_thrown
}

/// The character `ped` of a friend who holds `weapon` and aims at `to`: with a thing to throw in its hand it is turned there
/// at once. (One that aims where it stands is left to the title, which turns it with a gun, and it stood there with its
/// back to where it threw.)
fn faces_the_throw(base: u64, rvas: &RvaTable, ped: u64, weapon: u32, to: [f32; 3], dt_s: f32) {
    if !thrown_are_shared() || !is_to_throw(base, rvas, weapon) {
        return;
    }
    let Some((_, _, _, is)) = trainer::read_entity_basis_and_pos(ped, rvas) else { return };
    let [x, y, _] = minus(to, is);
    if x.hypot(y) > 0.5 {
        let goes = read_entity_velocity_direct(base, rvas, ped).unwrap_or([0.0; 3]);
        move_coop_entity_smooth_3d(base, rvas, ped, rvas.ped_pool, is, (-x).atan2(y).to_degrees(), 0.0, 0.0, goes, dt_s);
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

/// With what player `peer`, who holds `held` by now, made the explosion they told of at `at`.
fn burst_with(peer: u32, at: [f32; 3], held: u32) -> u32 {
    thrown_things().as_ref().and_then(|t| t.weapon_at(peer, at)).unwrap_or(held)
}

/// The session is over.
fn forget_thrown(base: u64, rvas: &RvaTable) {
    PICTURED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    forget_who_is_without();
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
        hand: Option<[f32; 3]>,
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

        fn hand(&self, _: u32) -> Option<[f32; 3]> {
            self.hand
        }
    }

    /// A bottle at 18 m/s, heard of when it is two metres away already.
    #[test]
    fn it_leaves_the_hand_of_who_threw_it() {
        let hand = [ME[0] + 5.0, ME[1], ME[2] + 0.6];
        let mut shown = |known: Option<[f32; 3]>| {
            let (mut things, mut sky) = (ThrownThings::default(), Fake { hand: known, ..Fake::default() });
            let flies = |s: f32| SaidThrown {
                id: 1,
                flags: THROWN_FALLS,
                model: 0xB0,
                weapon: 5,
                pos: [hand[0] + 18.0 * s, hand[1], hand[2] + 3.0 * s - FALL_M_S2 * s * s / 2.0],
                vel: [18.0, 0.0, 3.0 - FALL_M_S2 * s],
                turn: [0.0; 3],
            };
            (0..30u64).map(|tick| {
                let s = 0.11 + 0.016 * tick as f32;
                things.show(&mut sky, &[(FRIEND, 0, flies(s))], ME, tick, 0.016);
                (length(minus(sky.there[0].2, hand)), length(minus(sky.there[0].2, flies(s).pos)))
            }).collect::<Vec<_>>()
        };
        let all = shown(Some(hand));
        assert!(all[1].0 < 1.0, "first seen {} m from the hand", all[1].0);
        assert!(all.windows(2).all(|w| w[1].0 > w[0].0 && w[1].0 - w[0].0 < 0.7), "on its way without a jump: {all:?}");
        assert!(all.last().unwrap().1 < 0.05, "and then where theirs is");
        // Whoever threw it is not here, or stands elsewhere by now: it is where it is.
        for known in [None, Some([hand[0] - 30.0, hand[1], hand[2]])] {
            assert!(shown(known).iter().all(|m| m.1 < 0.05));
        }
    }

    /// They look where they throw from when the arm is drawn back until the thing is well away, and the arm goes once.
    #[test]
    fn who_throws_is_said_to_aim_and_to_fire_as_the_arm_goes() {
        // Half a second of the trigger, let go at 1 500 ms; the thing leaves the hand at 1 800 and with it what is held.
        let (held, back, nothing) = (InHand::Held, InHand::DrawnBack, InHand::Nothing);
        let mut throwing = Throwing::NONE;
        let mut told = Vec::new();
        for now_ms in (1_000..4_000u64).step_by(16) {
            let (hand, left_ms) = match now_ms {
                ..1_100 => (held, 0),
                1_100..1_800 => (back, 0),
                _ => (nothing, 1_800),
            };
            told.push((now_ms, throwing.goes_on(hand, (1_016..1_500).contains(&now_ms), false, left_ms, now_ms)));
        }
        let span = |what: fn(&Throws) -> bool| {
            let all: Vec<u64> = told.iter().filter(|t| what(&t.1)).map(|t| t.0).collect();
            (all[0], *all.last().unwrap(), all.len() as u64 * 16)
        };
        let (from, until, whole) = span(|t| t.aims);
        assert!(from < 1_040 && (2_600..2_750).contains(&until) && whole > until - from, "{from} {until} {whole}");
        let (from, until, whole) = span(|t| t.fires);
        assert!((1_496..1_530).contains(&from) && until < 1_750 && whole > until - from, "once: {from} {until} {whole}");
        // With the sight up they aim for as long as that is; one that was thrown in a way not seen here is told too.
        let mut throwing = Throwing::NONE;
        assert_eq!(throwing.goes_on(held, false, true, 0, 5_000), Throws { aims: true, fires: false });
        assert_eq!(throwing.goes_on(held, false, false, 0, 5_016), Throws::default());
        assert_eq!(throwing.goes_on(nothing, false, false, 5_030, 5_032), Throws { aims: true, fires: true });
        assert_eq!(throwing.goes_on(nothing, false, false, 5_030, 5_300), Throws { aims: true, fires: false });
        assert_eq!(throwing.goes_on(nothing, false, false, 5_030, 7_000), Throws::default());
        // The trigger of something else, let go with a grenade in the hand by then, throws nothing.
        let mut throwing = Throwing::NONE;
        assert_eq!(throwing.goes_on(nothing, true, false, 0, 9_000), Throws::default());
        assert_eq!(throwing.goes_on(held, false, false, 0, 9_016), Throws::default());
    }

    /// The arm is drawn back, and they think better of it: the bottle is in the hand as before when the trigger is let go.
    /// The others saw them throw, and nothing flew.
    #[test]
    fn who_does_not_throw_after_all_has_no_arm_that_goes() {
        let (held, back, nothing) = (InHand::Held, InHand::DrawnBack, InHand::Nothing);
        let mut throwing = Throwing::NONE;
        let mut plays = |from: u64, until: u64, hand, pulls, left_ms| {
            let at = |ms| throwing.goes_on(hand, pulls, false, left_ms, ms);
            (from..until).step_by(16).map(at).filter(|t| t.fires).count()
        };
        let drawn = plays(1_000, 1_100, held, true, 0) + plays(1_100, 1_500, back, true, 0);
        let put_away = plays(1_500, 1_600, held, true, 0) + plays(1_600, 3_000, held, false, 0);
        assert_eq!((drawn, put_away), (0, 0));
        // Then a short pull: let go before the arm is back, which it is a moment later, and the bottle flies.
        let short = plays(3_000, 3_050, held, true, 0) + plays(3_050, 3_150, held, false, 0);
        let thrown = plays(3_150, 3_450, back, false, 0);
        assert_eq!(short, 0);
        assert!((11..=14).contains(&thrown), "{thrown} updates");
        assert_eq!(plays(3_450, 5_000, nothing, false, 3_450), 0, "once");
    }

    pub(super) const BOTTLE: u32 = 0xB077;
    pub(super) const PISTOL: u32 = 0x6370;
    /// What shoots smoke.
    const SMOKE_GUN: u32 = 0x5304;

    /// A table with these three weapons in it: the title's group of each, and the kind of its harm.
    pub(super) fn with_weapons(table: &RvaTable) -> RvaTable {
        const THROWN: u32 = 0x5C4C_5883;
        static ALL: OnceLock<[usize; 3]> = OnceLock::new();
        extern "system" fn info(hash: u32) -> u64 {
            [BOTTLE, PISTOL, SMOKE_GUN].iter().position(|w| *w == hash).map_or(0, |i| ALL.get().unwrap()[i] as u64)
        }
        ALL.get_or_init(|| {
            [(THROWN, 8u32), (0x1111, 4), (0x2222, 15)].map(|(group, harm)| {
                let block = |words: usize| Box::leak(vec![0u64; words].into_boxed_slice());
                let (info, of, modes, mode, does) = (block(0x24), block(8), block(1), block(3), block(4));
                of[0x28 / 8] = u64::from(group) << 32;
                does[3] = u64::from(harm) << 32;
                mode[2] = does.as_ptr() as u64;
                modes[0] = mode.as_ptr() as u64;
                (info[0x10 / 8], info[0x110 / 8], info[0x118 / 8]) = (of.as_ptr() as u64, modes.as_ptr() as u64, 1);
                info.as_ptr() as usize
            })
        });
        let base = super::fake_title::BASE;
        RvaTable { fn_get_weapon_info: info as *const () as u64 - base, wep_group_thrown: THROWN, ..table.clone() }
    }

    /// The character of a friend who throws a bottle: it does the throwing too, and nothing of its own bursts here.
    #[test]
    fn a_character_throws_with_its_player_and_its_own_bottle_bursts_nowhere() {
        use super::fake_air::{sky, throws};
        use super::fake_title::{BASE, Kind, title};
        let mut t = title();
        sky(&mut t);
        let table = with_weapons(&t.table);
        let fires = |weapon| flags_for_character(BASE, &table, crate::coop::ACT_FIRE, weapon) & crate::coop::ACT_FIRE != 0;
        assert_eq!([BOTTLE, PISTOL, SMOKE_GUN].map(fires), [true, false, false]);
        let (_, friend) = (t.player(ME), t.make(Kind::Ped, off(60.0)));
        note_who_stands_for_the_others([(FRIEND, friend)].into_iter());
        let word = title_word(BASE, &table, table.ped_pool, friend).unwrap();
        let [bottle, stone] = [BOTTLE, PISTOL].map(|weapon| {
            let object = t.make(Kind::Object, off(59.0));
            throws(object, word, weapon);
            object
        });
        step_the_air(BASE, &table, ME, 1_000);
        assert_eq!(t.deleted(), [bottle], "at once, though its player's is not shown yet");
        assert!(t.live(stone));
        note_who_stands_for_the_others(std::iter::empty());
        THEIRS_IN_THE_AIR.lock().unwrap().clear();
    }

    /// It stood there with its back to where it threw: the title turns one that aims a gun, and it was left to the title.
    #[test]
    fn a_character_turns_to_where_its_player_throws_before_the_arm_goes() {
        use super::fake_title::{BASE, Kind, title, turn_to};
        let t = title();
        let table = with_weapons(&t.table);
        let friend = t.make(Kind::Ped, off(10.0));
        let looks = || {
            let (r, f, u, _) = trainer::read_entity_basis_and_pos(friend, &table).unwrap();
            extract_yaw_pitch_roll_from_basis(r, f, u).0
        };
        // Headings grow counter-clockwise from +Y: 12 m to their west is at 90 degrees.
        for (was, to, is_to_look) in [(0.0, off(-2.0), 90.0), (-100.0, off(-2.0), 90.0), (80.0, [ME[0] + 10.0, ME[1] - 9.0, ME[2] + 4.0], 180.0)] {
            turn_to(friend, was, 0.0, 0.0);
            faces_the_throw(BASE, &table, friend, PISTOL, to, 0.016);
            assert!(menyoo_mp_proto::shortest_angle_delta_deg(looks(), was).abs() < 0.1, "with a gun it is the title's");
            (0..16).for_each(|_| faces_the_throw(BASE, &table, friend, BOTTLE, to, 0.016));
            let off_deg = menyoo_mp_proto::shortest_angle_delta_deg(looks(), is_to_look).abs();
            assert!(off_deg < 8.0, "a quarter of a second later {off_deg} degrees off");
        }
        assert!(length(minus(super::fake_title::place(friend), off(10.0))) < 0.01, "where it stands");
    }

    /// This player with a bottle that is drawn back: the title has it in its list and no more in the hand.
    #[test]
    fn a_player_who_throws_is_told_of_as_one() {
        use super::fake_air::{draws_back, is_over, sky};
        use super::fake_title::{BASE, Kind, title};
        let mut t = title();
        sky(&mut t);
        let table = with_weapons(&t.table);
        let (me, friend) = (t.player(ME), t.make(Kind::Ped, off(9.0)));
        let word = |ped| title_word(BASE, &table, table.ped_pool, ped).unwrap();
        let trigger = |held: u32| BRIDGE.pad_rt_u8.store(held, Ordering::Relaxed);
        LEFT_THE_HAND_MS.store(0, Ordering::Relaxed);
        let own = |weapon, in_hand, now_ms| own_throw(BASE, &table, me, (weapon, in_hand), false, now_ms);
        assert_eq!(own(BOTTLE, false, 1_000), (Throws::default(), false));
        draws_back(t.make(Kind::Object, off(9.0)), word(friend), BOTTLE);
        assert!(!own(BOTTLE, false, 1_016).1, "that one is a friend's");
        let mine = draws_back(t.make(Kind::Object, ME), word(me), BOTTLE);
        trigger(255);
        assert_eq!(own(PISTOL, true, 1_032), (Throws::default(), false), "a gun is told of as before");
        assert_eq!(own(BOTTLE, false, 1_048), (Throws { aims: true, fires: false }, true));
        trigger(0);
        assert_eq!(own(BOTTLE, false, 1_064), (Throws { aims: true, fires: true }, true));
        is_over(mine);
        assert_eq!(own(BOTTLE, false, 1_500), (Throws { aims: true, fires: false }, false));
        assert_eq!(own(BOTTLE, false, 2_500), (Throws::default(), false));
        // They get into a car right after another throw: they look nowhere from there, and do not once they are out again.
        let flew = |at: u64| LEFT_THE_HAND_MS.store(at, Ordering::Relaxed);
        flew(3_000);
        assert_eq!(own(BOTTLE, false, 3_016).0, Throws { aims: true, fires: true });
        let sits = |now_ms| own_throw(BASE, &table, me, (BOTTLE, false), true, now_ms).0;
        assert_eq!([3_032, 3_300].map(sits), [Throws::default(); 2]);
        assert_eq!(own(BOTTLE, false, 3_316).0, Throws::default());
        // One thrown from the seat is told.
        assert_eq!(sits(4_000), Throws::default());
        flew(4_100);
        assert_eq!(sits(4_116), Throws { aims: true, fires: true });
        flew(0);
        own(PISTOL, false, 9_000);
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
        assert_eq!((things.weapon_at(FRIEND, off(12.3)), things.weapon_at(FRIEND, off(60.0))), (Some(5), None));
        assert_eq!(things.weapon_at(9, off(12.3)), None);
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

    /// Who says at every update that all they threw are others: a few a second are made. One who fires a grenade launcher as
    /// fast as it goes has every one shown, and so has a friend beside the first.
    #[test]
    fn one_player_does_not_have_the_title_make_things_all_the_time() {
        const SECONDS: u64 = 4;
        let (mut things, mut sky) = (ThrownThings::default(), Fake::default());
        for tick in 0..SECONDS * 60 {
            let new = |i: u16| (FRIEND, 0, lies((tick as u16 * 12 + i) % 60_000 + 1, f32::from(i)));
            let friends = (FRIEND + 1, 0, lies(1 + (tick / 12) as u16, 30.0));
            let said: Vec<_> = (0..12).map(new).chain([friends]).collect();
            things.show(&mut sky, &said, ME, tick, 1.0 / 60.0);
        }
        let theirs = SECONDS as usize * 60 / 12;
        assert!((theirs + 8..=theirs + 8 * (SECONDS as usize + 1)).contains(&sky.asked.len()), "{} made", sky.asked.len());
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
        LEFT_THE_HAND_MS.store(0, Ordering::Relaxed);
        assert_eq!(look(1_000), [(mine, 1, off(1.0)), (fired, 2, off(2.0))]);
        assert_eq!(LEFT_THE_HAND_MS.load(Ordering::Relaxed), 1_000);
        set_place(mine, off(1.5));
        assert_eq!(look(1_036), [(mine, 1, off(1.5)), (fired, 2, off(2.0))]);
        is_over(first);
        assert_eq!(look(1_072), [(fired, 2, off(2.0))]);
        throws(t.make(Kind::Object, off(4.0)), words[1].unwrap(), 6);
        assert_eq!((look(1_108).len(), LEFT_THE_HAND_MS.load(Ordering::Relaxed)), (2, 1_000), "a shell leaves no hand");
        LEFT_THE_HAND_MS.store(0, Ordering::Relaxed);
    }
}
