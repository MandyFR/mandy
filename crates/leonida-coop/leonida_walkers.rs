// Which of the host's people on foot have the places there are: included into `hook.rs`. Written for Leonida.
//
// The title has 150 places for some parts of a person (`leonida_places.rs`), and a street of the host's has more people than
// that: 210 on foot and 60 at a wheel. Every car that goes had its driver first, however far off, and that took every place
// that somebody on foot farther than 60 m could have had. Read in the log of a guest who stood beside the host for two and a
// half minutes: nobody on foot was to be seen past 62 m, at each of the updates there were too few places for who is farther
// off, and ten to twenty-five people went every ten seconds as they crossed that line. The street was empty from there on,
// and whoever walked away was gone.
//
// Who sits at a wheel two hundred metres off is two points on the screen behind a pane; who walks there is fifteen. So:
// - while somebody on foot waits for a place, the cars farther than [`WHEEL_SEEN_M`] go without a driver, and only who sits
//   beside one near by comes along ([`people_wait`]);
// - of who is on foot the nearest have the places, and who is behind the camera counts as twice as far off ([`score`]): what
//   the player looks at is full to a hundred metres and more. When they turn, those behind them give up their places little
//   by little ([`swaps`]), nobody before their eyes, and nobody within [`WALKER_NEAR_M`].

/// `LEONIDA_ONLINE_WALKERS=0`: the drivers first, however far, and who is on foot past 60 m has what is left, as before.
fn walkers_by_view() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_WALKERS") && places_are_shared_out()
}

/// Whoever is on foot this near is made as long as there is any place, and is not given up for another.
const WALKER_NEAR_M: f32 = 45.0;
/// As far as somebody at a wheel can be told from an empty seat, and more. (Nearer by the scope one looks through.)
const WHEEL_SEEN_M: f32 = 150.0;
/// How far who sits beside a driver comes along while people wait, and until where they stay.
const BESIDE_SEEN_M: [f32; 2] = [40.0, 60.0];
/// Behind the camera one counts as so many times as far off.
const UNSEEN_FARTHER: f32 = 2.0;
/// One who was looked at so lately still is: the camera is turned to and fro.
const SEEN_LATELY_MS: u64 = 2_500;
/// One here gives up its place for another only when it counts as so much farther off.
const SWAP_FARTHER: f32 = 1.25;
/// So many do at a look (one update in six).
const SWAPS_AT_ONCE: usize = 2;
/// For so long after the last who had to wait the places are kept for who is on foot.
const WAITED_LATELY_MS: u64 = 20_000;
/// Farther than this nobody on foot is waited for with a driver's place: ten points on the screen.
const WALKER_WANTED_M: f32 = 150.0;

/// One who had a place for so long and did not come keeps it from nobody any more: a model that is not in this game.
const COMES_WITHIN_MS: u64 = 10_000;
/// Nobody farther off is made with fewer places left than this: over what has some of them go again, so that nobody comes
/// to go.
const WALKERS_LEAVE: i32 = PLACES_SHORT + 1;

/// Whom the camera had in view, and when last; since when who is not here has a place; and when somebody on foot last waited
/// for one.
#[derive(Debug)]
struct Walkers {
    looked_at: std::collections::BTreeMap<u32, u64>,
    has_a_place: std::collections::BTreeMap<u32, u64>,
    waited_ms: Option<u64>,
}

static WALKERS: Mutex<Walkers> = Mutex::new(Walkers {
    looked_at: std::collections::BTreeMap::new(),
    has_a_place: std::collections::BTreeMap::new(),
    waited_ms: None,
});

fn walkers() -> std::sync::MutexGuard<'static, Walkers> {
    WALKERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The clock of all this. (A test has its own: it goes through minutes in a moment.)
fn walkers_ms() -> u64 {
    #[cfg(test)]
    if let Some(ms) = leonida_walkers_tests::CLOCK.get() {
        return ms;
    }
    hook_monotonic_ms()
}

/// The camera: where it is and the way it looks.
type Camera = Option<([f32; 3], [f32; 3])>;

fn camera_now(base: u64, rvas: &RvaTable) -> Camera {
    trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead))
}

/// Whether the camera has `at` in view, or nearly. (Without a camera everything is.)
fn in_view(camera: Camera, at: [f32; 3]) -> bool {
    camera.is_none_or(|(eye, ahead)| {
        let way: [f32; 3] = std::array::from_fn(|i| at[i] - eye[i]);
        (0..3).map(|i| way[i] * ahead[i]).sum::<f32>() > 0.5 * dist3m(way, [0.0; 3])
    })
}

/// How much nearer the scope has what is looked at.
fn zoom_now() -> f32 {
    f32::from_bits(ZOOM.load(Ordering::Relaxed)).clamp(0.05, 1.0)
}

/// How far off somebody on foot counts as: the less, the sooner they have a place.
fn score(away: f32, seen: bool, zoom: f32) -> f32 {
    if seen { away * zoom } else { away * UNSEEN_FARTHER }
}

impl Walkers {
    /// At each update: whom the camera has in view.
    fn look(&mut self, slots: &[CoopWorldSyncSlot], camera: Camera, now_ms: u64) {
        self.looked_at.retain(|_, ms| now_ms.saturating_sub(*ms) < SEEN_LATELY_MS);
        for slot in slots.iter().filter(|s| !s.is_veh && in_view(camera, s.target_pos)) {
            self.looked_at.insert(slot.net_id, now_ms);
        }
    }

    fn does_not_come(&self, net_id: u32, now_ms: u64) -> bool {
        self.has_a_place.get(&net_id).is_some_and(|ms| now_ms.saturating_sub(*ms) >= COMES_WITHIN_MS)
    }

    fn score(&self, slot: &CoopWorldSyncSlot, player: [f32; 3]) -> f32 {
        score(on_the_map(slot.target_pos, player), self.looked_at.contains_key(&slot.net_id), zoom_now())
    }
}

/// The same, for the order in which they are asked for.
fn counts_as_far(slot: &CoopWorldSyncSlot, player: [f32; 3]) -> f32 {
    walkers().score(slot, player)
}

/// Whether somebody on foot waits for a place, or did a moment ago: the far cars go empty meanwhile.
fn people_wait() -> bool {
    walkers_by_view() && walkers().waited_ms.is_some_and(|ms| walkers_ms().saturating_sub(ms) < WAITED_LATELY_MS)
}

/// How far a car may be that has a driver, by the way there is on the map.
fn wheel_seen_m() -> f32 {
    WHEEL_SEEN_M / zoom_now()
}

/// Of those on foot who are not here, whom there is a place for: as many as there are over [`WALKERS_LEAVE`], who counts as
/// nearest first; by number, in order. `None`: it goes as it did.
fn who_comes_on_foot(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) -> Option<Vec<u32>> {
    if !walkers_by_view() {
        return None;
    }
    let now_ms = walkers_ms();
    let coming = crate::creation::coming();
    let places = free_for_walkers(base, rvas);
    let mut all = walkers();
    all.look(slots, camera_now(base, rvas), now_ms);
    let comes = |s: &CoopWorldSyncSlot| coming.binary_search(&coop_world_sync_spawn_key(s.net_id)).is_ok();
    let waits = |s: &&CoopWorldSyncSlot| !s.is_veh && s.ent_ptr <= 0x10000 && !is_left_out_dead(s) && !is_here_by_name(s) && !comes(s);
    let mut waiting: Vec<(f32, u32, f32)> =
        slots.iter().filter(waits).map(|s| (all.score(s, player), s.net_id, on_the_map(s.target_pos, player))).collect();
    waiting.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut who, mut n) = (Vec::new(), 0);
    for (_, net_id, away) in waiting {
        if all.does_not_come(net_id, now_ms) {
            who.push(net_id);
        } else if n < places {
            n += 1;
            who.push(net_id);
        } else if away <= WALKER_WANTED_M {
            all.waited_ms = Some(now_ms);
            break;
        }
    }
    who.sort_unstable();
    all.has_a_place.retain(|net_id, _| who.binary_search(net_id).is_ok());
    who.iter().for_each(|net_id| _ = all.has_a_place.entry(*net_id).or_insert(now_ms));
    Some(who)
}

/// How many places there are for who is on foot and not near.
fn free_for_walkers(base: u64, rvas: &RvaTable) -> usize {
    title_places_left(base, rvas, 1).saturating_sub(WALKERS_LEAVE).max(0) as usize
}

/// Of `here`, by their score, how many of the last give up their place for who waits, by theirs; both the nearest first.
/// `free`: so many places are free, or will be soon.
fn swaps(here: &[f32], waiting: &[f32], free: usize) -> usize {
    let pairs = here.iter().rev().zip(waiting.iter().skip(free));
    pairs.take_while(|(goes, comes)| **goes > **comes * SWAP_FARTHER).take(SWAPS_AT_ONCE).count()
}

/// Now and then: which of those on foot, by their place in `slots`, give theirs up for somebody who is seen more. `may`:
/// whether one can go at all. `missed`: so many have to go for want of places, whoever waits.
fn who_goes_on_foot(
    base: u64,
    rvas: &RvaTable,
    slots: &[CoopWorldSyncSlot],
    player: [f32; 3],
    may: impl Fn(&CoopWorldSyncSlot) -> bool,
    missed: usize,
) -> Vec<usize> {
    let now_ms = walkers_ms();
    let free = free_for_walkers(base, rvas) + how_many_leave(base, rvas, 1);
    let all = walkers();
    let is_looked_at = |s: &CoopWorldSyncSlot| all.looked_at.contains_key(&s.net_id);
    let mut here: Vec<(f32, usize)> = Vec::new();
    let mut waiting: Vec<f32> = Vec::new();
    for (i, s) in slots.iter().enumerate().filter(|(_, s)| !s.is_veh) {
        let away = on_the_map(s.target_pos, player);
        if s.ent_ptr <= 0x10000 {
            if !is_left_out_dead(s) && !is_here_by_name(s) && !all.does_not_come(s.net_id, now_ms) {
                waiting.push(all.score(s, player));
            }
        } else if away > WALKER_NEAR_M && !(is_looked_at(s) && away * zoom_now() <= SEEN_STAYS_M) && may(s) {
            here.push((all.score(s, player), i));
        }
    }
    drop(all);
    here.sort_by(|a, b| a.0.total_cmp(&b.0));
    waiting.sort_by(f32::total_cmp);
    let scores: Vec<f32> = here.iter().map(|one| one.0).collect();
    let n = missed.max(swaps(&scores, &waiting, free)).min(here.len());
    here.split_off(here.len() - n).into_iter().rev().map(|one| one.1).collect()
}

#[cfg(test)]
mod leonida_walkers_tests {
    use super::fake_title;
    use super::leonida_places_tests::{Guest, ME};
    use super::*;

    thread_local! {
        pub(super) static CLOCK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    }

    pub(super) fn begins_anew() {
        let mut all = walkers();
        (all.looked_at, all.has_a_place, all.waited_ms) = Default::default();
        CLOCK.set(Some(1));
    }

    const RINGS: [(f32, f32); 5] = [(4.0, 50.0), (50.0, 100.0), (100.0, 150.0), (150.0, 300.0), (300.0, 600.0)];
    /// As they were counted around a host in a busy street, and the cars that went by there as its guest had them.
    const ON_FOOT: [usize; 5] = [59, 94, 53, 8, 0];
    const CARS: [usize; 5] = [8, 9, 9, 24, 6];

    /// A guest in that street, who looks one way.
    fn street() -> Guest {
        let mut g = Guest::new(false);
        let mut dice = 77u64;
        let mut roll = move || {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut around = |(from, to): (f32, f32)| {
            let (away, turn) = (from + (to - from) * roll(), std::f32::consts::TAU * roll());
            [away * turn.cos(), away * turn.sin()]
        };
        for (ring, n) in RINGS.into_iter().zip(CARS) {
            (0..n).for_each(|_| {
                let ([x, y], net_id) = (around(ring), 1_000 + g.slots.len() as u32);
                g.drives_at(net_id, [ME[0] + x, ME[1] + y, ME[2]]);
            });
        }
        for (ring, n) in RINGS.into_iter().zip(ON_FOOT) {
            (0..n).for_each(|_| {
                let ([x, y], net_id) = (around(ring), 1 + g.slots.len() as u32);
                let at = [ME[0] + x, ME[1] + y, ME[2]];
                let slot = CoopWorldSyncSlot { last_vel: [0.0, 1.4, 0.0], ..leonida_streets_tests::slot(net_id, at) };
                g.slots.push(CoopWorldSyncSlot { is_veh: false, model_hash: 0xF00D, ..slot });
            });
        }
        g.looks([1.0, 0.0]);
        g
    }

    /// How many on foot are here and how many there are, from `from` to `to` metres away, in view or not.
    fn on_foot(g: &Guest, (from, to): (f32, f32), ahead: Option<f32>) -> (usize, usize) {
        let is = |s: &&CoopWorldSyncSlot| {
            let away = on_the_map(s.target_pos, ME);
            !s.is_veh && away >= from && away < to && ahead.is_none_or(|ahead| ahead * (s.target_pos[0] - ME[0]) > 0.6 * away)
        };
        (g.slots.iter().filter(is).filter(|s| s.ent_ptr != 0).count(), g.slots.iter().filter(is).count())
    }

    fn driven(g: &Guest, until: f32) -> (usize, usize) {
        let near = || g.slots.iter().filter(|s| s.is_veh && on_the_map(s.target_pos, ME) < until);
        (near().filter(|s| g.has_a_driver(s.ent_ptr)).count(), near().count())
    }

    /// The street where nobody was to be seen past 62 m. What the player looks at has its people to 100 m, everybody near is
    /// there whichever way they look, every car within 150 m has its driver, and nobody comes to go again.
    #[test]
    fn the_street_before_the_player_is_full_of_people() {
        let mut g = street();
        g.updates(1_500);
        let (seen, near, wheels) = (on_foot(&g, (0.0, 90.0), Some(1.0)), on_foot(&g, (0.0, WALKER_NEAR_M), None), driven(&g, 150.0));
        let taken = fake_title::places_taken(1).0;
        println!("in view to 90 m {seen:?}, near {near:?}, wheels {wheels:?}, all {:?}, {taken} places", on_foot(&g, (0.0, 400.0), None));
        assert!(seen.0 == seen.1 && seen.1 > 30, "{seen:?}");
        assert!(near.0 == near.1 && wheels.0 == wheels.1, "{near:?} {wheels:?}");
        assert!(taken <= 117, "{taken}");
        let (went, here) = (g.gave_up, on_foot(&g, (0.0, 400.0), None).0);
        g.updates(900);
        assert_eq!((g.gave_up, on_foot(&g, (0.0, 400.0), None).0), (went, here), "nobody comes to go again");

        // The player turns round: within ten seconds the street that way is as full, and nobody near went.
        g.looks([-1.0, 0.0]);
        g.updates(300);
        let (seen, near) = (on_foot(&g, (0.0, 80.0), Some(-1.0)), on_foot(&g, (0.0, WALKER_NEAR_M), None));
        println!("after the turn: in view to 80 m {seen:?}, near {near:?}, {} went", g.gave_up - went);
        assert!(seen.0 + 1 >= seen.1 && seen.1 > 25 && near.0 == near.1, "{seen:?} {near:?}");

        // As it was.
        drop(g);
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_WALKERS"));
        let mut g = street();
        g.updates(1_500);
        let (seen, far) = (on_foot(&g, (0.0, 90.0), Some(1.0)), on_foot(&g, (70.0, 400.0), None));
        println!("before: in view to 90 m {seen:?}, past 70 m {far:?}, wheels {:?}", driven(&g, 1_000.0));
        SAY_NO.with_borrow_mut(Vec::clear);
        assert!(seen.0 * 4 < seen.1 * 3 && far.0 * 10 < far.1, "before: {seen:?}, past 70 m {far:?}");
    }

    /// Where few are on foot the far cars have their drivers, as before; and one whose model never comes keeps nobody's place.
    #[test]
    fn an_empty_road_has_all_its_drivers() {
        let mut g = street();
        g.slots.retain(|s| s.is_veh || on_the_map(s.target_pos, ME) < 30.0);
        g.updates(900);
        let wheels = driven(&g, 1_000.0);
        assert_eq!(wheels.0, wheels.1);
        begins_anew();
        let mut all = walkers();
        all.has_a_place.insert(7, 1_000);
        assert_eq!([1_500, 11_000].map(|ms| all.does_not_come(7, ms)), [false, true]);
    }

    #[test]
    fn a_place_goes_to_who_is_seen_more_and_not_for_a_little() {
        // (The last two of those here count as 200 and 190 m off; who waits as 80, 90 and 170.)
        assert_eq!(swaps(&[60.0, 190.0, 200.0], &[80.0, 90.0, 170.0], 0), 2);
        assert_eq!(swaps(&[60.0, 190.0, 200.0], &[80.0, 90.0, 170.0], 1), 1, "one has a place already");
        assert_eq!(swaps(&[60.0, 190.0, 200.0], &[80.0, 90.0, 170.0], 2), 0, "170 is no reason for 200 to go");
        assert_eq!(swaps(&[60.0], &[], 0), 0);
        assert_eq!([score(100.0, true, 1.0), score(60.0, false, 1.0), score(100.0, true, 0.25)], [100.0, 120.0, 25.0]);
    }
}
