// What a player blows up and sets on fire, between the engines: included into `coop.rs`. Written for Leonida.

/// Two explosions of one kind this near each other, a moment apart, are one that is told twice.
const SAME_BLAST_M: f32 = 0.5;
/// How many explosions of this player's are told in a second: as many as the others take of one player.
const BLASTS_A_SECOND: usize = RxClass::Blast.per_second() as usize;

/// Where this player's own were that are about to be told.
static MADE_BY_ME: Mutex<Vec<[f32; 3]>> = Mutex::new(Vec::new());

/// The explosion at `at`, seen just now, is this player's: they threw it, fired it or set it off.
pub fn leonida_blast_is_mine(at: [f32; 3]) {
    let mut all = MADE_BY_ME.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() >= 16 {
        all.remove(0);
    }
    all.push(at);
}

/// Whether an explosion of this game's is to be told to the others.
///
/// A friend's is made here too and is not told back. It was known by its place alone, five metres around for a second
/// and a half: this player's grenade beside a friend's was told to nobody. Nor was one within an eighth of a second of
/// the one before, or within three metres of it: of three charges set off at once the others saw one.
fn is_worth_telling(rt: &mut CoopRuntime, pos: [f32; 3], tag: i32, now_ms: u64) -> bool {
    let mine = {
        let mut all = MADE_BY_ME.lock().unwrap_or_else(|e| e.into_inner());
        let i = all.iter().position(|at| dist3(*at, pos) < 0.01);
        i.map(|i| all.swap_remove(i)).is_some()
    };
    // Where a friend's was, what it set off (a car, a tank) blows up in their game as well.
    let theirs = |e: &([f32; 3], i32, u64)| dist3(e.0, pos) <= 5.0;
    if !mine && rt.recent_remote_explosions.iter().any(theirs) {
        return false;
    }
    rt.recent_local_explosions.retain(|e| now_ms.saturating_sub(e.2) < 1_000);
    let twice = |e: &([f32; 3], i32, u64)| {
        !mine && e.1 == tag && dist3(e.0, pos) <= 1.0 && now_ms.saturating_sub(e.2) < 100
    };
    rt.recent_local_explosions.len() < BLASTS_A_SECOND && !rt.recent_local_explosions.iter().any(twice)
}
