// The bench of two engines (`leonida_duo_tests.rs`), for what is seen at a guest's of a way: a player's car, and one of the
// host's streets, that brake hard, turn at a crossing and set off from a light, and an aircraft at 80 m/s; the host's game
// with 20 to 40 uneven pictures a second, on a line that loses. Included into that module. Written for Leonida.
//
// How far off one is *now* is not what the eye sees: a car that is shown a tenth of a second late is two metres off, and goes
// as it went. So what is measured is how far it is from the way that was truly taken, how late it is on it, and how often it
// leaps.
//
//     cargo test -p leonida-coop --lib -- --ignored --nocapture duo_the_ways

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bit {
    Light,
    Corner,
    Brake,
    /// On the way from one to the other.
    Road,
    Flight,
}

const BITS: [(Bit, &str); 5] = [
    (Bit::Light, "part d'un feu"),
    (Bit::Corner, "tourne au carrefour"),
    (Bit::Brake, "freine fort"),
    (Bit::Road, "roule"),
    (Bit::Flight, "avion 80 m/s"),
];

/// The true way, a place a millisecond.
struct Way {
    places: Vec<([f32; 3], [f32; 3], f32, f32)>,
    bits: Vec<Bit>,
}

impl Way {
    /// Around a block: what, for how long in ms, pulling or braking by how much, and turning how fast.
    fn block(times: usize) -> Self {
        let around = [
            (Bit::Light, 3_500, 4.0, 0.0),
            (Bit::Road, 500, 0.0, 0.0),
            (Bit::Road, 1_000, -5.0, 0.0),
            (Bit::Corner, 1_200, 0.0, 75.0),
            (Bit::Corner, 300, 4.0, 0.0),
            (Bit::Road, 2_950, 4.0, 0.0),
            (Bit::Road, 500, 0.0, 0.0),
            (Bit::Brake, 2_450, -9.0, 0.0),
            (Bit::Brake, 700, 0.0, 0.0),
            (Bit::Road, 600, 0.0, 0.0),
        ];
        Self::of(0.0, &around.repeat(times))
    }

    fn flight(turns: usize) -> Self {
        Self::of(80.0, &[(Bit::Flight, 2_000, 0.0, 0.0), (Bit::Flight, 3_000, 0.0, 9.0), (Bit::Flight, 3_000, 0.0, -9.0)].repeat(turns))
    }

    fn of(mut speed: f32, bits: &[(Bit, usize, f32, f32)]) -> Self {
        let mut way = Self { places: Vec::new(), bits: Vec::new() };
        let (mut x, mut y, mut nose, mut rate) = (0.0f64, 0.0f64, 0.0f32, 0.0f32);
        for &(bit, ms, pull, turn) in bits {
            for _ in 0..ms {
                speed = (speed + pull * 0.001).max(0.0);
                rate = toward(rate, turn, 0.4);
                nose += rate * 0.001;
                let (sin, cos) = nose.to_radians().sin_cos();
                let vel = [-sin * speed, cos * speed, 0.0];
                (x, y) = (x + f64::from(vel[0]) * 0.001, y + f64::from(vel[1]) * 0.001);
                way.places.push((add([x as f32, y as f32, 0.0], lane(0)), vel, nose.rem_euclid(360.0), rate));
                way.bits.push(bit);
            }
        }
        way
    }

    fn at(&self, ms: f64) -> ([f32; 3], [f32; 3], f32, f32) {
        let last = (self.places.len() - 1) as f64;
        let ms = ms.clamp(0.0, last);
        let (a, b) = (self.places[ms as usize], self.places[(ms.ceil()) as usize]);
        let part = ms.fract() as f32;
        (std::array::from_fn(|c| a.0[c] + (b.0[c] - a.0[c]) * part), a.1, a.2, a.3)
    }
}

/// How the pictures of the host's game come.
#[derive(Clone, Copy, Debug)]
struct Pictures {
    /// How long one takes, at the least and at the most, in ms.
    each_ms: [f64; 2],
    /// Every so often, in ms, one takes so long (0: never), of which the title makes up for 100.
    hitch_ms: u64,
    hitch_takes: u64,
}

const EVEN: Pictures = Pictures { each_ms: [15.0, 18.0], hitch_ms: 0, hitch_takes: 0 };
const UNEVEN: Pictures = Pictures { each_ms: [25.0, 50.0], hitch_ms: 0, hitch_takes: 0 };
const SHORT_HITCHES: Pictures = Pictures { each_ms: [25.0, 50.0], hitch_ms: 3_700, hitch_takes: 150 };
const HITCHES: Pictures = Pictures { each_ms: [25.0, 50.0], hitch_ms: 3_700, hitch_takes: 260 };

/// How a way was seen.
#[derive(Clone, Copy, Debug, Default)]
struct WaySeen {
    /// Metres from the way that was taken, in the mean and at the worst.
    off_m: [f32; 2],
    late_ms: f32,
    /// Metres from where it is at that moment, in the mean and at the worst.
    now_m: [f32; 2],
    /// Pictures at which it went 10 cm more or less than it did.
    leaps: usize,
    /// Those at which its speed changed as no car's does, by over 40 m/s², and the most it changed by, in m/s.
    jolts: usize,
    jolt: f32,
    secs: f32,
}

/// What is looked at.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Looked {
    /// The host's own vehicle, this far from the guest.
    Player(f32),
    Street,
    /// One of the host's streets, that the guest drives beside.
    Beside,
}

fn see_the_way(s: &mut Session, way: &Way, looked: Looked, net: Net, pictures: Pictures, guest_fps: f64) -> Vec<(Bit, WaySeen)> {
    s.net = net;
    s.frames(&[30.0, guest_fps]);
    s.uneven = Some(pictures.each_ms);
    let (id, from) = (s.engines[0].id, s.t);
    // When each picture of the host's began, and how far its game was; what it reads is what the one before made.
    let mut played: Vec<(u64, f64)> = vec![(0, 0.0)];
    let mut standing_until = 0u64;
    let mut looked_at = 0u64;
    let mut next_hitch = pictures.hitch_ms;
    let mut looks: Vec<(u64, [f32; 3])> = Vec::new();
    let mut busy = Dice(5);
    let secs = way.places.len() as u64;
    let plays = |i: usize, t: u64| {
        let t = t - from;
        if i == 1 {
            let game = played.last().unwrap().1;
            let (pos, vel, yaw, _) = way.at(game);
            let aside = match looked {
                Looked::Player(away) => [0.0, 0.0, away],
                Looked::Street => [10.0, 0.0, 40.0],
                Looked::Beside => [5.0, 0.0, 0.0],
            };
            return Some(Me { pos: add(pos, aside), vel, yaw, in_vehicle: true, seat: 0, weapon: FIST, flags: ACT_IN_VEH, ..Me::default() });
        }
        if t < standing_until {
            return None;
        }
        if pictures.hitch_ms > 0 && t >= next_hitch {
            (next_hitch, standing_until) = (t + pictures.hitch_ms, t + pictures.hitch_takes);
            return None;
        }
        let (_, was) = *played.last().unwrap();
        let (pos, vel, yaw, turns) = way.at(was);
        // (The title moves its world on by its own clock, which it looks at up to three milliseconds before this.)
        let began = t.saturating_sub((busy.part() * 3.0) as u64);
        let passed = began.saturating_sub(std::mem::replace(&mut looked_at, began));
        played.push((t, was + (passed as f64).min(100.0)));
        let mut me = Me { pos, vel, yaw, in_vehicle: true, seat: 0, weapon: FIST, flags: ACT_IN_VEH, ..Me::default() };
        (me.title_turns, me.title_ms, me.yaw_rate) = (Some(turns), (began + 400_000) as u32, turns);
        if matches!(looked, Looked::Street | Looked::Beside) {
            me.pos[2] += 40.0;
            me.cars = vec![(1, pos, vel, yaw)];
        }
        Some(me)
    };
    s.run(secs, plays, |i, t, seen| {
        if i != 1 {
            return;
        }
        let is = match looked {
            Looked::Player(_) => seen.peers.iter().find(|p| p.id == id && p.in_vehicle).map(|p| p.drawn),
            Looked::Street | Looked::Beside => seen.cars.first().map(|c| c.1),
        };
        looks.extend(is.map(|is| (t - from, is)));
    });
    s.uneven = None;
    // How far the host's game was at any moment: a picture shows what the one before it made.
    let game = |t: f64| {
        let i = played.partition_point(|p| p.0 as f64 <= t).max(1);
        let (a, b) = (played[i - 1], played.get(i).copied().unwrap_or(played[i - 1]));
        if b.0 == a.0 { a.1 } else { a.1 + (b.1 - a.1) * ((t - a.0 as f64) / (b.0 - a.0) as f64).min(1.0) }
    };
    let right = |t: f64| way.at(game(t)).0;
    // (`MANDY_DUO_TRACE=1`: how the first hitches were seen, picture by picture.)
    if std::env::var_os("MANDY_DUO_TRACE").is_some() && pictures.hitch_ms > 0 {
        for w in looks.windows(2).filter(|w| (7_300..8_300).contains(&w[1].0)) {
            let (t, is) = w[1];
            let on = |p: [f32; 3]| dist3(p, right(7_300.0));
            println!("{looked:?} {t} : la {:7.2}  vue {:7.2}  a {:6.1} m/s", on(right(t as f64)), on(is), dist3(is, w[0].1) * 1000.0 / (t - w[0].0).max(1) as f32);
        }
    }
    let marks = BITS.iter().filter_map(|(bit, _)| {
        // (The first second and a half all is new.)
        let here: Vec<usize> = (1..looks.len()).filter(|&i| looks[i].0 > 1_500 && way.bits[game(looks[i].0 as f64) as usize] == *bit).collect();
        let lates: Vec<(f32, f32)> = here.iter().map(|&i| {
            let off = |late: i32| dist3(looks[i].1, right(looks[i].0 as f64 - f64::from(late)));
            (-30..160).map(|n| (off(n * 4), n as f32 * 4.0)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
        }).collect();
        if here.len() < 20 {
            return None;
        }
        let mut late: Vec<f32> = lates.iter().zip(&here).filter(|(_, i)| dist3(looks[**i].1, looks[**i - 1].1) > 0.03).map(|(l, _)| l.1).collect();
        let late_ms = worst_but(&mut late, 0.5);
        let leaps = here.iter().filter(|&&i| {
            let step = |at: &dyn Fn(usize) -> [f32; 3]| -> [f32; 3] { std::array::from_fn(|c| at(i)[c] - at(i - 1)[c]) };
            let truth = step(&|i| right(looks[i].0 as f64 - f64::from(late_ms)));
            dist3(step(&|i| looks[i].1), truth) > 0.10
        });
        let goes = |i: usize| -> [f32; 3] {
            let s = (looks[i].0 - looks[i - 1].0).max(1) as f32 * 0.001;
            std::array::from_fn(|c| (looks[i].1[c] - looks[i - 1].1[c]) / s)
        };
        let jolts: Vec<(f32, f32)> = here.iter().filter(|&&i| i > 1).map(|&i| {
            let by = dist3(goes(i), goes(i - 1));
            (by, by * 1000.0 / (looks[i].0 - looks[i - 1].0).max(1) as f32)
        }).collect();
        let two = |all: &[f32]| [all.iter().sum::<f32>() / all.len() as f32, all.iter().copied().fold(0.0, f32::max)];
        Some((*bit, WaySeen {
            off_m: two(&lates.iter().map(|l| l.0).collect::<Vec<_>>()),
            late_ms,
            now_m: two(&here.iter().map(|&i| dist3(looks[i].1, right(looks[i].0 as f64))).collect::<Vec<_>>()),
            leaps: leaps.count(),
            jolts: jolts.iter().filter(|j| j.1 > 40.0).count(),
            jolt: jolts.iter().map(|j| j.0).fold(0.0, f32::max),
            secs: here.iter().map(|&i| (looks[i].0 - looks[i - 1].0) as f32 * 0.001).sum(),
        }))
    });
    marks.collect()
}

const LOSES: Net = Net { ping_ms: 25, jitter_ms: 8, loss_pct: 5 };

/// The game of a friend stands still for a quarter of a second every four, as games do that load the streets one drives
/// through. (Their car stood still in the middle of the street each time, and set off again as from a light: 8 m/s from one
/// picture to the next. An aircraft was put back 13 m, stood in the air, and leapt.)
#[test]
fn a_hitch_of_a_friends_game_does_not_stop_their_car() {
    for (way, jolt, off_m) in [(Way::block(2), 3.5, 4.0), (Way::flight(2), 14.0, 22.0)] {
        let mut s = Session::new(1, 7);
        for (bit, m) in see_the_way(&mut s, &way, Looked::Player(12.0), LOSES, HITCHES, 60.0) {
            assert!(m.jolt < jolt && m.now_m[1] < off_m, "{bit:?}: {m:?}");
        }
    }
}

/// The host's car on its true way, a little late; beside a guest who drives, where it is now; and through the hitches of the
/// host's game. (Of the way before, that carried the last place on: up to 0.25 m beside it and past where it stood; it was
/// jolted 180 to 200 times a minute with the hitches, by up to 15 m/s.)
#[test]
fn the_hosts_cars_are_on_the_way_they_truly_took() {
    let says_all = |_: usize| {
        let mut engine = this_program();
        engine.env("MANDY_DUO_EVERY", "1");
        engine
    };
    for (looked, pictures, off_m, late_ms, jolts) in [
        (Looked::Street, UNEVEN, 0.07, 60.0..170.0, 25.0),
        (Looked::Street, HITCHES, 0.15, 60.0..190.0, 170.0),
        (Looked::Beside, UNEVEN, 0.35, -10.0..10.0, 40.0),
    ] {
        let mut s = Session::of(1, 7, says_all);
        s.dice = Dice(77);
        for (bit, m) in see_the_way(&mut s, &Way::block(2), looked, LOSES, pictures, 60.0) {
            let a_minute = m.jolts as f32 * 60.0 / m.secs;
            assert!(m.off_m[1] < off_m && late_ms.contains(&m.late_ms), "{looked:?} {bit:?}: {m:?}");
            // (How hard they are says it: in six seconds of a way one hitch more or less is twenty a minute.)
            assert!(a_minute < jolts && m.jolt < 3.0, "{looked:?} {bit:?}: {a_minute} jolts a minute, {m:?}");
        }
    }
}

/// Whoever stands sets off at once at the others', and is no worse seen from 200 m: their place is said at every picture.
#[test]
fn a_place_is_said_as_often_at_rest_and_from_afar() {
    for (away_m, goes) in [(10.0, 0.0f32), (200.0, 0.0), (200.0, 12.0)] {
        let mut s = Session::new(1, 9);
        s.net = FRIENDS;
        s.frames(&[30.0, 30.0]);
        let from = s.t;
        // How many of each length the first of them sends in five seconds, once all is known.
        let said = std::sync::Arc::new(Mutex::new(std::collections::BTreeMap::<usize, u32>::new()));
        let counts = said.clone();
        s.loses = Some(Box::new(move |i, t, long| {
            if i == 0 && (from + 4_000..from + 9_000).contains(&t) {
                *counts.lock().unwrap().entry(long).or_default() += 1;
            }
            false
        }));
        s.run(
            9_000,
            |i, t| {
                let mut me = standing(i);
                me.pos[0] += away_m * i as f32;
                me.pos[1] += goes * (t - from) as f32 / 1000.0;
                me.vel = [0.0, goes, 0.0];
                Some(me)
            },
            |_, _, _| {},
        );
        let most = said.lock().unwrap().values().copied().max().unwrap_or(0);
        assert!(most >= 5 * 25, "{} places a second from {away_m} m at {goes} m/s", most / 5);
    }
}

#[test]
#[ignore = "a minute: the table of what is seen of a way"]
fn duo_the_ways() {
    println!("ecart au vrai chemin en m (moyenne / pire), retard en ms, ecart a l'instant en m (moyenne / pire), sauts de plus de 10 cm par minute, a-coups de plus de 40 m/s2 par minute (le pire, en m/s)");
    let guest = std::env::var("MANDY_DUO_GUEST").ok().and_then(|v| v.parse().ok()).unwrap_or(60.0);
    let mut all = Vec::new();
    for (looked, name) in [(Looked::Player(12.0), "joueur a 12 m"), (Looked::Player(45.0), "joueur a 45 m"), (Looked::Player(120.0), "joueur a 120 m"), (Looked::Street, "trafic"), (Looked::Beside, "trafic a cote")] {
        for (pictures, how) in [(EVEN, "60 images/s"), (UNEVEN, "20 a 40"), (SHORT_HITCHES, "20 a 40, des trous de 150 ms"), (HITCHES, "20 a 40 et des trous de 260 ms")] {
            for (n, way) in [Way::block(4), Way::flight(4)].into_iter().enumerate() {
                all.push((looked, name, pictures, how, n, way));
            }
        }
    }
    let mut done: Vec<_> = std::thread::scope(|on| {
        let runs: Vec<_> = all.into_iter().map(|(looked, name, pictures, how, n, way)| on.spawn(move || {
            let mut s = Session::new(1, 7);
            s.dice = Dice(77);
            (name, how, n, see_the_way(&mut s, &way, looked, LOSES, pictures, guest))
        })).collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    done.sort_by_key(|d| (["joueur a 12 m", "joueur a 45 m", "joueur a 120 m", "trafic", "trafic a cote"].iter().position(|n| *n == d.0), d.1.len(), d.2));
    for (name, how, _, marks) in &done {
        for (bit, m) in marks {
            let bit = BITS.iter().find(|b| b.0 == *bit).unwrap().1;
            println!(
                "{name:14} | {how:30} | {bit:19} | {:.2} / {:5.2} | {:4.0} | {:5.2} / {:5.2} | {:4.0} | {:4.0} ({:4.1})",
                m.off_m[0], m.off_m[1], m.late_ms, m.now_m[0], m.now_m[1], m.leaps as f32 * 60.0 / m.secs, m.jolts as f32 * 60.0 / m.secs, m.jolt
            );
        }
    }
}
