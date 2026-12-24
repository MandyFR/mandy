// The bench of two engines (`leonida_duo_tests.rs`), for the cars of the host's streets as a guest has them, when the host's
// game reads them as a game does: where the picture before put them. Included into that module. Written for Leonida.
//
//     cargo test -p leonida-coop --lib -- --ignored --nocapture duo_the_traffic
//
// (`LEONIDA_ONLINE_MOMENT=0`: their places said with the time of the update, as before.)

/// One goes around the players at 50 km/h, 100 m away; one from light to light.
fn town_car(id: u32, ms: u64) -> Car {
    if id == 3 {
        return street_car(3, ms);
    }
    let (sin, cos) = (ms as f32 / 1000.0 * 0.139).sin_cos();
    let vel = [-13.9 * sin, 13.9 * cos, 0.0];
    (1, [lane(0)[0] + 100.0 * cos, lane(0)[1] + 100.0 * sin, 18.0], vel, heading_of(vel))
}

/// How a guest has the car at 50 km/h, and the other: metres off at that moment, in the mean and at the worst but for one
/// picture in twenty; and the change of its speed from one picture to the next, in m/s, at the worst but for one in twenty,
/// drawn and its own. `drives`: the host does, beside standing about.
fn traffic(s: &mut Session, net: Net, fps: [f64; 2], drives: bool) -> [([f32; 2], [f32; 2]); 2] {
    s.net = net;
    s.frames(&fps);
    let from = s.t;
    let (mut before, mut busy) = (0u64, Dice(5));
    let mut looks: [Vec<(u64, [f32; 3])>; 2] = [Vec::new(), Vec::new()];
    s.run(
        24_000,
        |i, t| {
            let t = t - from;
            let mut me = standing(i);
            if i == 0 {
                let began = t.saturating_sub((busy.part() * 3.0) as u64);
                me.title_ms = (began + 400_000) as u32;
                me.cars = [1, 3].map(|id| town_car(id, before)).to_vec();
                if drives {
                    // (Around the block: from too far away the guest has streets of their own.)
                    (me.in_vehicle, me.seat, me.flags) = (true, 0, ACT_IN_VEH);
                    let (sin, cos) = (before as f32 * 0.012 / 30.0).sin_cos();
                    me.pos = add(me.pos, [30.0 * cos, 30.0 * sin, 0.0]);
                    me.vel = [-12.0 * sin, 12.0 * cos, 0.0];
                    me.yaw = heading_of(me.vel);
                }
                before = began;
            }
            Some(me)
        },
        |i, t, seen| {
            // (The first seconds it is learnt.)
            if i == 1 && t - from > 6_000 {
                // (The second is taken back to where it began every nine seconds: not that.)
                let there = |id: u32| id == 1 || (1_500..8_900).contains(&((t - from) % 9_000));
                for (id, is, _) in seen.cars.iter().filter(|c| there(c.0)) {
                    looks[usize::from(*id == 3)].push((t - from, *is));
                }
            }
        },
    );
    [(1, &looks[0]), (3, &looks[1])].map(|(id, looks)| {
        assert!(looks.len() > 200, "car {id}: {} looks", looks.len());
        let right = |t: u64| town_car(id, t).1;
        let one_way = |i: &usize| looks[*i + 2].0 - looks[*i].0 < 1_000;
        let mut off: Vec<f32> = looks.iter().map(|l| off_its_way(l.1, l.0, right)).collect();
        let jerk = |at: &dyn Fn(usize) -> [f32; 3]| {
            let speeds: Vec<[f32; 3]> = (1..looks.len())
                .map(|i| {
                    let s = (looks[i].0 - looks[i - 1].0).max(1) as f32 / 1000.0;
                    let (a, b) = (at(i - 1), at(i));
                    std::array::from_fn(|c| (b[c] - a[c]) / s)
                })
                .collect();
            let changes = (0..speeds.len() - 1).filter(one_way).map(|i| dist3(speeds[i], speeds[i + 1]));
            worst_but(&mut changes.collect::<Vec<_>>(), 0.95)
        };
        let mean = off.iter().sum::<f32>() / off.len() as f32;
        ([mean, worst_but(&mut off, 0.95)], [jerk(&|i| looks[i].1), jerk(&|i| right(looks[i].0))])
    })
}

/// The line is cut for fifteen seconds, and once for good. The host's streets are the host's for as long as the host is there,
/// and stand; then they are the guest's own at once. (They were the guest's own after ten seconds, and the host's again.)
#[test]
fn the_hosts_streets_wait_while_the_line_is_cut() {
    let mut s = Session::of(1, 7, |_| {
        let mut engine = this_program();
        engine.env("MANDY_DUO_EVERY", "1");
        engine
    });
    s.net = FRIENDS;
    let from = s.t;
    let plays = |i: usize, t: u64| {
        let mut me = standing(i);
        if i == 0 {
            me.cars = vec![town_car(1, t - from), street_car(3, 8_000)];
        }
        Some(me)
    };
    let mut was = None;
    s.run(5_000, plays, |i, t, seen| {
        if i == 1 && t - from > 2_500 {
            assert_eq!((seen.theirs, seen.cars.len()), ([true, true, false], 2));
        }
    });
    s.cut = Some(1);
    s.run(15_000, plays, |i, t, seen| {
        if i == 1 {
            assert_eq!(seen.theirs, [true, true, false], "{} ms after it was cut", t - from - 5_000);
            let there = seen.cars.iter().find(|c| c.0 == 1).unwrap().1;
            // (It goes on for a moment, and stands.)
            if t - from > 8_000 {
                assert!(dist3(*was.get_or_insert(there), there) < 0.05);
            }
        }
    });
    s.cut = None;
    s.run(3_000, plays, |i, t, seen| {
        if i == 1 {
            assert_eq!(seen.theirs, [true, true, false], "{} ms after it is back", t - from - 20_000);
            if t - from > 20_500 {
                let is = seen.cars.iter().find(|c| c.0 == 1).unwrap().1;
                assert!(off_its_way(is, t - from, |t| town_car(1, t).1) < 0.5, "it is where it is again");
            }
        }
    });
    s.cut = Some(1);
    s.run(23_000, plays, |i, t, seen| {
        let cut = t - from - 23_000;
        if i == 1 && (cut < 19_000 || cut > 21_500) {
            assert_eq!(seen.theirs[..2], [cut < 19_000; 2], "{cut} ms after it was cut for good");
        }
    });
}

/// A guest sits in their car, the host's cars drive and stand beside it. (Whatever was within 2.6 m was not heard of.)
#[test]
fn the_hosts_cars_beside_a_guests_own_are_heard_of() {
    let mut s = Session::new(1, 7);
    s.net = FRIENDS;
    let aside = |metres: f32| add(lane(1), [metres, 0.0, 0.0]);
    let mut seen_of = std::collections::BTreeSet::new();
    s.run(
        4_000,
        |i, _| {
            let mut me = standing(i);
            if i == 0 {
                // One beside it, one that runs into it, and the very one the guest sits in.
                me.cars = [(1, 2.1), (2, -1.2), (3, 0.3)].map(|(id, m)| (id, aside(m), [0.0; 3], 0.0)).to_vec();
            } else {
                (me.in_vehicle, me.seat, me.flags) = (true, 0, ACT_IN_VEH);
            }
            Some(me)
        },
        |i, _, seen| {
            if i == 1 {
                seen_of.extend(seen.cars.iter().map(|c| c.0));
            }
        },
    );
    assert_eq!(seen_of.into_iter().collect::<Vec<_>>(), [1, 2]);
}

/// The host stands about on foot.
#[test]
fn the_hosts_cars_go_as_smoothly_as_they_do_there() {
    let mut s = Session::new(1, 7);
    let [(off, jerk), (light_off, light_jerk)] = traffic(&mut s, LINES[0], [60.0, 60.0], false);
    // (Before: a third of a metre, and three times the jerk.)
    assert!(off[1] < 0.12 && jerk[0] < 1.5 * jerk[1] + 0.05, "at 50 km/h: {off:?} m, {jerk:?} m/s");
    assert!(light_off[1] < 0.2 && light_jerk[0] < 1.3 * light_jerk[1] + 0.05, "from light to light: {light_off:?} m, {light_jerk:?} m/s");
}

#[test]
#[ignore = "half a minute: the table of the host's traffic"]
fn duo_the_traffic() {
    println!("trafic de l'hote chez l'invite : ecart en m (moyenne / pire de 20), a-coup de vitesse d'une image a la suivante en m/s, pire de 20 (la vraie voiture)");
    for net in LINES {
        for fps in [[60.0, 60.0], [60.0, 30.0], [30.0, 60.0]] {
            for drives in [false, true] {
                let mut s = Session::new(1, 7);
                let [(off, jerk), (l_off, l_jerk)] = traffic(&mut s, net, fps, drives);
                println!(
                    "{:3} ms gigue {:2} perte {} %, hote {}/s invite {}/s, hote {} : 50 km/h {:.2} / {:.2} m  {:.2} ({:.2})   feu a feu {:.2} / {:.2} m  {:.2} ({:.2})",
                    net.ping_ms, net.jitter_ms, net.loss_pct, fps[0], fps[1], if drives { "conduit" } else { "a pied " },
                    off[0], off[1], jerk[0], jerk[1], l_off[0], l_off[1], l_jerk[0], l_jerk[1]
                );
            }
        }
    }
}
