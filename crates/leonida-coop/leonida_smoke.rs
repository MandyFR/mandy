// The smoke and the gas a player throws, as the others see them: included into `hook.rs`. Written for Leonida.
//
// To the title a cloud of either is an explosion that lasts, some twenty seconds, at the place of what was thrown. The
// others were told of none: the streets are full of the same kinds, by nobody's hand (`is_syncable_coop_explosion_tag`).
// So a player's own are said like their fires, again and again: where each is and how long it goes on. In the others'
// games one of the same kind is made there in the name of the character that stands for that player, goes where theirs
// goes and ends when theirs does; who joins later sees what is left of it.
//
// Who chokes in one is found at home, as for fire (`leonida_blasts.rs`), and where the players leave each other alone a
// friend's does nothing to this one ([`Flames::shield`]).
//
// `LEONIDA_ONLINE_SMOKE=0`: this player says nothing of theirs, and none is made here.

use menyoo_mp_proto::burns::{Cloud as SaidCloud, MAX_CLOUDS};

fn smoke_is_shared() -> bool {
    static SHARED: OnceLock<bool> = OnceLock::new();
    *SHARED.get_or_init(|| std::env::var("LEONIDA_ONLINE_SMOKE").map_or(true, |v| !matches!(v.trim(), "0" | "off")))
}

/// The title's kinds of explosion that are smoke and gas.
const SMOKE_AND_GAS: [i32; 2] = [13, 14];
/// In an explosion of the title's: where it is, and how long it goes on still, in seconds. It ends by itself once that is
/// over.
const BLAST_AT: u64 = 0x60;
const BLAST_LEFT_S: u64 = 0x10D8;
/// A friend's is made here up to this far, and once it has this long to go.
const CLOUD_WITHIN_M: f32 = 200.0;
const CLOUD_LEFT_S: f32 = 1.0;
/// The one just made for it is this near; one that goes on elsewhere by more than this is made again there.
const CLOUD_IS_AT_M: f32 = 1.0;
const CLOUD_MOVED_M: f32 = 2.0;
/// How far off its end may be.
const CLOUD_ENDS_S: f32 = 0.5;
/// How often one is made, at the soonest.
const CLOUD_MADE_MOST: u8 = 4;
const CLOUD_AGAIN_MS: u64 = 1_000;
/// How many of one friend's may begin in a second.
const CLOUDS_A_SECOND: usize = 4;
/// One of which nothing more is said is over this long after its time.
const CLOUD_FORGOTTEN_MS: u64 = 2_000;

/// A cloud the title has.
#[derive(Clone, Copy, Debug)]
struct CloudHere {
    /// Where the title keeps it, and which one it is there ([`blast_id`]).
    kept: u64,
    id: u64,
    kind: i32,
    by: u64,
    at: [f32; 3],
    left_s: f32,
}

/// One of a friend's: until when it goes on, and what was made for it here.
#[derive(Clone, Copy, Debug)]
struct TheirCloud {
    peer: u32,
    id: u16,
    kind: i32,
    at: [f32; 3],
    until_ms: u64,
    here: Option<u64>,
    made_ms: u64,
    made: u8,
}

/// The clouds: this player's, by which one it is and the number the others know it by, and the friends'.
#[derive(Default)]
struct Clouds {
    own: Vec<(u64, u16)>,
    last_id: u16,
    theirs: Vec<TheirCloud>,
    pace: Pace,
}

/// All that hang there. Read, and nothing else.
fn clouds_here(base: u64, rvas: &RvaTable) -> Vec<CloudHere> {
    if rvas.g_active_explosions == 0 {
        return Vec::new();
    }
    let mut reader = trainer::FastSafeReader::new();
    let mut all = Vec::new();
    for i in 0..32u64 {
        let place = (base + rvas.g_active_explosions + i * 8) as usize;
        let Some(kept) = reader.read::<u64>(place).filter(|kept| *kept > 0x10000) else { continue };
        let kind = reader.read::<i32>(kept as usize).unwrap_or(0);
        if !SMOKE_AND_GAS.contains(&kind) {
            continue;
        }
        let by = reader.read::<u64>((kept + BLAST_BY) as usize).unwrap_or(0);
        let left_s = reader.read::<f32>((kept + BLAST_LEFT_S) as usize).unwrap_or(0.0);
        let Some(at) = reader.read::<[f32; 3]>((kept + BLAST_AT) as usize) else { continue };
        if at.iter().all(|c| c.is_finite()) && length(at) >= 1.0 && left_s > 0.0 {
            all.push(CloudHere { kept, id: blast_id(&mut reader, kept), kind, by, at, left_s });
        }
    }
    all
}

/// For the log, once a kind: this player made an explosion that is not told as one. Told as a cloud, or to nobody.
fn note_a_kind_not_told(kind: i32) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    let bit = 1 << kind.clamp(0, 63);
    if SAID.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
        let how = if SMOKE_AND_GAS.contains(&kind) { "a cloud" } else { "nothing: the others do not hear of it" };
        tracing::info!(target: "leonida_coop::meter", "online: an explosion of this player's of kind {kind} is told as {how}");
    }
}

/// Has one go on for `left_s` more. The title counts it down itself, and ends it.
fn goes_on_for(cloud: &CloudHere, left_s: f32) {
    trainer::safe_write::<f32>((cloud.kept + BLAST_LEFT_S) as usize, left_s);
}

/// Makes one at `at` in the name of `character`, as the title's scripts do.
fn make_a_cloud(base: u64, rvas: &RvaTable, character: u64, kind: i32, at: [f32; 3]) -> bool {
    if rvas.fn_add_owned_explosion == 0 {
        return false;
    }
    // (The handle the engine has of that character already: one for all of them.)
    let Some(handle) = get_entity_script_handle(base, rvas, character) else { return false };
    let by = Align16U32x4(script_handle_to_u32x4(&handle));
    let at = Align16F32x4([at[0], at[1], at[2], 0.0]);
    type AddOwned = extern "system" fn(*const Align16U32x4, *const Align16F32x4, i32, f32, u8, u8, f32);
    // SAFETY: the title's own call below its script command, as `spawn_coop_explosion_ex` makes it: heard, seen,
    // and shaking the camera as its kind does (-1).
    let add: AddOwned = unsafe { std::mem::transmute((base + rvas.fn_add_owned_explosion) as usize) };
    add(&by, &at, kind, 1.0, 1, 0, -1.0);
    true
}

impl Clouds {
    /// Those of `here` that are this player's, as the others are told.
    fn note_own(&mut self, here: &[CloudHere], me: u64) -> Vec<SaidCloud> {
        let mut own = Vec::new();
        let mut said = Vec::new();
        for c in here.iter().filter(|c| me != 0 && c.by == me).take(MAX_CLOUDS) {
            let id = self.own.iter().find(|o| o.0 == c.id).map_or_else(
                || {
                    self.last_id = self.last_id.wrapping_add(1).max(1);
                    self.last_id
                },
                |o| o.1,
            );
            own.push((c.id, id));
            said.push(SaidCloud { id, kind: c.kind as u8, pos: c.at, left_s: c.left_s });
        }
        self.own = own;
        said
    }

    /// What the friends say of theirs: whose, how old the word of it is, and the cloud. Those that are over are given back.
    fn hear(&mut self, said: &[(u32, u32, SaidCloud)], now_ms: u64) -> Vec<TheirCloud> {
        for (peer, age_ms, c) in said {
            let kind = i32::from(c.kind);
            if !SMOKE_AND_GAS.contains(&kind) {
                continue;
            }
            let until_ms = (now_ms + (c.left_s * 1000.0) as u64).saturating_sub(u64::from(*age_ms));
            match self.theirs.iter_mut().find(|t| (t.peer, t.id) == (*peer, c.id)) {
                Some(t) => (t.at, t.until_ms) = (c.pos, until_ms),
                None => self.theirs.push(TheirCloud {
                    peer: *peer,
                    id: c.id,
                    kind,
                    at: c.pos,
                    until_ms,
                    here: None,
                    made_ms: 0,
                    made: 0,
                }),
            }
        }
        let goes_on = |t: &TheirCloud| {
            said.iter().any(|s| (s.0, s.2.id) == (t.peer, t.id)) && now_ms < t.until_ms + CLOUD_FORGOTTEN_MS
        };
        let over = self.theirs.iter().copied().filter(|t| !goes_on(t)).collect();
        self.theirs.retain(goes_on);
        over
    }

    /// Makes what is missing here and has the others go on where, and for as long as, theirs do.
    fn show(&mut self, base: u64, rvas: &RvaTable, here: &[CloudHere], now: &FlamesNow) {
        let character = |peer: u32| now.others.iter().find(|o| o.peer == peer).map(|o| o.character);
        for i in 0..self.theirs.len() {
            let t = self.theirs[i];
            let Some(by) = character(t.peer) else { continue };
            let left_s = t.until_ms.saturating_sub(now.now_ms) as f32 / 1000.0;
            let taken = |c: &CloudHere| self.theirs.iter().any(|o| o.here == Some(c.id));
            let its = here.iter().find(|c| t.here == Some(c.id)).or_else(|| {
                // The one the title made a moment ago: it does not say which.
                here.iter().find(|c| c.by == by && c.kind == t.kind && !taken(c) && apart_m(c.at, t.at) <= CLOUD_IS_AT_M)
            });
            let t = &mut self.theirs[i];
            t.here = its.map(|c| c.id);
            if let Some(c) = its {
                let moved = apart_m(c.at, t.at) > CLOUD_MOVED_M && t.made < CLOUD_MADE_MOST;
                if moved {
                    // It rolled on: this one ends here, and the next is made where it is now.
                    goes_on_for(c, 0.0);
                    t.here = None;
                } else {
                    if (c.left_s - left_s).abs() > CLOUD_ENDS_S {
                        goes_on_for(c, left_s);
                    }
                    continue;
                }
            }
            if t.made >= CLOUD_MADE_MOST
                || (t.made != 0 && now.now_ms.saturating_sub(t.made_ms) < CLOUD_AGAIN_MS)
                || left_s < CLOUD_LEFT_S
                || apart_m(t.at, now.at) > CLOUD_WITHIN_M
                || t.made == 0 && !self.pace.may(t.peer, CLOUDS_A_SECOND, now.now_ms)
            {
                continue;
            }
            (t.made, t.made_ms) = (t.made + 1, now.now_ms);
            let made = make_a_cloud(base, rvas, by, t.kind, t.at);
            tracing::info!(
                target: "leonida_coop::meter",
                "online: a cloud (kind {}) of player {}, {left_s:.0} s to go: {} here (time {})",
                t.kind, t.peer, if made { "made" } else { "could not be made" }, t.made
            );
        }
    }
}

impl Flames {
    fn step_clouds(&mut self, base: u64, rvas: &RvaTable, now: &FlamesNow) {
        let here = clouds_here(base, rvas);
        crate::coop::leonida_say_clouds(self.clouds.note_own(&here, now.me[0]));
        let said = crate::coop::leonida_clouds_of_the_others();
        for over in self.clouds.hear(&said, now.now_ms) {
            here.iter().filter(|c| over.here == Some(c.id)).for_each(|c| goes_on_for(c, 0.0));
        }
        self.clouds.show(base, rvas, &here, now);
    }
}

/// The session is over: the friends' clouds go.
fn forget_clouds(base: u64, rvas: &RvaTable, clouds: &Clouds) {
    let ours = |c: &CloudHere| clouds.theirs.iter().any(|t| t.here == Some(c.id));
    clouds_here(base, rvas).iter().filter(|c| ours(c)).for_each(|c| goes_on_for(c, 0.0));
}

#[cfg(test)]
mod leonida_smoke_tests {
    use super::fake_fires::fires;
    use super::fake_title::{BASE, Kind, Title, proofs, set_place, title};
    use super::*;

    const FRIEND: u32 = 7;
    const HERE: [f32; 3] = [100.0, 200.0, 20.0];
    const SMOKE: i32 = 13;
    const GAS: i32 = 14;

    fn off(x: f32) -> [f32; 3] {
        [HERE[0] + x, HERE[1], HERE[2]]
    }

    /// The title's list of explosions, and its call that makes one.
    static LIST: Mutex<Vec<Box<[u8; 0x1B00]>>> = Mutex::new(Vec::new());
    static PLACES: [AtomicU64; 32] = [const { AtomicU64::new(0) }; 32];
    static MADE: AtomicU32 = AtomicU32::new(0);
    static OWNER: AtomicU64 = AtomicU64::new(0);

    fn put<T: Copy>(blast: u64, off: u64, what: T) {
        assert!(trainer::safe_write::<T>((blast + off) as usize, what));
    }

    fn left(blast: u64) -> f32 {
        trainer::safe_read::<f32>((blast + BLAST_LEFT_S) as usize).unwrap()
    }

    /// One begins in the title, for `s` seconds.
    fn begins(kind: i32, by: u64, at: [f32; 3], s: f32) -> u64 {
        let mut all = LIST.lock().unwrap();
        let place = PLACES.iter().position(|p| p.load(Ordering::SeqCst) == 0).expect("room");
        all.push(Box::new([0; 0x1B00]));
        let blast = all.last().unwrap().as_ptr() as u64;
        put(blast, 0, kind);
        put(blast, BLAST_BY, by);
        put(blast, BLAST_AT, at);
        put(blast, BLAST_LEFT_S, s);
        put(blast, 0x1A68, MADE.fetch_add(1, Ordering::SeqCst) + 1);
        PLACES[place].store(blast, Ordering::SeqCst);
        blast
    }

    extern "system" fn add(_: *const Align16U32x4, at: *const Align16F32x4, kind: i32, scale: f32, heard: u8, hidden: u8, _: f32) {
        // SAFETY: what the engine gives the title.
        let at = unsafe { (*at).0 };
        assert!(scale >= 1.0 && heard == 1 && hidden == 0, "seen and heard");
        begins(kind, OWNER.load(Ordering::SeqCst), [at[0], at[1], at[2]], 18.0);
    }

    /// Its clock goes on: those whose time is over are gone.
    fn passes(s: f32) {
        for p in &PLACES {
            let blast = p.load(Ordering::SeqCst);
            if blast != 0 {
                put(blast, BLAST_LEFT_S, left(blast) - s);
                if left(blast) <= 0.0 {
                    p.store(0, Ordering::SeqCst);
                }
            }
        }
    }

    /// Where those of the friend's character are, and for how long.
    fn theirs(friend: u64) -> Vec<(f32, f32)> {
        let all = PLACES.iter().map(|p| p.load(Ordering::SeqCst)).filter(|b| *b != 0);
        let its = all.filter(|b| trainer::safe_read::<u64>((*b + BLAST_BY) as usize) == Some(friend) && left(*b) > 0.0);
        its.map(|b| (trainer::safe_read::<f32>((b + BLAST_AT) as usize).unwrap() - HERE[0], left(b))).collect()
    }

    struct World {
        t: Title,
        me: u64,
        friend: u64,
    }

    impl World {
        fn new() -> Self {
            let mut t = title();
            fires(&mut t);
            crate::coop::leonida_forget_burns();
            PLACES.iter().for_each(|p| p.store(0, Ordering::SeqCst));
            LIST.lock().unwrap().clear();
            t.table.g_active_explosions = PLACES.as_ptr() as u64 - BASE;
            t.table.fn_add_owned_explosion = add as *const () as u64 - BASE;
            let (me, friend) = (t.player(HERE), t.make(Kind::Ped, off(60.0)));
            OWNER.store(friend, Ordering::SeqCst);
            Self { t, me, friend }
        }

        /// Updates of the game from `from` to `to`, 28 a second.
        fn plays(&self, peace: bool, from: u64, to: u64) {
            let others = [FlamesOf { peer: FRIEND, character: self.friend, may_burn_me: !peace, lies: false }];
            for now_ms in (from..to).step_by(36) {
                passes(0.036);
                let at = super::fake_title::place(self.me);
                let now = FlamesNow { me: [self.me, 0], at, others: &others, may_burn_me: !peace, now_ms };
                step_flames(BASE, &self.t.table, &now);
            }
        }
    }

    fn says(all: &[(u16, i32, f32, f32)]) {
        let of = |c: &(u16, i32, f32, f32)| SaidCloud { id: c.0, kind: c.1 as u8, pos: off(c.2), left_s: c.3 };
        crate::coop::leonida_heard_clouds(FRIEND, all.iter().map(of).collect());
    }

    /// This player's grenade: said where it is and for how long, while it rolls. The smoke of a chimney is nobody's.
    #[test]
    fn a_players_own_clouds_are_told_and_no_others() {
        let w = World::new();
        begins(SMOKE, 0, off(-20.0), 60.0);
        begins(GAS, w.friend, off(30.0), 20.0);
        begins(0, w.me, off(9.0), 20.0);
        w.plays(false, 1_000, 1_200);
        assert!(crate::coop::leonida_own_clouds().is_empty());
        let mine = begins(GAS, w.me, off(5.0), 20.0);
        w.plays(false, 1_200, 1_400);
        let said = crate::coop::leonida_own_clouds();
        assert_eq!(said.iter().map(|c| (i32::from(c.kind), c.pos)).collect::<Vec<_>>(), [(GAS, off(5.0))]);
        assert!((said[0].left_s - 20.0).abs() < 0.5);
        put(mine, BLAST_AT, off(8.0));
        w.plays(false, 1_400, 2_400);
        let later = crate::coop::leonida_own_clouds();
        assert_eq!((later[0].id, later[0].pos), (said[0].id, off(8.0)));
        assert!((later[0].left_s - 18.8).abs() < 0.5);
        passes(30.0);
        w.plays(false, 2_400, 2_600);
        assert!(crate::coop::leonida_own_clouds().is_empty());
    }

    /// A friend's: one here where theirs is, that ends with theirs, whatever this title gave it.
    #[test]
    fn a_friends_cloud_hangs_here_where_and_for_as_long_as_theirs() {
        let w = World::new();
        says(&[(1, GAS, 40.0, 9.0)]);
        w.plays(false, 1_000, 1_400);
        let there = theirs(w.friend);
        assert_eq!(there.len(), 1, "{there:?}");
        assert!(there[0].0 == 40.0 && (there[0].1 - 9.0).abs() < 1.0, "{there:?}");
        // It rolled on by a step, and then away: it is where theirs is.
        says(&[(1, GAS, 41.0, 8.6)]);
        w.plays(false, 1_400, 1_600);
        assert_eq!(theirs(w.friend).len(), 1);
        says(&[(1, GAS, 45.0, 8.4)]);
        w.plays(false, 1_600, 2_800);
        let there = theirs(w.friend);
        assert_eq!(there.iter().map(|c| c.0).collect::<Vec<_>>(), [45.0]);
        // Theirs is put out: so is this one.
        says(&[]);
        w.plays(false, 2_800, 3_000);
        assert!(theirs(w.friend).is_empty());
        assert!(crate::coop::leonida_own_clouds().is_empty(), "and none is said back");
    }

    /// One of no kind that hangs in the air, and one too far away, are not made; one the title will not have is not asked for
    /// at every update.
    #[test]
    fn what_is_no_cloud_is_not_made() {
        let mut w = World::new();
        says(&[(1, 2, 10.0, 9.0), (2, GAS, 900.0, 9.0)]);
        w.plays(false, 1_000, 3_000);
        assert!(theirs(w.friend).is_empty());
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn none(_: *const Align16U32x4, _: *const Align16F32x4, _: i32, _: f32, _: u8, _: u8, _: f32) {
            ASKED.fetch_add(1, Ordering::SeqCst);
        }
        w.t.table.fn_add_owned_explosion = none as *const () as u64 - BASE;
        says(&[(3, GAS, 10.0, 60.0)]);
        w.plays(false, 3_000, 40_000);
        assert_eq!(ASKED.load(Ordering::SeqCst), usize::from(CLOUD_MADE_MOST));
    }

    /// Nobody chokes in a friend's gas where they leave each other alone; and none is left at the end.
    #[test]
    fn a_friends_gas_does_nothing_where_they_leave_each_other_alone() {
        const SMOKE_PROOF: u32 = 1 << 9;
        let w = World::new();
        says(&[(1, GAS, 5.0, 15.0)]);
        w.plays(false, 1_000, 1_400);
        assert_eq!(proofs(w.me) & SMOKE_PROOF, 0);
        w.plays(true, 1_400, 1_600);
        assert_eq!(proofs(w.me) & SMOKE_PROOF, SMOKE_PROOF);
        set_place(w.me, off(80.0));
        w.plays(true, 1_600, 1_800);
        assert_eq!(proofs(w.me) & SMOKE_PROOF, 0);
        assert_eq!(theirs(w.friend).len(), 1);
        forget_flames(BASE, &w.t.table);
        assert!(theirs(w.friend).is_empty());
    }
}
