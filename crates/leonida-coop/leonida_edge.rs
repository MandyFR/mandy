// Two streets at the same time, each where its game has one: the guest's side, included into `hook.rs`. Written for Leonida.
//
// The streets around a guest were the host's within 200 m of the host, until 235 m, and all their own beyond: at 130 km/h
// that is five seconds behind the host, and each time the whole street changed at once. To push that distance out alone
// makes it worse: a title makes a street around its own player only, cars that go as far as 300 m and people as far as
// 150 m, so a guest farther behind would have the host's street where the host's game has nothing, and none of their own.
//
// So there are both ([`Edge`]: from 560 m on, until 600). Within a circle around the host things are the host's, out of it
// the guest's own ([`OwnStreet::is_the_hosts`]); the guest's title makes as much as the part of its own circle that lies
// outside ([`own_part`]). The edge goes over the things one by one, and it is 260 m from the guest already when the host's
// street begins or ends for them. What drives before the guest's eyes when the edge goes over it stays until they do not
// see it.
//
// A host that goes by this says so with its list: what stands is its own within 300 m, and not within 600 (`leonida_all.rs`).

use menyoo_mp_proto::edge::{CARS_GO_M, Edge, PEOPLE_ARE_M};

/// `LEONIDA_ONLINE_TWO_STREETS=1`, on both PCs. Off until it was tried in the game.
pub(crate) fn leonida_two_streets() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    #[cfg(test)]
    if TWO_FOR_TESTS.load(Ordering::SeqCst) {
        return true;
    }
    *ON.get_or_init(|| switched("LEONIDA_ONLINE_TWO_STREETS", "1")) && leonida_all_is_told()
}

#[cfg(test)]
pub(crate) static TWO_FOR_TESTS: AtomicBool = AtomicBool::new(false);

/// So near before the camera something of the guest's own is left where it goes, though it is in the host's circle by now.
const LIVES_ON_M: f32 = 120.0;
/// Where the host was is good for so long, while the session is in use by another thread.
const HOST_WAS_MS: u64 = 1_000;

/// At a guest's who has the host's street and their own beside it.
#[derive(Clone, Copy, Debug)]
struct OwnStreet {
    host: [f32; 3],
    host_ms: u64,
    /// The camera's place and the way it looks.
    view: Option<([f32; 3], [f32; 3])>,
}

static OWN_STREET: Mutex<Option<OwnStreet>> = Mutex::new(None);

/// The part of a circle of `far` metres around one that lies outside the same circle around another, `apart` metres away.
fn own_part(apart: f32, far: f32) -> f32 {
    let half = (apart / (2.0 * far)).clamp(0.0, 1.0);
    let common = 2.0 / std::f32::consts::PI * (half.acos() - half * (1.0 - half * half).sqrt());
    1.0 - common
}

/// At a guest's: where the host was by its last list, if that has the guest's own street go on beside the host's.
fn has_both() -> Option<[f32; 2]> {
    if !leonida_two_streets() || !crate::coop::leonida_named_by_the_host() {
        return None;
    }
    crate::coop::leonida_told_all().filter(|(_, stands)| *stands == CARS_GO_M).map(|told| told.0)
}

impl OwnStreet {
    /// At an update: where the host is, if the guest's own street goes on beside the host's.
    fn follow(was: Option<Self>, base: u64, rvas: &RvaTable, now_ms: u64) -> Option<Self> {
        let [x, y] = has_both()?;
        let view = trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead));
        let was = was.filter(|w| now_ms.saturating_sub(w.host_ms) < HOST_WAS_MS);
        Some(match (crate::coop::leonida_hosts_place(), was) {
            (Some(host), _) => Self { host, host_ms: now_ms, view },
            (None, Some(was)) => Self { view, ..was },
            // (As the list has it: a second old, by then the host is fifty metres on.)
            (None, None) => Self { host: [x, y, 0.0], host_ms: now_ms, view },
        })
    }

    /// Whether what goes or walks at `at` is the host's to have there, so that one of the guest's own has to go.
    fn is_the_hosts(&self, at: [f32; 3], person: bool) -> bool {
        if on_the_map(at, self.host) > if person { PEOPLE_ARE_M } else { CARS_GO_M } {
            return false;
        }
        !self.view.is_some_and(|(eye, ahead)| {
            let way: [f32; 3] = std::array::from_fn(|i| at[i] - eye[i]);
            let away = dist3m(way, [0.0; 3]);
            away < LIVES_ON_M && (0..3).map(|i| way[i] * ahead[i]).sum::<f32>() > 0.5 * away
        })
    }

    /// How much of its cars and of its people the guest's title makes itself. None where what the host has none of begins far
    /// from the guest: the title does not make things that far, and what it makes instead would be taken away again.
    fn density(&self, player: [f32; 3]) -> [f32; 2] {
        let apart = on_the_map(self.host, player);
        [CARS_GO_M, PEOPLE_ARE_M].map(|far| if apart < far / 3.0 { 0.0 } else { own_part(apart, far) })
    }
}

/// Whether one of the guest's own that goes at `at`, or walks there, is left to itself while the host's street is around.
fn own_goes_on(at: [f32; 3], person: bool) -> bool {
    OWN_STREET.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|street| !street.is_the_hosts(at, person))
}

/// At each update, while the streets are the host's: how much the guest's title makes. Nothing, or what the host's game has
/// none of; and of parked cars all, as long as the title has the order that none parks in the host's circle.
fn set_own_density(base: u64, rvas: &RvaTable, player: [f32; 3]) {
    let mut own = OWN_STREET.lock().unwrap_or_else(|e| e.into_inner());
    *own = OwnStreet::follow(own.take(), base, rvas, hook_monotonic_ms());
    let [cars, people] = own.map_or([0.0; 2], |street| street.density(player));
    drop(own);
    let asked = |bits: &AtomicU32| f32::from_bits(bits.load(Ordering::Relaxed));
    let _ = trainer::direct_set_ped_density(base, rvas, people * asked(&PED_DENSITY_BITS));
    let _ = trainer::direct_set_veh_density(base, rvas, cars * asked(&VEH_DENSITY_BITS));
    if cars > 0.0 {
        for rva in [rvas.veh_parked_density_frame, rvas.veh_parked_density_persist].into_iter().filter(|rva| *rva != 0) {
            let _ = trainer::safe_write::<f32>((base + rva) as usize, 0.0);
        }
    }
    park_beyond_the_hosts(base, rvas);
}

#[cfg(test)]
mod leonida_edge_tests {
    use super::fake_title::{self, BASE, Kind, title};
    use super::*;

    const HOST: [f32; 3] = [1_000.0, 1_000.0, 20.0];

    fn at(x: f32) -> [f32; 3] {
        [HOST[0] + x, HOST[1], HOST[2]]
    }

    fn two(on: bool) {
        TWO_FOR_TESTS.store(on, Ordering::SeqCst);
    }

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, from: f32, to: f32) -> f32 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            from + (to - from) * ((self.0 >> 40) as f32 / (1u64 << 24) as f32)
        }
    }

    /// How far apart two are who drive one behind the other for ten minutes, ten times a second. The one behind keeps one
    /// and a half to three seconds; every one to three minutes something holds them for so long (a light in town, a knock or a
    /// car in the way on a fast road), and then they catch up, a quarter faster. The figures are taken, not measured; held
    /// more often than that they never catch up.
    fn one_behind_the_other(kmh: f32, held_s: (f32, f32), seed: u64) -> Vec<f32> {
        let (mut dice, mps) = (Dice(seed), kmh / 3.6);
        let keeps = dice.roll(1.5, 3.0) * mps;
        let (mut gap, mut next, mut held, mut all) = (keeps, dice.roll(60.0, 180.0), 0.0f32, Vec::new());
        for i in 0..6_000 {
            let s = i as f32 / 10.0;
            if s >= next {
                held = dice.roll(held_s.0, held_s.1);
                next = s + held + dice.roll(60.0, 180.0);
            }
            if held > 0.0 {
                held -= 0.1;
                gap += mps * 0.1;
            } else {
                gap = (gap - mps / 4.0 * 0.1).max(keeps);
            }
            all.push(gap);
        }
        all
    }

    /// How often a minute the street of the one behind changes.
    fn changes(kmh: f32, held_s: (f32, f32), keeps: bool) -> f32 {
        let mut changes = 0;
        for seed in 1..=20 {
            let mut edge = Edge::default();
            edge.follow(0.0, 0.0, keeps, 0);
            for (i, gap) in one_behind_the_other(kmh, held_s, seed * 7_919).into_iter().enumerate() {
                let had = edge.shares;
                changes += usize::from(had != edge.follow(gap, 0.0, keeps, i as u64 * 100));
            }
        }
        changes as f32 / 200.0
    }

    /// Two who follow each other stay in one street, where it changed every few minutes.
    #[test]
    fn who_follows_the_host_by_car_keeps_the_street() {
        for (kmh, held) in [(50.0, (5.0, 25.0)), (90.0, (3.0, 15.0)), (130.0, (2.0, 10.0)), (160.0, (2.0, 10.0)), (200.0, (2.0, 8.0))] {
            let (was, is) = (changes(kmh, held, false), changes(kmh, held, true));
            assert!(was > 0.1 && is < was / 8.0, "{kmh} km/h: {was} times a minute, now {is}");
        }
    }

    #[test]
    fn as_much_is_made_as_the_host_has_none_of() {
        assert!(own_part(0.0, 300.0).abs() < 1e-3 && (own_part(600.0, 300.0) - 1.0).abs() < 1e-3);
        assert!((own_part(300.0, 300.0) - 0.609).abs() < 0.005, "{}", own_part(300.0, 300.0));
        let parts: Vec<f32> = (0..70).map(|i| own_part(i as f32 * 10.0, 300.0)).collect();
        assert!(parts.windows(2).all(|w| w[0] <= w[1] + 1e-6));
        // Side by side nothing, though a little of the circle's far edge lies outside.
        let street = OwnStreet { host: HOST, host_ms: 1, view: None };
        assert_eq!(street.density(at(45.0)), [0.0; 2]);
        let [cars, people] = street.density(at(80.0));
        assert!(cars == 0.0 && (0.2..0.4).contains(&people), "{people}");
        assert!(street.density(at(110.0))[0] > 0.2 && street.density(at(700.0)) == [1.0; 2]);
    }

    /// The host has a street of cars and people around it, and a guest is 400 m away: a game with a street of its own has the
    /// host's all the same, and what is parked within 300 m of the host; an older one, and one without the switch on this PC,
    /// has nothing of it, and beside the host all that is parked as ever.
    #[test]
    fn a_guest_further_off_has_the_hosts_street_if_their_own_goes_on() {
        let t = title();
        t.player(HOST);
        let not = NotTold { vehicles: &[], people: &[], places: &[], models: &[], own_model: 5, driven: &[] };
        let cars: Vec<u64> = [20.0, 150.0, 290.0, 330.0].map(|x| t.make(Kind::Vehicle, at(x))).to_vec();
        cars.iter().for_each(|car| fake_title::set_model(*car, 11));
        let told = |x: f32, says: bool, here: bool| {
            two(here);
            crate::coop::leonida_keeps_its_own_for_tests(if says { &[9] } else { &[] });
            let guest = crate::coop::FarGuest { id: 9, at: at(x), room: 900, all: Some((500, 400)) };
            let mut side = HostSide::new();
            let mut lists = Vec::new();
            for ms in (1_000..4_000).step_by(100) {
                lists.extend(side.picture(&t.table, HOST, &not, &[guest], ms).remove(0).named.map(|n| n.2));
            }
            two(false);
            let all: Vec<bool> = cars.iter().map(|car| side.views.of[0].told.contains_key(&fake_title::number(*car))).collect();
            (lists.pop().unwrap(), side.views.of[0].stands.unwrap().1, all)
        };
        assert_eq!(told(400.0, true, true), (true, 300, vec![true, true, true, false]));
        for (says, here) in [(false, true), (true, false)] {
            assert_eq!(told(400.0, says, here), (false, 0, vec![false; 4]));
            assert_eq!(told(20.0, says, here), (true, 600, vec![true; 4]));
        }
        crate::coop::leonida_keeps_its_own_for_tests(&[]);
    }

    /// A session of the tests in which the host told this guest all, what stands within so far of it.
    fn told(stands: u16) {
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[1], &[]);
        crate::coop::leonida_told_all_for_tests([HOST[0] as i32, HOST[1] as i32], stands);
    }

    fn over() {
        two(false);
        *OWN_STREET.lock().unwrap() = None;
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_forget_named_for_tests();
    }

    /// At the guest's, 300 m from the host: the title makes cars for the part of its circle that lies out of the host's,
    /// people as ever, for the host's are not as far, and parks cars once it has the order for the host's circle. With one
    /// street, on either PC, it makes nothing.
    #[test]
    fn the_guests_title_makes_what_the_host_has_none_of() {
        let mut t = title();
        *NOTHING_PARKED.lock().unwrap() = None;
        let me = t.player(at(300.0));
        let kept: &'static mut [f32; 4] = Box::leak(Box::new([0.5; 4]));
        let place: [u64; 3] = std::array::from_fn(|i| &raw const kept[i] as u64 - BASE);
        (t.table.veh_traffic_density_frame, t.table.veh_parked_density_frame) = (place[0], place[1]);
        t.table.ped_density_mult_1 = place[2];
        let now = |on: bool, stands: u16| {
            two(on);
            told(stands);
            set_own_density(BASE, &t.table, fake_title::place(me));
            place.map(|at| (trainer::safe_read::<f32>((BASE + at) as usize).unwrap() * 100.0).round())
        };
        assert_eq!(now(true, 300), [61.0, 0.0, 100.0], "there is no order yet: none is parked");
        keep_parked_cars_out(BASE, &t.table, fake_title::place(me));
        assert_eq!(fake_title::orders_given(), [([HOST[0], HOST[1], HOST[2]], 340.0)]);
        assert_eq!(now(true, 300), [61.0, 100.0, 100.0]);
        // It follows the host as the circle of an older host does, and no sooner.
        crate::coop::leonida_told_all_for_tests([HOST[0] as i32 + 30, HOST[1] as i32], 300);
        keep_parked_cars_out(BASE, &t.table, fake_title::place(me));
        assert_eq!(fake_title::orders_given(), [([HOST[0], HOST[1], HOST[2]], 340.0)]);
        // Whose own goes on, and whose does not.
        let own = |x: f32, person: bool| own_goes_on(at(x), person);
        assert!(own(310.0, false) && !own(290.0, false) && own(160.0, true) && !own(140.0, true));
        for (on, stands) in [(false, 300), (true, 600)] {
            assert_eq!(now(on, stands)[0], 0.0);
            assert_eq!(now(on, stands)[2], 0.0);
            assert!(!own(310.0, false) && !own(160.0, true));
        }
        cars_park_again(BASE, &t.table);
        over();
    }

    /// The engine's own pass over the guest's streets, at 200 m from the host: of the guest's own what goes or walks within
    /// the host's circle is taken away, with who sits in it, and what is out of it stays. With one street all of it goes.
    #[test]
    fn the_guests_own_stays_where_the_host_has_none() {
        let t = title();
        *NOTHING_PARKED.lock().unwrap() = None;
        let me = t.player(at(200.0));
        let drives = |x: f32| {
            let (car, driver) = (t.make(Kind::Vehicle, at(x)), t.make(Kind::Ped, at(x)));
            t.sit(driver, car, 0);
            [car, driver]
        };
        let (inside, outside) = (drives(270.0), drives(330.0));
        let (near_them, far_from_them) = (t.make(Kind::Ped, at(120.0)), t.make(Kind::Ped, at(260.0)));
        let all = [inside[0], inside[1], near_them, outside[0], outside[1], far_from_them];
        let passes = |on: bool| {
            two(on);
            told(300);
            set_own_density(BASE, &t.table, at(200.0));
            for tick in (0..400).step_by(8) {
                take_own_streets_away(BASE, &t.table, tick, me, 0, 0, at(200.0), &[me], 0);
            }
            all.map(|one| t.live(one))
        };
        assert_eq!(passes(true), [false, false, false, true, true, true]);
        assert_eq!(passes(false), [false; 6]);
        cars_park_again(BASE, &t.table);
        over();
    }

    /// Wherever the guest is, what goes at a place is the host's or their own, and not both or none; and what they look at
    /// does not go before their eyes.
    #[test]
    fn what_goes_is_the_hosts_within_its_circle_and_the_guests_own_out_of_it() {
        let own = |x: f32, person: bool, view| !OwnStreet { host: HOST, host_ms: 1, view }.is_the_hosts(at(x), person);
        assert!(!own(290.0, false, None) && own(310.0, false, None));
        assert!(!own(140.0, true, None) && own(160.0, true, None));
        let looks = Some((at(330.0), [-1.0, 0.0, 0.0]));
        assert!(own(270.0, false, looks) && !own(200.0, false, looks), "until it is far, or out of sight");
        assert!(!own(270.0, false, Some((at(330.0), [1.0, 0.0, 0.0]))));
    }
}
