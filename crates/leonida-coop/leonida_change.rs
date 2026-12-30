// Whether a change of street is seen: included into `hook.rs`. Written for Leonida.
//
// The streets around a guest become the host's, or their own again, when the two come near each other or part. Nothing is to
// come or go before the guest's eyes then, and what a player says of it afterwards is not enough to find out what did. So
// both games say each change in the log, with how far the two were apart, and ten seconds later what came and went: how
// many, how far from the guest the nearest was, and where the camera looked; and the same of the ten seconds before, for a
// title makes and takes away its own all the time. The guest's game says what was there and what was not; the host's what it
// put on the guest's list and took off it.

/// What came and went is counted for this long before a change and after it.
const CHANGE_COUNTS_MS: u64 = 10_000;
/// So many of them are kept at the most.
const CHANGES_KEPT: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq)]
struct CameOrWent {
    ms: u64,
    came: bool,
    away: f32,
    /// Where the camera looked.
    seen: bool,
}

/// Some of those together: how many, the nearest, and the nearest where the camera looked.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Counted {
    many: usize,
    nearest: f32,
    seen: f32,
}

#[derive(Clone, Copy, Debug)]
struct ChangeSaid {
    ms: u64,
    before: [Counted; 2],
}

#[derive(Debug, Default)]
struct StreetChange {
    /// (Before a session it was the guest's own.)
    shares: bool,
    lately: std::collections::VecDeque<CameOrWent>,
    now: Option<ChangeSaid>,
}

impl StreetChange {
    fn note(&mut self, one: CameOrWent) {
        if self.lately.len() >= CHANGES_KEPT {
            self.lately.pop_front();
        }
        self.lately.push_back(one);
    }

    /// What came, and what went, since `from_ms`.
    fn counted(&self, from_ms: u64) -> [Counted; 2] {
        [true, false].map(|came| {
            let those = || self.lately.iter().filter(move |one| one.came == came && one.ms >= from_ms);
            let nearest = |of: &mut dyn Iterator<Item = &CameOrWent>| of.map(|one| one.away).fold(f32::INFINITY, f32::min);
            Counted { many: those().count(), nearest: nearest(&mut those()), seen: nearest(&mut those().filter(|one| one.seen)) }
        })
    }

    /// At each look, after what came and went was noted: whose the street is now. What there is to say: how long ago the
    /// change was, what came and went since, and in the ten seconds before it. And whether this is a change.
    fn is(&mut self, shares: bool, now_ms: u64) -> (Option<(u64, [Counted; 2], [Counted; 2])>, bool) {
        let changes = std::mem::replace(&mut self.shares, shares) != shares;
        let over = |c: &ChangeSaid| changes || now_ms.saturating_sub(c.ms) >= CHANGE_COUNTS_MS;
        let said = self.now.take_if(|c| over(c)).map(|c| (now_ms.saturating_sub(c.ms), self.counted(c.ms), c.before));
        self.lately.retain(|one| now_ms.saturating_sub(one.ms) <= 2 * CHANGE_COUNTS_MS);
        if changes {
            // (What this very look saw is of the change, not of what was before.)
            let before = StreetChange {
                lately: self.lately.iter().filter(|one| one.ms < now_ms).copied().collect(),
                ..Self::default()
            };
            self.now = Some(ChangeSaid { ms: now_ms, before: before.counted(now_ms.saturating_sub(CHANGE_COUNTS_MS)) });
        }
        (said, changes)
    }
}

/// In words. `camera`: whether it is known where it looked.
fn came_and_went([came, went]: [Counted; 2], camera: bool) -> String {
    let metres = |m: f32| if m.is_finite() { format!("{m:.0} m") } else { "none".to_owned() };
    let of = |what: &str, c: Counted| match (c.many, camera) {
        (0, _) => format!("none {what}"),
        (n, false) => format!("{n} {what}, the nearest at {}", metres(c.nearest)),
        (n, true) => format!("{n} {what}, the nearest at {}, where the camera looks {}", metres(c.nearest), metres(c.seen)),
    };
    format!("{}; {}", of("came", came), of("went", went))
}

/// So often the guest's game is looked at for it, as far as this; and one that is farther off neither came nor went, it may
/// only have crossed that.
const WATCH_MS: u64 = 250;
const WATCH_WITHIN_M: f32 = 640.0;
const WATCH_COUNTS_M: f32 = 600.0;

/// What is around a guest, vehicles and people: by address and the title's number, how far, and whether the camera looks
/// there.
#[derive(Debug, Default)]
struct Watch {
    looked_ms: u64,
    there: std::collections::BTreeMap<(u64, u32), (f32, bool)>,
    change: StreetChange,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

impl Watch {
    fn look(&mut self, there: std::collections::BTreeMap<(u64, u32), (f32, bool)>, shares: bool, now_ms: u64) -> (Option<String>, bool) {
        let first = self.looked_ms == 0;
        self.looked_ms = now_ms.max(1);
        let was = std::mem::replace(&mut self.there, there);
        if !first {
            let came = self.there.iter().filter(|(one, _)| !was.contains_key(one)).map(|(_, at)| (true, *at));
            let went = was.iter().filter(|(one, _)| !self.there.contains_key(one)).map(|(_, at)| (false, *at));
            for (came, (away, seen)) in came.chain(went).filter(|(_, (away, _))| *away <= WATCH_COUNTS_M) {
                self.change.note(CameOrWent { ms: now_ms, came, away, seen });
            }
        }
        let (said, changes) = self.change.is(shares, now_ms);
        let says = |(ms, since, before): (u64, [Counted; 2], [Counted; 2])| {
            let s = ms.div_ceil(1_000);
            format!("in the {s} s since: {}. In the 10 s before it: {}", came_and_went(since, true), came_and_went(before, true))
        };
        (said.map(says), changes)
    }
}

/// So near the host, for so long, with nothing of their street: they do not share it. (Nobody around them is said as well, and a street that is shared
/// comes within a few seconds.)
const BESIDE_THE_HOST_M: f32 = 150.0;
const KEEPS_THEM_AFTER_MS: u64 = 30_000;
/// Since when a guest is beside the host without their street; 0: they are not.
static WITHOUT_SINCE_MS: AtomicU64 = AtomicU64::new(0);

/// `apart`: how far the host is, none where that is not known. Gives since when it is so.
fn without_since(since_ms: u64, apart: Option<f32>, shares: bool, now_ms: u64) -> u64 {
    match apart {
        _ if shares => 0,
        Some(m) if m > BESIDE_THE_HOST_M => 0,
        Some(_) if since_ms == 0 => now_ms.max(1),
        // (Not known for a moment: as it was.)
        _ => since_ms,
    }
}

/// For a guest who takes the host's cars and people: whether the host keeps them to themselves, as far as it shows.
pub fn leonida_host_keeps_the_streets() -> bool {
    let since = WITHOUT_SINCE_MS.load(Ordering::Relaxed);
    since != 0
        && crate::coop::current_mode() == crate::coop::COOP_MODE_CLIENT
        && crate::coop::proximity_traffic_sync_enabled()
        && hook_monotonic_ms().saturating_sub(since) >= KEEPS_THEM_AFTER_MS
}

/// At each update of a guest's session: whether the streets are the host's now, and what is around.
fn watch_the_street(base: u64, rvas: &RvaTable, me: [f32; 3], shares: bool) {
    let apart = crate::coop::leonida_hosts_place().map(|host| on_the_map(host, me));
    let since = WITHOUT_SINCE_MS.load(Ordering::Relaxed);
    WITHOUT_SINCE_MS.store(without_since(since, apart, shares, hook_monotonic_ms()), Ordering::Relaxed);
    let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::coop::leonida_named_by_the_host() {
        *watch = None;
        return;
    }
    let (watch, now_ms) = (watch.get_or_insert_default(), hook_monotonic_ms());
    if watch.looked_ms != 0 && now_ms.saturating_sub(watch.looked_ms) < WATCH_MS {
        return;
    }
    let camera = trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead));
    let hidden = those_out_of_sight();
    let mut there = std::collections::BTreeMap::new();
    for pool in [rvas.vehicle_pool, rvas.ped_pool] {
        for (_, one) in trainer::find_nearby_entities_in_pool(base, rvas, pool, me, WATCH_WITHIN_M, &hidden, usize::MAX) {
            let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(one, rvas) else { continue };
            let seen = camera.is_some_and(|(eye, ahead)| {
                let way: [f32; 3] = std::array::from_fn(|i| at[i] - eye[i]);
                (0..3).map(|i| way[i] * ahead[i]).sum::<f32>() >= CENSUS_IN_VIEW * dist3m(way, [0.0; 3])
            });
            there.insert((one, entity_number(rvas, one)), (on_the_map(at, me), seen));
        }
    }
    let (said, changes) = watch.look(there, shares, now_ms);
    if let Some(said) = said {
        tracing::info!("online, the last change of street, {said}");
    }
    if changes {
        let whose = if shares { "the host's" } else { "this game's own" };
        let apart = crate::coop::leonida_hosts_place().map_or("not known how far".to_owned(), |host| format!("{:.0} m", on_the_map(host, me)));
        let both = if shares && has_both().is_some() { ", and its own where the host has none" } else { "" };
        tracing::info!("online: the street around here is {whose} from now on{both}; the host is {apart} away");
    }
}

impl View {
    /// At the host's, at each choice: what was put on this guest's list and taken off it, and how far from them.
    fn note_the_change(&mut self, came: &[f32], went: &[f32], apart: f32, keeps: bool, now_ms: u64) {
        for (came, all) in [(true, came), (false, went)] {
            all.iter().for_each(|away| self.change.note(CameOrWent { ms: now_ms, came, away: *away, seen: false }));
        }
        let (said, changes) = self.change.is(self.shares, now_ms);
        if let Some((ms, since, before)) = said {
            tracing::info!(
                "online, the last change of street of player {:08x}, on their list in the {} s since: {}. In the 10 s before it: {}",
                self.guest, ms.div_ceil(1_000), came_and_went(since, false), came_and_went(before, false),
            );
        }
        if changes {
            let whose = if self.shares { "this game's" } else { "their own" };
            let both = if self.shares && keeps { ", and their own where this one has none" } else { "" };
            tracing::info!("online: the street around player {:08x} is {whose} from now on{both}; they are {apart:.0} m away", self.guest);
        }
    }
}

#[cfg(test)]
mod leonida_change_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    #[test]
    fn a_host_who_keeps_the_street_is_known_by_being_beside_them_without_it() {
        assert_eq!(without_since(0, Some(3.0), false, 5_000), 5_000);
        assert_eq!(without_since(5_000, Some(140.0), false, 9_000), 5_000);
        assert_eq!(without_since(5_000, None, false, 9_000), 5_000, "not known for a moment");
        // Their street came, or the two are apart; alone, and before the host is anywhere, there is nothing to wait for.
        assert_eq!(without_since(5_000, Some(3.0), true, 9_000), 0);
        assert_eq!(without_since(5_000, Some(210.0), false, 9_000), 0);
        assert_eq!(without_since(0, None, false, 9_000), 0);
    }

    #[test]
    fn a_change_of_street_is_told_with_what_came_and_went_after_it_and_before() {
        let mut change = StreetChange::default();
        let mut now = 0;
        let mut look = |change: &mut StreetChange, shares: bool, these: &[(bool, f32, bool)]| {
            now += 250;
            these.iter().for_each(|&(came, away, seen)| change.note(CameOrWent { ms: now, came, away, seen }));
            change.is(shares, now)
        };
        look(&mut change, false, &[(true, 90.0, true)]);
        for _ in 0..60 {
            assert_eq!(look(&mut change, false, &[]), (None, false));
        }
        // (That first one is longer ago than what is told.)
        look(&mut change, false, &[(false, 200.0, false)]);
        assert_eq!(look(&mut change, true, &[(false, 260.0, true), (false, 250.0, false)]), (None, true));
        look(&mut change, true, &[(true, 310.0, true), (true, 300.0, false), (true, 420.0, true)]);
        let mut said = None;
        for _ in 0..45 {
            said = said.or(look(&mut change, true, &[]).0);
        }
        let (ms, since, before) = said.expect("it is told");
        let of = |many, nearest, seen| Counted { many, nearest, seen };
        let none = of(0, f32::INFINITY, f32::INFINITY);
        assert_eq!((ms, since, before), (10_000, [of(3, 300.0, 310.0), of(2, 250.0, 260.0)], [none, of(1, 200.0, f32::INFINITY)]));
        assert_eq!(
            came_and_went(since, true),
            "3 came, the nearest at 300 m, where the camera looks 310 m; 2 went, the nearest at 250 m, where the camera looks 260 m"
        );
        assert_eq!(came_and_went(before, false), "none came; 1 went, the nearest at 200 m");
        // Back again before its time is over: the one is told, and the next begins.
        look(&mut change, false, &[]);
        look(&mut change, false, &[(true, 12.0, true)]);
        let (said, changes) = look(&mut change, true, &[(false, 13.0, true)]);
        let (ms, since, _) = said.unwrap();
        assert_eq!((changes, ms, since[0].many, since[1].many), (true, 500, 1, 1));
    }

    #[test]
    #[ignore = "a measurement: how long a look takes, four a second"]
    fn far_the_table_of_a_change() {
        let t = title();
        const HERE: [f32; 3] = [500.0, 500.0, 20.0];
        t.player(HERE);
        for i in 0..790 {
            let kind = if i < 450 { Kind::Vehicle } else { Kind::Ped };
            t.make(kind, [HERE[0] + (i % 29) as f32 * 15.0, HERE[1] + (i / 29) as f32 * 15.0, HERE[2]]);
        }
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[1], &[]);
        *WATCH.lock().unwrap() = None;
        let began = Instant::now();
        for _ in 0..200 {
            WATCH.lock().unwrap().iter_mut().for_each(|watch| watch.looked_ms = 0);
            watch_the_street(BASE, &t.table, HERE, true);
        }
        println!("  a look at 790 for a change of street: {:.3} ms", began.elapsed().as_secs_f32() * 5.0);
        crate::coop::leonida_forget_named_for_tests();
        crate::coop::leonida_the_hosts_streets_for_tests(false);
    }

    /// The guest's game: one of the host's that appears 90 m ahead and one of its own that is gone 40 m away are told with
    /// that, and what only drove out of what is looked at is not.
    #[test]
    fn the_guests_game_says_what_was_seen_to_come_and_go() {
        let t = title();
        const HERE: [f32; 3] = [500.0, 500.0, 20.0];
        let at = |x: f32| [HERE[0] + x, HERE[1], HERE[2]];
        t.player(HERE);
        let own = t.make(Kind::Vehicle, at(40.0));
        let leaves = t.make(Kind::Vehicle, at(630.0));
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[1], &[]);
        *WATCH.lock().unwrap() = None;
        let look = |shares: bool| {
            if let Some(watch) = WATCH.lock().unwrap().as_mut() {
                watch.looked_ms = 1;
            }
            // (The title was on for longer than a look is good for.)
            while hook_monotonic_ms() < WATCH_MS + 2 {
                std::thread::sleep(Duration::from_millis(5));
            }
            watch_the_street(BASE, &t.table, HERE, shares);
            WATCH.lock().unwrap().as_ref().unwrap().change.counted(0).map(|c| (c.many, c.nearest))
        };
        assert_eq!(look(false), [(0, f32::INFINITY); 2]);
        t.make(Kind::Vehicle, at(90.0));
        fake_title::remove(own);
        fake_title::set_place(leaves, at(650.0));
        assert_eq!(look(true), [(1, 90.0), (1, 40.0)]);
        assert!(WATCH.lock().unwrap().as_ref().unwrap().change.now.is_some(), "and that is a change");
        crate::coop::leonida_forget_named_for_tests();
        watch_the_street(BASE, &t.table, HERE, false);
        assert!(WATCH.lock().unwrap().is_none(), "no session: nothing is kept");
        crate::coop::leonida_the_hosts_streets_for_tests(false);
    }
}
