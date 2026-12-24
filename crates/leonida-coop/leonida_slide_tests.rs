// The bench of two engines (`leonida_duo_tests.rs`), for a car that slides: its nose goes another way than it does, it turns
// fast, and stops short. Included into that module. Written for Leonida.
//
// What the eye sees of it is not how far off it is, but whether its speed and its turning change from one picture to the next
// as the true car's do.
//
//     cargo test -p leonida-coop --lib -- --ignored --nocapture duo_the_slides
//
// (`LEONIDA_ONLINE_TURNS=0 LEONIDA_ONLINE_MOMENT=0`: as before.)

/// One way of sliding.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Slide {
    /// Half a turn on the handbrake, from this speed in m/s.
    HalfTurn(f32),
    Drift,
    Spin,
    Stop,
    /// Turning on the spot.
    OnTheSpot,
    /// As the brake is let go: slow, and off again.
    Bends,
}

const SLIDES: [(Slide, &str); 7] = [
    (Slide::HalfTurn(16.7), "demi-tour 60"),
    (Slide::HalfTurn(27.8), "demi-tour 100"),
    (Slide::Drift, "glisse"),
    (Slide::Spin, "tete-a-queue"),
    (Slide::Stop, "arret 100"),
    (Slide::OnTheSpot, "sur place"),
    (Slide::Bends, "virages"),
];
/// Each is done after so long on a straight, and looked at for so long after.
const RUN_UP_MS: usize = 1_500;
const SLIDE_MS: usize = 6_000;

/// The true car, a place a millisecond, and which slide each belongs to.
struct Skid {
    places: Vec<Me>,
    slides: Vec<Option<usize>>,
}

impl Skid {
    fn new() -> Self {
        const S: f32 = 0.001;
        let mut road = Self { places: Vec::new(), slides: Vec::new() };
        let (mut x, mut y) = (0.0f64, 0.0f64);
        // Which way it goes, and where its nose is, in degrees.
        let mut way = 0.0f32;
        for (n, (slide, _)) in SLIDES.into_iter().enumerate() {
            let from = match slide {
                Slide::HalfTurn(v) => v,
                Slide::Drift => 18.0,
                Slide::Spin => 24.0,
                Slide::Stop => 27.8,
                Slide::OnTheSpot => 0.0,
                Slide::Bends => 15.0,
            };
            let (mut speed, mut nose, mut rate, mut turned) = (from, way, 0.0f32, 0.0f32);
            for i in 0..RUN_UP_MS + SLIDE_MS {
                let s = i as f32 * S - RUN_UP_MS as f32 * S;
                let on = s >= 0.0;
                // How it slows down, the turning speed wanted and how fast that is reached, and how its way bends.
                let (slows, turn, twist, bends) = match slide {
                    _ if !on => (0.0, 0.0, 2_000.0, 0.0),
                    // (The tyres give in, and hold again.)
                    Slide::HalfTurn(_) if turned < 150.0 && speed > 0.5 => (7.5, 190.0, 900.0, 0.0),
                    Slide::HalfTurn(_) => (8.5, 0.0, 1_100.0, 0.0),
                    Slide::Drift if s < 4.5 => (0.0, 42.0 + 55.0 * (s * 5.0).cos(), 1_500.0, 42.0),
                    Slide::Drift => (6.0, 0.0, 800.0, 0.0),
                    Slide::Spin if turned < 480.0 && speed > 0.5 => (6.5, 260.0, 1_000.0, 0.0),
                    Slide::Spin => (8.0, 0.0, 1_000.0, 0.0),
                    Slide::Stop => (10.0, 0.0, 200.0, 0.0),
                    Slide::OnTheSpot if s < 3.0 => (0.0, 80.0, 500.0, 0.0),
                    Slide::OnTheSpot => (0.0, 0.0, 500.0, 0.0),
                    Slide::Bends => (0.0, if (s * 0.8) as u32 % 2 == 0 { 45.0 } else { -45.0 }, 250.0, f32::NAN),
                };
                speed = (speed - slows * S).max(0.0);
                rate = toward(rate, turn, twist * S);
                nose += rate * S;
                turned += rate.abs() * S;
                way = if bends.is_nan() { nose } else { way + bends * S };
                let (sin, cos) = way.to_radians().sin_cos();
                let vel = [-sin * speed, cos * speed, 0.0];
                (x, y) = (x + f64::from(vel[0] * S), y + f64::from(vel[1] * S));
                road.places.push(Me {
                    pos: [x as f32, y as f32, 0.0],
                    vel,
                    yaw: nose.rem_euclid(360.0),
                    yaw_rate: rate,
                    in_vehicle: true,
                    seat: 0,
                    weapon: FIST,
                    flags: ACT_IN_VEH,
                    ..Me::default()
                });
                road.slides.push(on.then_some(n));
            }
        }
        // (Their ways lie one over the other: nobody runs into anybody here.)
        road
    }

    fn at(&self, t: i64) -> Me {
        let mut me = self.places[t.clamp(0, self.places.len() as i64 - 1) as usize].clone();
        me.pos = add(me.pos, lane(0));
        me
    }
}

/// How a slide was seen.
#[derive(Clone, Copy, Debug, Default)]
struct Skidded {
    /// Metres and degrees off at that moment, in the mean and at the worst but for one picture in twenty.
    off_m: [f32; 2],
    off_deg: [f32; 2],
    /// How much the speed changes from one picture to the next, in m/s, and the turning, in degrees a second: at the worst
    /// but for one in twenty; and the true car's.
    jerk: [f32; 2],
    twist: [f32; 2],
}

fn skidded(looks: &[(i64, [f32; 3], f32)], road: &Skid) -> Skidded {
    let truth = |t: i64| {
        let me = road.at(t);
        (me.pos, me.yaw)
    };
    let turn = |a: f32, b: f32| shortest_angle_delta_deg(a, b);
    let two = |mut all: Vec<f32>| [all.iter().sum::<f32>() / all.len() as f32, worst_but(&mut all, 0.95)];
    let changes = |at: &dyn Fn(usize) -> ([f32; 3], f32)| {
        let steps: Vec<_> = (1..looks.len())
            .map(|i| {
                let s = (looks[i].0 - looks[i - 1].0).max(1) as f32 / 1000.0;
                let (a, b) = (at(i - 1), at(i));
                (std::array::from_fn(|c| (b.0[c] - a.0[c]) / s), turn(a.1, b.1) / s)
            })
            .collect::<Vec<([f32; 3], f32)>>();
        let mut speed: Vec<f32> = steps.windows(2).map(|w| dist3(w[0].0, w[1].0)).collect();
        let mut turns: Vec<f32> = steps.windows(2).map(|w| (w[1].1 - w[0].1).abs()).collect();
        (worst_but(&mut speed, 0.95), worst_but(&mut turns, 0.95))
    };
    let (drawn, own) = (changes(&|i| (looks[i].1, looks[i].2)), changes(&|i| truth(looks[i].0)));
    Skidded {
        off_m: two(looks.iter().map(|l| dist3(l.1, truth(l.0).0)).collect()),
        off_deg: two(looks.iter().map(|l| turn(truth(l.0).1, l.2).abs()).collect()),
        jerk: [drawn.0, own.0],
        twist: [drawn.1, own.1],
    }
}

/// The host slides, and is seen by a guest. `fps`: the host's pictures a second and the guest's.
fn slide(s: &mut Session, road: &Skid, net: Net, fps: [f64; 2]) -> Vec<Skidded> {
    s.net = net;
    s.frames(&fps);
    let (id, from) = (s.engines[0].id, s.t as i64);
    let mut looks: Vec<(i64, [f32; 3], f32)> = Vec::new();
    // What an update reads of its player is what the step for the picture before made; that step moved them on by the title's
    // own clock, which it looks at as the picture begins, up to three milliseconds before this. How fast the car turns is
    // found from two headings and this PC's clock, and the title has it too.
    let mut last: Option<(i64, f32)> = None;
    let (mut before, mut busy) = (0i64, Dice(5));
    // (`MANDY_DUO_MEASURED=1`: as if the title's own could not be read.)
    let says_its_turning = std::env::var_os("MANDY_DUO_MEASURED").is_none();
    let plays = |i: usize, t: u64| {
        let t = t as i64 - from;
        if i == 1 {
            // Beside the way, near enough for the host to speak to them as often as it does to anybody near.
            let mut me = road.at(t);
            me.pos[2] += 6.0;
            return Some(Me { yaw_rate: 0.0, ..me });
        }
        let began = t - (busy.part() * 3.0) as i64;
        let mut me = road.at(before);
        before = began;
        (me.title_turns, me.title_ms) = (says_its_turning.then_some(me.yaw_rate), (began + 400_000) as u32);
        me.yaw_rate = last.map_or(0.0, |(was, yaw)| {
            let s = ((t - was) as f32 / 1000.0).clamp(0.008, 0.5);
            (shortest_angle_delta_deg(yaw, me.yaw) / s).clamp(-360.0, 360.0)
        });
        last = Some((t, me.yaw));
        Some(me)
    };
    s.run(road.places.len() as u64, plays, |i, t, seen| {
        if i == 1
            && let Some(p) = seen.peers.iter().find(|p| p.id == id && p.in_vehicle)
        {
            looks.push((t as i64 - from, p.drawn, p.yaws[1]));
        }
    });
    let of = |n: usize| {
        let is = |l: &&(i64, [f32; 3], f32)| road.slides.get(l.0.max(0) as usize).copied().flatten() == Some(n);
        looks.iter().filter(is).copied().collect::<Vec<_>>()
    };
    (0..SLIDES.len()).map(|n| skidded(&of(n), road)).collect()
}

/// The lines friends have, and a poor one.
const LINES: [Net; 2] = [Net { ping_ms: 25, jitter_ms: 8, loss_pct: 0 }, Net { ping_ms: 80, jitter_ms: 30, loss_pct: 2 }];

#[test]
#[ignore = "a minute: the table of a car that slides"]
fn duo_the_slides() {
    let road = Skid::new();
    let mut all = Vec::new();
    // (`MANDY_DUO_HOST=12`: of a host with so many pictures a second.)
    let host = std::env::var("MANDY_DUO_HOST").ok().and_then(|v| v.parse::<f64>().ok());
    let frames = host.map_or(vec![[60.0, 60.0], [60.0, 30.0], [30.0, 60.0]], |host| vec![[host, 60.0]]);
    std::thread::scope(|on| {
        let runs: Vec<_> = LINES
            .into_iter()
            .flat_map(|net| frames.iter().map(move |fps| (net, *fps)))
            .map(|(net, fps)| {
                let road = &road;
                on.spawn(move || {
                    let mut s = Session::new(1, 7);
                    s.dice = Dice(77);
                    (net, fps, slide(&mut s, road, net, fps))
                })
            })
            .collect();
        all.extend(runs.into_iter().map(|r| r.join().unwrap()));
    });
    println!("ecart a l'instant en m et en degres (moyenne / pire de 20) ; a-coups d'une image a la suivante, pire de 20 : vitesse en m/s, rotation en deg/s (la vraie voiture)");
    for (net, fps, slides) in &all {
        println!("-- {} ms, gigue {}, perte {} %, hote {} images/s, invite {}", net.ping_ms, net.jitter_ms, net.loss_pct, fps[0], fps[1]);
        for ((_, name), s) in SLIDES.iter().zip(slides) {
            println!(
                "{name:14} {:5.2} /{:5.2} m   {:5.1} /{:5.1} deg   {:5.2} ({:4.2}) m/s   {:6.1} ({:5.1}) deg/s",
                s.off_m[0], s.off_m[1], s.off_deg[0], s.off_deg[1], s.jerk[0], s.jerk[1], s.twist[0], s.twist[1]
            );
        }
    }
}

/// Friends on a good line: the car that slides there is as smooth as its driver's, and where theirs is.
#[test]
fn a_car_that_slides_is_seen_to_slide_as_it_does() {
    let mut s = Session::new(1, 7);
    let all = slide(&mut s, &Skid::new(), LINES[0], [60.0, 60.0]);
    for ((slide, name), is) in SLIDES.iter().zip(&all) {
        assert!(is.off_m[1] < 0.15, "{name}: {is:?}");
        // (Before: 28 to 52 degrees in a turn on the handbrake, and as it stood after a turn on the spot, for good.)
        assert!(is.off_deg[0] < 1.5 && is.off_deg[1] < 7.0, "{name}: {is:?}");
        assert!(is.jerk[0] < 1.35 * is.jerk[1] + 0.02, "{name}: the speed jerks: {is:?}");
        let quiet = matches!(slide, Slide::OnTheSpot | Slide::Stop);
        assert!(is.twist[0] < if quiet { 14.0 } else { 1.6 * is.twist[1] + 5.0 }, "{name}: the nose jerks: {is:?}");
    }
}
