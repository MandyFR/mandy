// The player is somewhere else all at once, far away: included into `hook.rs`. Written for Leonida.
//
// A guest who is brought to a friend across the city has the title empty one place and fill another. Their own streets go
// there, and the host's few hundred cars and people were asked for in the same moment. A game ended in those seconds, in a
// thread of the title's own that came upon a vehicle half taken away; what took it away is not known. So one thing is done
// after the other: the streets are emptied as quickly as before, and the host's things begin to come once that has had its
// time. And one line in the log says what each such jump was, and what went and came after it.

/// Further than this from one update to the next is a jump. (An aircraft at full speed makes this in two seconds.)
const JUMP_M: f32 = 200.0;
/// The host's things wait this long after it: the title takes what is asked away a few updates later, and a full street is
/// some twenty looks.
const JUMP_WAITS_MS: u64 = 2_000;
/// What went and came is counted for this long.
const JUMP_COUNTS_MS: u64 = 10_000;
/// A place older than this says nothing: no session was on meanwhile, or the title was loading.
const PLACE_IS_OLD_MS: u64 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Jump {
    at_ms: u64,
    metres: f32,
    went: usize,
    came: usize,
}

#[derive(Default)]
struct Jumps {
    /// Where the player was, and when.
    last: Option<([f32; 3], u64)>,
    now: Option<Jump>,
}

static JUMPS: Mutex<Jumps> = Mutex::new(Jumps { last: None, now: None });

fn jumps() -> std::sync::MutexGuard<'static, Jumps> {
    JUMPS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_ONLINE_JUMP=0`: the host's things are asked for at once after a jump, as before.
fn jumps_wait() -> bool {
    static NO: OnceLock<bool> = OnceLock::new();
    !*NO.get_or_init(|| switched("LEONIDA_ONLINE_JUMP", "0"))
}

impl Jumps {
    /// The player is at `at` now. What there is to say: of a jump whose time is over, or that another came after.
    fn is_at(&mut self, at: [f32; 3], now_ms: u64) -> Option<Jump> {
        let from = self.last.replace((at, now_ms)).filter(|l| now_ms.saturating_sub(l.1) < PLACE_IS_OLD_MS);
        let metres = from.map_or(0.0, |(from, _)| (0..3).map(|i| (at[i] - from[i]).powi(2)).sum::<f32>().sqrt());
        let jumps = metres > JUMP_M;
        let over = |j: &Jump| jumps || now_ms.saturating_sub(j.at_ms) >= JUMP_COUNTS_MS;
        let said = self.now.take_if(|j| over(j));
        if jumps {
            self.now = Some(Jump { at_ms: now_ms, metres, went: 0, came: 0 });
        }
        said
    }

    /// Whether the host's things are to wait.
    fn waits(&self, now_ms: u64) -> bool {
        self.now.is_some_and(|j| now_ms.saturating_sub(j.at_ms) < JUMP_WAITS_MS)
    }
}

/// At each update of a session.
fn note_where(at: [f32; 3]) {
    let Some(j) = jumps().is_at(at, hook_monotonic_ms()) else { return };
    tracing::info!(
        "online: the player was {:.0} m away all at once: {} of the cars, people and things here went after it, {} of the host's came",
        j.metres, j.went, j.came
    );
}

/// Whether the host's things that are not here yet may be asked for in this update: there are some, nothing of the game
/// holds that up (`suspended`), and the player did not just come from far away.
fn the_hosts_may_come(suspended: bool) -> bool {
    COOP_DIAG_WORLD_SYNC_ENTS.load(Ordering::Relaxed) > 0
        && !suspended
        && !(jumps_wait() && jumps().waits(hook_monotonic_ms()))
}

/// The title was asked to take so many away, or one of the host's was made.
fn count_after_a_jump(went: usize, came: usize) {
    if let Some(j) = jumps().now.as_mut() {
        j.went += went;
        j.came += came;
    }
}

/// How many cars of a guest's own go at one look, the nearest first: with who sits in each they are no more than `most`,
/// but for the first one, that goes with a whole bus.
fn cars_that_go(sit_in: impl Iterator<Item = usize>, most: usize) -> usize {
    let mut all = 0;
    let fits = |(i, sit): (usize, usize)| {
        all += 1 + sit;
        i == 0 || all <= most
    };
    sit_in.enumerate().map(fits).take_while(|fits| *fits).count()
}

#[cfg(test)]
mod leonida_jump_tests {
    use super::fake_title::{self, BASE, Did, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(ahead: f32) -> [f32; 3] {
        [HERE[0] + ahead, HERE[1], HERE[2]]
    }

    #[test]
    fn who_is_brought_far_away_waits_a_moment_and_who_flies_there_does_not() {
        let mut j = Jumps::default();
        assert_eq!(j.is_at([9_000.0, 0.0, 0.0], 1_000), None, "the first place there is");
        assert!(!j.waits(1_000));
        // An aircraft, at 30 updates a second and at 5.
        for (step_ms, metres) in [(33, 4.0), (200, 25.0)] {
            for i in 1..50 {
                j.is_at([9_000.0 + metres * i as f32, 0.0, 0.0], 1_000 + step_ms * i);
                assert!(!j.waits(1_000 + step_ms * i));
            }
            j = Jumps::default();
            j.is_at([9_000.0, 0.0, 0.0], 1_000);
        }
        // 803 m from one update to the next.
        assert_eq!(j.is_at([9_803.0, 0.0, 0.0], 1_016), None);
        assert!(j.waits(1_016) && j.waits(3_000) && !j.waits(3_016));
        // A session after another one, or a loading: the place is no longer known.
        let mut j = Jumps::default();
        j.is_at(HERE, 1_000);
        j.is_at(at(5_000.0), 60_000);
        assert!(!j.waits(60_000));
    }

    #[test]
    fn a_jump_is_told_once_with_what_went_and_came() {
        let mut j = Jumps::default();
        j.is_at(HERE, 1_000);
        assert_eq!(j.is_at(at(803.0), 1_016), None);
        let now = j.now.as_mut().unwrap();
        (now.went, now.came) = (250, 90);
        let said: Vec<_> = (1..900).filter_map(|i| j.is_at(at(803.0), 1_016 + 16 * i)).collect();
        assert_eq!(said, [Jump { at_ms: 1_016, metres: 803.0, went: 250, came: 90 }]);
        // Another right after it: the first is told then.
        j.is_at(at(803.0), 19_500);
        j.is_at(HERE, 20_000);
        assert_eq!(j.is_at(at(803.0), 20_500).map(|j| j.at_ms), Some(20_000));
    }

    /// What the step of a session goes by, with the clock it has; and what the engine takes away and makes is counted.
    #[test]
    fn the_hosts_things_are_asked_for_once_the_streets_had_their_time() {
        let t = title();
        let me = t.player(at(803.0));
        *jumps() = Jumps::default();
        let had = COOP_DIAG_WORLD_SYNC_ENTS.swap(1, Ordering::SeqCst);
        let mut may = Vec::new();
        for to in [HERE, at(3.0), at(803.0), at(804.0)] {
            note_where(to);
            may.push(the_hosts_may_come(false));
        }
        assert_eq!(may, [true, true, false, false]);
        let cars = [10.0, 20.0].map(|m| t.make(Kind::Vehicle, at(803.0 + m)));
        despawn_any_entities(BASE, &t.table, &cars, me, 0, &[]);
        host_thing_made(true, 41);
        host_thing_went(true, 41, crate::meter::Why::NoWord);
        assert_eq!(jumps().now.map(|j| (j.went, j.came)), Some((2, 1)));
        // (Its time is over.)
        jumps().now.as_mut().unwrap().at_ms = hook_monotonic_ms().saturating_sub(JUMP_WAITS_MS);
        assert!(hook_monotonic_ms() < JUMP_WAITS_MS || the_hosts_may_come(false));
        *jumps() = Jumps::default();
        assert!(the_hosts_may_come(false) && !the_hosts_may_come(true));
        COOP_DIAG_WORLD_SYNC_ENTS.store(had, Ordering::SeqCst);
    }

    #[test]
    fn who_sits_in_the_cars_counts_among_those_that_go_at_once() {
        let go = |sit: &[usize]| cars_that_go(sit.iter().copied(), 22);
        assert_eq!(go(&[1; 10]), 10);
        assert_eq!(go(&[4; 10]), 4);
        assert_eq!(go(&[30, 1, 1]), 1);
        assert_eq!(go(&[]), 0);
        // The pass itself: ten full cars, and those on foot.
        let t = title();
        let me = t.player(HERE);
        for i in 0..8 {
            let car = t.make(Kind::Vehicle, at(30.0 + 5.0 * i as f32));
            (0..4).for_each(|seat| t.sit(t.make(Kind::Ped, at(30.0 + 5.0 * i as f32)), car, seat));
        }
        let mut looks = Vec::new();
        for tick in (0..200).step_by(8) {
            take_own_streets_away(BASE, &t.table, tick, me, 0, 0, HERE, &[me], 0);
            looks.push(t.did().iter().filter(|d| matches!(d, Did::Deleted(_))).count());
        }
        assert!(looks.iter().all(|n| *n <= 22) && looks[0] >= 15, "{looks:?}");
        assert_eq!(looks.iter().sum::<usize>(), 40, "all of them go: {looks:?}");
    }
}
