// The fires a player's bottle leaves on the ground, as the others see them: included into `hook.rs`. Written for Leonida.
//
// The title lights them by itself where an explosion of that kind touches the ground, in each game on its own: how many
// there are, where, whether they spread and when they go out was another story on every PC, and one of them may have had
// none. So the fires of who threw it are the ones that count ([`Flames::own`]): all of them are said, again and again,
// and in the others' games there is one where theirs is, lit by the title's own call as a script lights one, and it is
// put out when theirs goes out. One the title has already lit there itself is left to stand for it, and what the bottle's
// burst lights here stays as long as anything of theirs burns around it: most of a bottle's flames are over within a
// second, two or three go on. Who joins late hears of those that still burn.
//
// It burns whoever stands in it, by that game's own title: a player is hurt by the flames they see and by no others
// (`leonida_blasts.rs`). Where the players leave each other alone, a friend's flames do nothing to this one
// ([`Flames::shield`]).
//
// `LEONIDA_ONLINE_FLAMES=0`: each game has its own, as before.

use menyoo_mp_proto::burns::Fire as SaidFire;

fn flames_are_shared() -> bool {
    static SHARED: OnceLock<bool> = OnceLock::new();
    *SHARED.get_or_init(|| std::env::var("LEONIDA_ONLINE_FLAMES").map_or(true, |v| !matches!(v.trim(), "0" | "off")))
}

/// The title's list of the fires on the ground: where they are kept, which places are taken, how many there are.
const LIST_TAKEN: u64 = 0x08;
const LIST_PLACES: u64 = 0x20;
const PLACES_MOST: u32 = 4_096;
/// In one of them: where it burns, what it burns on if that is a thing and not the ground, who lit it, its number if a
/// script did, and its marks. (Not by its kind, at 0xC4: the ground's own are 6 and 10.)
const FIRE_EACH: u64 = 0x250;
const FIRE_AT: u64 = 0x20;
const FIRE_ON: u64 = 0x90;
const FIRE_BY: u64 = 0xA0;
const FIRE_NUMBER: u64 = 0x110;
const FIRE_MARKS: u64 = 0x124;
const BURNS: u32 = 1;
const A_SCRIPTS: u32 = 1 << 2;
/// Nobody, for who lit it.
const NOBODY: u32 = 0x1_FFFF;

/// How often the fires are looked at.
const LOOKED_AT_MS: u64 = 33;
/// Two fires this near stand for each other, and one that begins this near one of a player's spread from it.
const SAME_FIRE_M: f32 = 1.0;
const SPREAD_M: f32 = 3.0;
/// This far from an explosion of a player's and this long after it a fire nobody owns is of that explosion.
const LEFT_BY_BLAST_M: f32 = 9.0;
const LEFT_BY_BLAST_MS: u64 = 4_000;
/// A friend's fire is lit here at once, but for this long after a burst of theirs there: the title lights its own then.
const BURST_LIGHTS_MS: u64 = 350;
/// One that was lit burns for this long at least, though theirs is out by then: they had seen it too.
const LEAST_MS: u64 = 1_000;
/// How long one is given to burn, in seconds. It is put out before that, or lit again. (The title burns what lies there
/// if it is given no time, and a street has nothing to burn: with the one second it was given here it went out and was lit
/// again without end.)
const LIT_FOR_S: f32 = 30.0;
/// One here with none of theirs this near any more is put out after this long.
const POOL_M: f32 = 6.0;
const OUT_AFTER_MS: u64 = 1_200;
/// What spread here from theirs, and by nobody's hand, is known by where theirs burned within this long.
const SPREAD_FROM_MS: u64 = 20_000;
const SPREAD_FROM_MOST: usize = 256;
/// The nearest to the player are lit, up to this far (the title lights none beyond a hundred metres), a few at a time.
const LIT_WITHIN_M: f32 = 90.0;
const LEFT_BEYOND_M: f32 = 130.0;
const LIT_AT_ONCE: usize = 12;
const LIT_MOST: usize = 96;
/// One that the title does not keep is lit again this much later, so many times.
const AGAIN_AFTER_MS: u64 = 1_500;
const AGAIN_MOST: u8 = 4;
/// From this near a friend's flames do something.
const BURNS_WITHIN_M: f32 = 12.0;

/// A fire the title has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FireHere {
    place: u32,
    /// Where the title keeps it.
    kept: u64,
    at: [f32; 3],
    by: u32,
    number: Option<u32>,
    /// The title's word for what it burns on, if that is not the ground: it goes with it, and is its owner's to say.
    on: Option<u32>,
}

/// All that burn. Read, and nothing else.
fn fires_here(base: u64, rvas: &RvaTable) -> Vec<FireHere> {
    let list = rvas.leonida_rva("ground_fires");
    if list == 0 {
        return Vec::new();
    }
    let mut reader = trainer::FastSafeReader::new();
    let (Some(first), Some(taken), Some(places)) = (
        reader.read::<u64>((base + list) as usize).filter(|p| *p > 0x10000),
        reader.read::<u64>((base + list + LIST_TAKEN) as usize).filter(|p| *p > 0x10000),
        reader.read::<u32>((base + list + LIST_PLACES) as usize).filter(|n| (1..=PLACES_MOST).contains(n)),
    ) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for word in 0..places.div_ceil(32) {
        let mut bits = reader.read::<u32>((taken + u64::from(word) * 4) as usize).unwrap_or(0);
        while bits != 0 {
            let place = word * 32 + bits.trailing_zeros();
            bits &= bits - 1;
            let kept = first + u64::from(place) * FIRE_EACH;
            let marks = reader.read::<u32>((kept + FIRE_MARKS) as usize).unwrap_or(0);
            let Some(at) = reader.read::<[f32; 3]>((kept + FIRE_AT) as usize) else { continue };
            let Some(on) = reader.read::<u32>((kept + FIRE_ON) as usize) else { continue };
            if place >= places || marks & BURNS == 0 || !at.iter().all(|c| c.is_finite()) || length(at) < 1.0 {
                continue;
            }
            let number = reader.read::<u32>((kept + FIRE_NUMBER) as usize).filter(|_| marks & A_SCRIPTS != 0);
            let by = reader.read::<u32>((kept + FIRE_BY) as usize).unwrap_or(NOBODY);
            all.push(FireHere { place, kept, at, by, number, on: Some(on).filter(|on| on & NOBODY != NOBODY) });
        }
    }
    all
}

/// The title's word for an entity, as its fires keep who lit them.
fn title_word(base: u64, rvas: &RvaTable, pool_rva: u64, entity: u64) -> Option<u32> {
    if entity <= 0x10000 || !trainer::is_entity_live_in_pool(base, rvas, pool_rva, entity) {
        return None;
    }
    let mut reader = trainer::FastSafeReader::new();
    let pool = reader.read::<u64>((base + pool_rva) as usize)?;
    let first = reader.read::<u64>((pool + rvas.pool_storage) as usize)?;
    let each = u64::from(reader.read::<u32>((pool + rvas.pool_elem_size) as usize)?);
    let marks = reader.read::<u64>((pool + rvas.pool_flags) as usize)?;
    let place = (entity - first) / each;
    let mark = reader.read::<u32>((marks + place * 4) as usize)?;
    let kind = u32::from(reader.read::<u8>((entity + 0x30) as usize)?) & 0x1F;
    Some(kind << 17 | place as u32 & 0x1_FFFF | mark << 5 & 0xFFC0_0000)
}

/// What the title is given to light one.
#[repr(C, align(16))]
struct NewFire {
    at: [f32; 4],
    on: u64,
    bone: i32,
    begins: f32,
    lives: f32,
    burns_s: f32,
    kind: u32,
    strength: f32,
    lasts: f32,
    marks: u32,
    _rest: [u32; 2],
}

/// Lights one on the ground at `at`, as the title's scripts do, and gives its number.
fn light_a_fire(base: u64, rvas: &RvaTable, at: [f32; 3]) -> Option<u32> {
    light_a_fire_on(base, rvas, at, 0)
}

/// The same on an entity, wherever that is (0: on the ground).
fn light_a_fire_on(base: u64, rvas: &RvaTable, at: [f32; 3], on: u64) -> Option<u32> {
    let light = rvas.leonida_rva("light_ground_fire");
    if light == 0 {
        return None;
    }
    let new = NewFire {
        at: [at[0], at[1], at[2], 0.0],
        on,
        bone: -1,
        begins: 0.0,
        lives: 1.0,
        burns_s: if on == 0 { LIT_FOR_S } else { 1.0 },
        kind: 0,
        strength: -1.0,
        lasts: -1.0,
        marks: 0,
        _rest: [0; 2],
    };
    // SAFETY: the title's own call below its script command, on its script thread, with what that command gives it.
    let light: extern "system" fn(*const NewFire) -> i32 = unsafe { std::mem::transmute((base + light) as usize) };
    u32::try_from(light(&new)).ok()
}

/// Puts out the one a script, or this, had lit.
fn put_out(base: u64, rvas: &RvaTable, number: u32) {
    let out = rvas.leonida_rva("put_out_ground_fire");
    if out != 0 {
        // SAFETY: the title's own call; it looks for the number and does nothing if it is not there.
        let out: extern "system" fn(u32) = unsafe { std::mem::transmute((base + out) as usize) };
        out(number);
    }
}

/// Puts out one the title lit, that is still there.
fn put_out_here(base: u64, rvas: &RvaTable, fire: &FireHere) {
    let end = rvas.leonida_rva("end_ground_fire");
    if end != 0 {
        // SAFETY: the title's own call, on a fire of its list that burns.
        let end: extern "system" fn(u64) = unsafe { std::mem::transmute((base + end) as usize) };
        end(fire.kept);
    }
}

/// One of this player's, as the others know it.
#[derive(Clone, Copy, Debug)]
struct OwnFire {
    id: u16,
    place: u32,
    at: [f32; 3],
}

/// One of a friend's, and what stands for it here.
#[derive(Clone, Copy, Debug)]
struct TheirFire {
    peer: u32,
    id: u16,
    at: [f32; 3],
    number: Option<u32>,
    lit_ms: u64,
    tries: u8,
    /// Theirs is out: this one goes on for its least time.
    is_out: bool,
}

#[derive(Default)]
struct Flames {
    own: Vec<OwnFire>,
    last_id: u16,
    theirs: Vec<TheirFire>,
    /// Explosions of this player's, and of the others' that were made here: where and when.
    blasts: Vec<([f32; 3], u64)>,
    bursts: Vec<([f32; 3], u64)>,
    /// Fires here of a friend's explosion that are not among theirs: which, and since when.
    extra: Vec<(u32, [f32; 3], u64)>,
    /// Where theirs burned, and when last.
    burned: Vec<([f32; 3], u64)>,
    looked_ms: u64,
    /// What this player and their vehicle are spared from for a friend's flames: whom, its number, and what was added.
    spared: [(u64, u32, u32); 2],
    /// The friends who burn (`leonida_alight.rs`).
    alight: Vec<Alight>,
    after_fire: Vec<AfterFire>,
    /// The smoke and the gas (`leonida_smoke.rs`).
    clouds: Clouds,
}

static FLAMES: Mutex<Option<Flames>> = Mutex::new(None);

/// Another player, for this: their number, the character that stands for them, and whether they may hurt this one.
#[derive(Clone, Copy, Debug)]
struct FlamesOf {
    peer: u32,
    character: u64,
    may_burn_me: bool,
    /// They were knocked down, or are dead.
    lies: bool,
}

/// What an update of the session knows.
struct FlamesNow<'a> {
    /// This player's character, and the vehicle they drive (0: none).
    me: [u64; 2],
    at: [f32; 3],
    /// Those of the others whose character is here.
    others: &'a [FlamesOf],
    /// Whether one who is not may hurt this player.
    may_burn_me: bool,
    now_ms: u64,
}

fn apart_m(a: [f32; 3], b: [f32; 3]) -> f32 {
    length(minus(a, b))
}

/// An explosion of this player's: the fires around it are theirs, whoever the title says lit them.
fn note_a_blast_of_mine(at: [f32; 3], now_ms: u64) {
    let mut flames = FLAMES.lock().unwrap_or_else(|e| e.into_inner());
    let blasts = &mut flames.get_or_insert_default().blasts;
    if blasts.len() >= 16 {
        blasts.remove(0);
    }
    blasts.push((at, now_ms));
}

/// One of a friend's is about to be made here.
fn note_a_blast_of_theirs(at: [f32; 3], now_ms: u64) {
    let mut flames = FLAMES.lock().unwrap_or_else(|e| e.into_inner());
    let bursts = &mut flames.get_or_insert_default().bursts;
    bursts.retain(|b| now_ms.saturating_sub(b.1) < BURST_LIGHTS_MS);
    if bursts.len() < 16 {
        bursts.push((at, now_ms));
    }
}

impl Flames {
    /// Those of `here` that are this player's: lit by them, or by nobody where their explosion was or beside one of
    /// theirs that burns already.
    fn note_own(&mut self, here: &[FireHere], me: Option<u32>, now_ms: u64) {
        self.blasts.retain(|b| now_ms.saturating_sub(b.1) <= LEFT_BY_BLAST_MS);
        let lit_here = |f: &FireHere| f.number.is_some() && self.theirs.iter().any(|t| t.number == f.number);
        let known = |f: &FireHere| self.own.iter().any(|o| o.place == f.place && apart_m(o.at, f.at) < 0.5);
        let ours = |f: &FireHere| {
            f.by == me.unwrap_or(NOBODY) && me.is_some()
                || f.by & NOBODY == NOBODY
                    && (known(f)
                        || self.blasts.iter().any(|b| apart_m(b.0, f.at) <= LEFT_BY_BLAST_M)
                        || self.own.iter().any(|o| apart_m(o.at, f.at) <= SPREAD_M))
        };
        let mut now: Vec<OwnFire> = Vec::new();
        for f in here.iter().filter(|f| !lit_here(f) && ours(f)).take(menyoo_mp_proto::burns::MAX_FIRES) {
            let same = self.own.iter().find(|o| o.place == f.place && apart_m(o.at, f.at) < 0.5);
            let id = same.map_or_else(
                || {
                    self.last_id = self.last_id.wrapping_add(1).max(1);
                    self.last_id
                },
                |o| o.id,
            );
            now.push(OwnFire { id, place: f.place, at: f.at });
        }
        self.own = now;
    }

    /// What the friends say of theirs. The numbers of those to be put out.
    fn hear(&mut self, said: &[(u32, Vec<SaidFire>)], now_ms: u64) -> Vec<u32> {
        let mut out = Vec::new();
        self.theirs.retain_mut(|t| {
            t.is_out = !said.iter().any(|(peer, all)| *peer == t.peer && all.iter().any(|f| f.id == t.id && apart_m(f.pos, t.at) < 0.5));
            let stays = !t.is_out || t.number.is_some() && now_ms.saturating_sub(t.lit_ms) < LEAST_MS;
            if !stays {
                out.extend(t.number);
            }
            stays
        });
        for (peer, all) in said {
            for f in all {
                if self.theirs.iter().all(|t| (t.peer, t.id) != (*peer, f.id)) {
                    self.theirs.push(TheirFire {
                        peer: *peer,
                        id: f.id,
                        at: f.pos,
                        number: None,
                        lit_ms: 0,
                        tries: 0,
                        is_out: false,
                    });
                }
            }
        }
        out
    }

    /// Lights what is missing here, the nearest to `me` first.
    fn show(&mut self, base: u64, rvas: &RvaTable, here: &[FireHere], me: [f32; 3], now_ms: u64) {
        let mut out = Vec::new();
        let lit = self.theirs.iter().filter(|t| t.number.is_some()).count();
        for t in &mut self.theirs {
            if t.number.is_some() {
                if apart_m(t.at, me) > LEFT_BEYOND_M {
                    out.extend(t.number.take());
                    (t.lit_ms, t.tries) = (0, 0);
                } else if here.iter().all(|f| f.number != t.number) && now_ms.saturating_sub(t.lit_ms) >= AGAIN_AFTER_MS {
                    // The title let it go: it is lit again below, not for ever.
                    t.number = None;
                }
            }
        }
        out.into_iter().for_each(|n| put_out(base, rvas, n));
        let bursts = &self.bursts;
        let still_lights = |at| bursts.iter().any(|b| now_ms.saturating_sub(b.1) < BURST_LIGHTS_MS && apart_m(b.0, at) <= LEFT_BY_BLAST_M);
        let missing = |t: &TheirFire| {
            t.number.is_none()
                && !t.is_out
                && t.tries < AGAIN_MOST
                && (t.lit_ms == 0 || now_ms.saturating_sub(t.lit_ms) >= AGAIN_AFTER_MS)
                && !still_lights(t.at)
                && apart_m(t.at, me) <= LIT_WITHIN_M
                && here.iter().all(|f| apart_m(f.at, t.at) > SAME_FIRE_M)
        };
        let mut all: Vec<usize> = (0..self.theirs.len()).filter(|i| missing(&self.theirs[*i])).collect();
        all.sort_by(|a, b| apart_m(self.theirs[*a].at, me).total_cmp(&apart_m(self.theirs[*b].at, me)));
        for i in all.into_iter().take(LIT_AT_ONCE.min(LIT_MOST.saturating_sub(lit))) {
            let t = &mut self.theirs[i];
            (t.number, t.lit_ms, t.tries) = (light_a_fire(base, rvas, t.at), now_ms, t.tries + 1);
        }
    }

    /// Of the fires a friend's explosion lit here, puts out those with nothing of the friend's around them. `them`: the
    /// friends who speak of theirs, by the title's word for their character.
    fn put_out_extra(&mut self, base: u64, rvas: &RvaTable, here: &[FireHere], them: &[(u32, u32)], now_ms: u64) {
        self.burned.retain(|b| now_ms.saturating_sub(b.1) < SPREAD_FROM_MS);
        for t in self.theirs.iter().filter(|t| !t.is_out) {
            if let Some(known) = self.burned.iter_mut().find(|b| apart_m(b.0, t.at) < 0.5) {
                known.1 = now_ms;
            } else if self.burned.len() < SPREAD_FROM_MOST {
                self.burned.push((t.at, now_ms));
            }
        }
        let (theirs, own, burned) = (&self.theirs, &self.own, &self.burned);
        let spread = |f: &FireHere| {
            f.by & NOBODY == NOBODY
                && own.iter().all(|o| o.place != f.place)
                && burned.iter().any(|b| apart_m(b.0, f.at) <= POOL_M)
                && theirs.iter().all(|t| apart_m(t.at, f.at) > POOL_M)
        };
        let extra = |f: &&FireHere| {
            f.number.is_none()
                && (spread(f) || them.iter().any(|(peer, word)| {
                    *word == f.by && theirs.iter().all(|t| t.peer != *peer || apart_m(t.at, f.at) > POOL_M)
                }))
        };
        let mut now = Vec::new();
        for f in here.iter().filter(extra) {
            let since = self.extra.iter().find(|e| e.0 == f.place && apart_m(e.1, f.at) < 0.5).map_or(now_ms, |e| e.2);
            if now_ms.saturating_sub(since) >= OUT_AFTER_MS {
                put_out_here(base, rvas, f);
            } else {
                now.push((f.place, f.at, since));
            }
        }
        self.extra = now;
    }

    /// Where the players leave each other alone a friend's flames do nothing to this player, nor to what they drive.
    /// `words`: the title's for the character of each of `now.others`.
    fn shield(&mut self, base: u64, rvas: &RvaTable, here: &[FireHere], words: &[Option<u32>], now: &FlamesNow) {
        const FLAMES_AND_SMOKE: u32 = 1 << 1 | 1 << 9;
        let near = |p: [f32; 3]| apart_m(p, now.at) <= BURNS_WITHIN_M;
        let safe = |peer: u32| !now.others.iter().find(|o| o.peer == peer).map_or(now.may_burn_me, |o| o.may_burn_me);
        let lit_by_safe = |by: u32| words.iter().zip(now.others).any(|(w, o)| *w == Some(by) && !o.may_burn_me);
        let burns = self.theirs.iter().any(|t| near(t.at) && safe(t.peer))
            || self.alight.iter().any(|a| near(a.at) && matches!(a.who, Who::Player(peer) if safe(peer)))
            || self.clouds.theirs.iter().any(|c| near(c.at) && safe(c.peer))
            || here.iter().any(|f| near(f.at) && lit_by_safe(f.by));
        for (kept, entity) in self.spared.iter_mut().zip(now.me) {
            let number = entity_number(rvas, entity);
            if (kept.0, kept.1) != (entity, number) || !burns {
                let was = std::mem::take(kept);
                if was.2 != 0 && still_stands(base, rvas, was.0, was.1) {
                    set_spared(base, rvas, was.0, was.2, false);
                }
            }
            if burns && number != 0 {
                let has = proofs_of(base, rvas, number)
                    .and_then(|comp| trainer::safe_read::<u32>((comp + 0x10) as usize))
                    .unwrap_or(0);
                let on = FLAMES_AND_SMOKE & !has;
                set_spared(base, rvas, entity, on, true);
                *kept = (entity, number, kept.2 | on);
            }
        }
    }
}

fn set_spared(base: u64, rvas: &RvaTable, entity: u64, bits: u32, on: bool) {
    if bits == 0 || rvas.fn_set_damage_proof_comp_flag == 0 || rvas.fn_get_or_create_damage_proof_comp == 0 {
        return;
    }
    // SAFETY: the title's own calls, as `call_damage_proof` makes them.
    let (get_or_create, set): (extern "system" fn(u64) -> u64, extern "system" fn(u64, u32, u8)) = unsafe {
        (
            std::mem::transmute((base + rvas.fn_get_or_create_damage_proof_comp) as usize),
            std::mem::transmute((base + rvas.fn_set_damage_proof_comp_flag) as usize),
        )
    };
    let comp = get_or_create(entity);
    if comp > 0x10000 {
        (0..32u32).filter(|bit| bits & (1 << bit) != 0).for_each(|bit| set(comp, bit, u8::from(on)));
    }
}

/// Once an update of a session.
fn step_flames(base: u64, rvas: &RvaTable, now: &FlamesNow) {
    let now_ms = now.now_ms;
    let (on_the_ground, on_players) = (flames_are_shared(), burning_is_shared());
    if !(on_the_ground || on_players) || rvas.leonida_rva("ground_fires") == 0 {
        return;
    }
    let mut flames = FLAMES.lock().unwrap_or_else(|e| e.into_inner());
    let flames = flames.get_or_insert_default();
    if now_ms.saturating_sub(flames.looked_ms) < LOOKED_AT_MS {
        return;
    }
    flames.looked_ms = now_ms;
    let (here, on_things): (Vec<_>, Vec<_>) = fires_here(base, rvas).into_iter().partition(|f| f.on.is_none());
    let word = |ped: u64| title_word(base, rvas, rvas.ped_pool, ped);
    let words: Vec<Option<u32>> = now.others.iter().map(|o| word(o.character)).collect();
    if smoke_is_shared() {
        flames.step_clouds(base, rvas, now);
    }
    if on_players {
        flames.step_alight(base, rvas, &on_things, word(now.me[0]), &words, now);
        flames.step_after_fire(base, rvas, now);
    }
    if !on_the_ground {
        return;
    }
    flames.note_own(&here, word(now.me[0]), now_ms);
    crate::coop::leonida_say_fires(flames.own.iter().map(|o| SaidFire { id: o.id, pos: o.at, size: 10 }).collect());

    let said = crate::coop::leonida_fires_of_the_others();
    flames.hear(&said, now_ms).into_iter().for_each(|n| put_out(base, rvas, n));
    flames.show(base, rvas, &here, now.at, now_ms);
    let them: Vec<(u32, u32)> = now
        .others
        .iter()
        .zip(&words)
        .filter(|(o, _)| said.iter().any(|s| s.0 == o.peer))
        .filter_map(|(o, w)| Some((o.peer, (*w)?)))
        .collect();
    flames.put_out_extra(base, rvas, &here, &them, now_ms);
    flames.shield(base, rvas, &here, &words, now);
    log_flames(here.len(), flames);
}

/// The session is over: the friends' fires go out here, and nothing is left on this player.
fn forget_flames(base: u64, rvas: &RvaTable) {
    crate::coop::leonida_forget_burns();
    OWED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let Some(flames) = FLAMES.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let lit = flames.theirs.iter().filter_map(|t| t.number).chain(flames.alight.iter().filter_map(|a| a.number));
    lit.for_each(|n| put_out(base, rvas, n));
    forget_clouds(base, rvas, &flames.clouds);
    FELL_AFTER_FIRE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for (entity, number, added) in flames.spared {
        if added != 0 && still_stands(base, rvas, entity, number) {
            set_spared(base, rvas, entity, added, false);
        }
    }
}

/// For the log: how many burn, whose, and what was lit here for the others, when it has changed.
fn log_flames(here: usize, flames: &Flames) {
    static SAID: Mutex<[usize; 4]> = Mutex::new([0; 4]);
    let lit = flames.theirs.iter().filter(|t| t.number.is_some()).count();
    let now = [here, flames.own.len(), flames.theirs.len(), lit];
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if *said != now {
        *said = now;
        tracing::info!(
            target: "leonida_coop::meter",
            "online: fires on the ground: {here} here, {} of this player's; the others have {}, {lit} of them lit for them",
            now[1], now[2]
        );
    }
}

#[cfg(test)]
mod leonida_flames_tests {
    use super::fake_fires::{begins, fires, goes_out, places, refuses};
    use super::fake_title::{BASE, Kind, Title, proofs, set_place, title};
    use super::*;

    const FRIEND: u32 = 7;
    const HERE: [f32; 3] = [100.0, 200.0, 20.0];

    fn off(x: f32) -> [f32; 3] {
        [HERE[0] + x, HERE[1], HERE[2]]
    }

    fn world() -> (Title, u64, u64) {
        let mut t = title();
        fires(&mut t);
        crate::coop::leonida_forget_burns();
        let (me, friend) = (t.player(HERE), t.make(Kind::Ped, off(30.0)));
        (t, me, friend)
    }

    /// Updates of the game from `from` to `to`, 28 a second; with the shooting on unless `peace`.
    fn plays(t: &Title, [me, friend]: [u64; 2], peace: bool, from: u64, to: u64) {
        let others = [FlamesOf { peer: FRIEND, character: friend, may_burn_me: !peace, lies: false }];
        for now_ms in (from..to).step_by(36) {
            let at = super::fake_title::place(me);
            step_flames(BASE, &t.table, &FlamesNow { me: [me, 0], at, others: &others, may_burn_me: !peace, now_ms });
            super::fake_fires::time_goes(0.036);
        }
    }

    fn says(all: &[(u16, f32)]) {
        let of = |(id, x): &(u16, f32)| SaidFire { id: *id, pos: off(*x), size: 10 };
        crate::coop::leonida_heard_fires(FRIEND, all.iter().map(of).collect());
    }

    fn told() -> Vec<f32> {
        crate::coop::leonida_own_fires().iter().map(|f| f.pos[0] - HERE[0]).collect()
    }

    /// A bottle bursts eight metres ahead: the fires around it are this player's, whoever the title says lit them, and so
    /// is one that spreads from them. A passer-by's and the friend's own are not.
    #[test]
    fn the_fires_a_player_lit_are_told_as_long_as_they_burn() {
        let (t, me, friend) = world();
        let word = |ped| title_word(BASE, &t.table, t.table.ped_pool, ped);
        let passer_by = t.make(Kind::Ped, off(-40.0));
        begins(off(-40.0), word(passer_by));
        begins(off(-45.0), None);
        begins(off(30.0), word(friend));
        begins(off(5.0), word(me));
        plays(&t, [me, friend], false, 1_000, 1_200);
        assert_eq!(told(), [5.0]);
        note_a_blast_of_mine(off(12.0), 1_200);
        let one = begins(off(12.0), None);
        begins(off(13.0), None);
        plays(&t, [me, friend], false, 1_300, 1_500);
        assert_eq!(told(), [5.0, 12.0, 13.0]);
        let ids: Vec<u16> = crate::coop::leonida_own_fires().iter().map(|f| f.id).collect();
        // Long after, one spreads and another goes out: the others keep their numbers.
        begins(off(15.5), None);
        goes_out(one);
        plays(&t, [me, friend], false, 9_000, 9_200);
        assert_eq!(told(), [5.0, 13.0, 15.5]);
        let later: Vec<u16> = crate::coop::leonida_own_fires().iter().map(|f| f.id).collect();
        assert_eq!((later[0], later[1]), (ids[0], ids[2]));
        assert!(!ids.contains(&later[2]));
    }

    /// The friend's bottle: their fires burn here where they are at theirs, one each, and go out when theirs do.
    #[test]
    fn a_friends_fires_are_here_for_as_long_as_at_theirs() {
        let (t, me, friend) = world();
        // The explosion made here has lit one by itself, a little beside.
        let word = title_word(BASE, &t.table, t.table.ped_pool, friend);
        note_a_blast_of_theirs(off(9.0), 1_000);
        begins(off(8.3), word);
        says(&[(1, 8.0), (2, 10.0), (3, 12.0)]);
        plays(&t, [me, friend], false, 1_000, 1_300);
        assert_eq!(places(), [off(8.3)], "the title may still be lighting its own");
        plays(&t, [me, friend], false, 1_300, 2_400);
        assert_eq!(places(), [off(8.3), off(10.0), off(12.0)], "one for each, and no second one where it burns");
        // It spreads at theirs, and one goes out.
        says(&[(1, 8.0), (3, 12.0), (4, 14.0)]);
        plays(&t, [me, friend], false, 2_400, 3_500);
        assert_eq!(places(), [off(8.3), off(12.0), off(14.0)]);
        assert!(told().is_empty(), "none of them is told back as this player's");
        // All out at theirs: here too, the one the title had lit as well, and what spread from them here alone.
        begins(off(15.5), None);
        let elsewhere = begins(off(-60.0), None);
        says(&[]);
        plays(&t, [me, friend], false, 3_500, 3_700);
        assert_eq!(places(), [off(-60.0), off(8.3), off(15.5)]);
        plays(&t, [me, friend], false, 3_700, 5_200);
        assert_eq!(places(), [off(-60.0)], "that one is nobody's concern");
        goes_out(elsewhere);
    }

    /// The bottles of the first game at two, as they were told: a dozen fires that are over within a second, but for two of
    /// which one goes on for ten. The other player saw next to nothing of them.
    #[test]
    fn a_bottles_fires_are_seen_from_the_first_on_and_do_not_flicker() {
        let (t, me, friend) = world();
        let dozen: Vec<(u16, f32)> = (0..12).map(|i| (i + 1, 5.0 + 1.5 * f32::from(i))).collect();
        let mut seen = Vec::new();
        for now_ms in (1_000..14_000u64).step_by(36) {
            let left = match now_ms - 1_000 {
                0..100 => 2,
                100..500 => 12,
                500..700 => 7,
                700..1_000 => 4,
                1_000..10_000 => 1,
                _ => 0,
            };
            says(&dozen[..left]);
            plays(&t, [me, friend], false, now_ms, now_ms + 1);
            seen.push((now_ms - 1_000, places().len()));
        }
        let least = |from: u64, to: u64| seen.iter().filter(|s| (from..to).contains(&s.0)).map(|s| s.1).min().unwrap();
        assert_eq!(least(40, 100), 2, "at once: {seen:?}");
        assert_eq!(least(180, 1_000), 12, "and each for a second at least");
        assert_eq!(least(1_000, 10_000), 1, "the last one never goes out for a moment");
        assert_eq!(seen.iter().filter(|s| s.0 > 11_000).map(|s| s.1).max(), Some(0));
        assert_eq!(super::fake_fires::asked(), 12, "none is lit twice");
    }

    /// The burst of a friend's bottle, made here, lights its own: they stay as long as anything burns around them there.
    #[test]
    fn what_the_burst_lights_here_stays_with_the_pool() {
        let (t, me, friend) = world();
        let word = title_word(BASE, &t.table, t.table.ped_pool, friend);
        note_a_blast_of_theirs(off(9.0), 1_000);
        for x in [7.0, 9.5, 11.0] {
            begins(off(x), word);
        }
        says(&[(1, 9.0), (2, 12.5)]);
        plays(&t, [me, friend], false, 1_000, 1_300);
        says(&[(1, 9.0)]);
        plays(&t, [me, friend], false, 1_300, 6_000);
        assert_eq!(places(), [off(7.0), off(9.5), off(11.0)], "and no other was wanted");
        says(&[]);
        plays(&t, [me, friend], false, 6_000, 8_000);
        assert!(places().is_empty());
    }

    /// A car a friend's explosion set on fire: its flames go with it, and are neither put out here nor told as fires of the
    /// ground.
    #[test]
    fn the_flames_on_a_car_are_left_alone() {
        let (t, me, friend) = world();
        let car = t.make(Kind::Vehicle, off(6.0));
        let word = |ped| title_word(BASE, &t.table, t.table.ped_pool, ped);
        let on = title_word(BASE, &t.table, t.table.vehicle_pool, car).unwrap();
        super::fake_fires::begins_on(off(6.5), word(friend), on);
        super::fake_fires::begins_on(off(7.0), word(me), on);
        says(&[(1, 20.0)]);
        plays(&t, [me, friend], false, 1_000, 6_000);
        assert_eq!(places(), [off(6.5), off(7.0), off(20.0)]);
        assert!(told().is_empty());
    }

    /// Who comes to a fire that has burnt for a while sees it, and one the title lets go is lit again, not for ever.
    #[test]
    fn a_fire_is_lit_when_the_player_comes_near_and_again_when_it_is_lost() {
        let (t, me, friend) = world();
        says(&[(1, 8.0)]);
        set_place(me, off(300.0));
        plays(&t, [me, friend], false, 1_000, 3_000);
        assert!(places().is_empty(), "too far for the title to light one");
        set_place(me, off(60.0));
        plays(&t, [me, friend], false, 3_000, 3_200);
        assert_eq!(places(), [off(8.0)]);
        super::fake_fires::burn_out_all();
        plays(&t, [me, friend], false, 3_200, 6_000);
        assert_eq!(places(), [off(8.0)], "again");
        set_place(me, off(300.0));
        plays(&t, [me, friend], false, 6_000, 6_300);
        assert!(places().is_empty(), "left behind");
        // A place the title will not have one in is not asked for at every update.
        refuses(true);
        set_place(me, off(60.0));
        plays(&t, [me, friend], false, 6_300, 60_000);
        assert!(super::fake_fires::asked() <= 2 + usize::from(AGAIN_MOST));
    }

    #[test]
    fn there_are_never_more_fires_than_the_game_can_bear() {
        let (t, me, friend) = world();
        let many: Vec<(u16, f32)> = (0..48).map(|i| (i + 1, 1.5 * f32::from(i) - 30.0)).collect();
        says(&many);
        plays(&t, [me, friend], false, 1_000, 1_030);
        assert_eq!(places().len(), LIT_AT_ONCE, "a few at a time");
        plays(&t, [me, friend], false, 1_030, 4_000);
        assert_eq!(places().len(), 48);
    }

    /// With « shoot each other » off, nobody burns in a friend's fire, and it takes nothing else from them.
    #[test]
    fn a_friends_flames_do_nothing_where_they_leave_each_other_alone() {
        const FLAMES: u32 = 1 << 1 | 1 << 9;
        let (t, me, friend) = world();
        super::fake_title::set_proofs(me, 1 << 3);
        says(&[(1, 8.0)]);
        plays(&t, [me, friend], false, 1_000, 1_200);
        assert_eq!(proofs(me), 1 << 3, "with the shooting on it burns like any other");
        plays(&t, [me, friend], true, 1_200, 1_400);
        assert_eq!(proofs(me), 1 << 3 | FLAMES);
        // Away from it, and at the end of the session, they are as they were.
        set_place(me, off(40.0));
        plays(&t, [me, friend], true, 1_400, 1_600);
        assert_eq!(proofs(me), 1 << 3);
        set_place(me, off(4.0));
        plays(&t, [me, friend], true, 1_600, 2_400);
        assert_eq!((proofs(me), places().len()), (1 << 3 | FLAMES, 1));
        forget_flames(BASE, &t.table);
        assert_eq!((proofs(me), places().len()), (1 << 3, 0), "nothing of theirs is left");
        // The flames of the explosion made here for them are theirs too, before they spoke of any.
        begins(off(5.0), title_word(BASE, &t.table, t.table.ped_pool, friend));
        plays(&t, [me, friend], true, 3_000, 3_200);
        assert_eq!(proofs(me), 1 << 3 | FLAMES);
        // This player's own burn them as they always did.
        let (t, me, friend) = world_again(t);
        begins(off(3.0), title_word(BASE, &t.table, t.table.ped_pool, me));
        plays(&t, [me, friend], true, 4_000, 4_200);
        assert_eq!(proofs(me), 0);
    }

    fn world_again(t: Title) -> (Title, u64, u64) {
        drop(t);
        world()
    }
}
