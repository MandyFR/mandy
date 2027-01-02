use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Frames of `each` pictures that the card is through with every `every` ms, seen by one who asks at each time it is told and every tenth of a ms else.
fn shown(each: u32, made: &[Duration]) -> Vec<(u64, One, f64)> {
    let start = Instant::now();
    let mut pace = Pace::default();
    let (mut all, mut planned) = (Vec::new(), 0);
    for tick in 0..20_000u32 {
        let now = start + Duration::from_micros(100) * tick;
        // (The engine hands a frame over two before the card has made it.)
        while planned < made.len() && (planned < 2 || start + made[planned - 2] <= now) {
            pace.plan(planned as u64, each, planned as u64 + 1);
            planned += 1;
        }
        let done = made.iter().filter(|&&at| start + at <= now).count() as u64;
        loop {
            let ahead = pace.ahead();
            let Next::Show(of, one) = pace.next(done, now) else { break };
            // (Later ones of the same frame, if some were late.)
            assert!(ahead.is_some_and(|(frame, first)| frame == of && (first == one || first != One::Real)), "{ahead:?}: {of} {one:?}");
            all.push((of, one, (now - start).as_secs_f64() * 1000.0));
        }
    }
    assert!(matches!(pace.next(u64::MAX, start + ms(5000)), Next::Nothing));
    all
}

#[test]
fn a_frame_s_pictures_come_at_even_steps_and_its_own_last() {
    for each in 0..=3 {
        let all = shown(each, &(1..=30).map(|n| ms(24 * n)).collect::<Vec<_>>());
        let want: Vec<_> = (0..30).flat_map(|n| (0..each).map(move |k| (n, One::Generated(k as usize))).chain([(n, One::Real)])).collect();
        let late: Vec<_> = all.iter().skip(8).map(|&(of, one, _)| (of, one)).collect();
        assert_eq!(late, want[want.len() - late.len()..], "{each}");
        let step = 24.0 / f64::from(each + 1);
        // (The first frames are before anybody knows how long one takes.)
        let far = all.windows(2).skip(8).map(|w| (w[1].2 - w[0].2 - step).abs()).fold(0.0, f64::max);
        assert!(far < 0.5, "{each}: {far}");
    }
}

#[test]
fn frames_that_come_unevenly_are_shown_more_evenly_and_never_out_of_turn() {
    // Three milliseconds early and late in turn.
    let made: Vec<_> = (1..=40u64).map(|n| ms(26 * n + if n % 2 == 0 { 3 } else { 0 })).collect();
    let all = shown(2, &made);
    assert!(all.is_sorted_by_key(|a| (a.0, a.1 == One::Real)));
    assert_eq!(all.iter().filter(|a| a.1 == One::Real).count(), 40, "each of the engine's own");
    let gaps: Vec<_> = all.windows(2).skip(12).map(|w| w[1].2 - w[0].2).collect();
    assert!(gaps.iter().all(|&gap| gap > 26.0 / 6.0), "{gaps:?}");
}

#[test]
fn late_pictures_are_left_out_but_never_the_engine_s_own() {
    let start = Instant::now();
    let mut pace = Pace::default();
    // The card takes 24 ms a frame.
    for n in 1..=10 {
        pace.plan(n, 0, n);
        assert_eq!(pace.next(n, start + ms(24 * n)), Next::Show(n, One::Real));
    }
    let now = start + ms(264);
    pace.plan(11, 3, 11);
    assert_eq!(pace.next(10, now), Next::Card);
    assert_eq!(pace.ahead(), Some((11, One::Generated(0))));
    assert_eq!(pace.next(11, now), Next::Show(11, One::Generated(0)));
    assert_eq!(pace.ahead(), Some((11, One::Generated(1))));
    assert_eq!(pace.next(11, now + ms(5)), Next::At(now + ms(6)));
    assert_eq!(pace.next(11, now + ms(13)), Next::Show(11, One::Generated(2)));
    // The next one is there and waits: no more of this one's.
    pace.plan(12, 3, 12);
    assert_eq!(pace.next(12, now + ms(14)), Next::At(now + ms(18)));
    assert_eq!(pace.next(12, now + ms(22)), Next::Show(11, One::Real));
}

#[test]
fn too_many_frames_that_wait_leave_the_oldest_out_and_the_last_is_shown_when_it_is_over() {
    let mut pace = Pace::default();
    (1..=5).for_each(|n| pace.plan(n, 1, n));
    assert_eq!((pace.waiting().copied().collect::<Vec<_>>(), pace.makes()), (vec![3, 4, 5], true));
    assert_eq!((pace.over(), pace.over()), (Some(5), None));
    assert!(matches!(pace.next(9, Instant::now()), Next::Nothing));
}

#[test]
fn what_is_asked_for_is_what_the_card_offers_at_the_most() {
    let none = |why: &str| Err::<u32, _>(why.to_owned());
    assert_eq!(allowed(3, Generator::Dlss, 1, &[Ok(1), Ok(1), Ok(5), none("no folder")]), Ok(1));
    assert_eq!(allowed(2, Generator::Dlss, 0, &[Ok(3), none("no library"), Ok(5), none("no folder")]), Ok(2));
    assert_eq!(allowed(3, Generator::Fsr, 2, &[Ok(3), Ok(1), Ok(5), none("no folder")]), Ok(1));
    assert_eq!(allowed(3, Generator::Mvfg, 3, &[none("an old card"), none("no library"), Ok(5), none("no folder")]), Ok(3));
    assert_eq!(allowed(3, Generator::Ditto, 4, &[Ok(3), Ok(1), Ok(5), Ok(1)]), Ok(1));
    let neither = [none("an old card"), none("no library"), none("no card"), none("no folder")];
    assert_eq!(allowed(0, Generator::Dlss, 1, &neither), Ok(0));
    assert_eq!(allowed(1, Generator::Dlss, 1, &neither), none("DLSS: an old card; FSR: no library"));
    assert_eq!(allowed(1, Generator::Fsr, 2, &neither), none("FSR: no library"));
    assert_eq!(allowed(1, Generator::Dlss, 0, &neither), none("DLSS: an old card; FSR: no library"));
    assert!(allowed(1, Generator::Xefg, 5, &[Ok(3), Ok(1), Ok(5), Ok(1)]).is_err());
}

#[test]
fn whoever_can_does_it_unless_one_is_named() {
    let who = |number| [[true; 4], [true, false, true, true], [false, true, true, false], [false, false, true, false], [false; 4]].map(|can| chosen(number, can, false));
    use Generator::{Ditto, Dlss, Fsr, Mvfg};
    assert_eq!(who(0), [Dlss, Dlss, Fsr, Mvfg, Dlss]);
    // DLSS by name is the same; the others are not replaced.
    assert_eq!(who(1), who(0));
    assert_eq!((who(2), who(3)), ([Fsr; 5], [Mvfg; 5]));
    assert_eq!((who(5), who(4)), ([Generator::Xefg; 5], [Ditto; 5]));
    // On a Mac DLSS is Apple's, which tears hair and has a black band in some pictures (docs/macos.md): only if it is asked for. AMD's is the cleanest there.
    let mac = |number| [[true; 4], [true, false, true, true], [true, false, false, false], [false; 4]].map(|can| chosen(number, can, true));
    assert_eq!((mac(0), mac(1)), ([Fsr, Mvfg, Dlss, Dlss], [Dlss; 4]));
}

#[test]
fn with_mfg_unlocker_off_at_the_start_dlss_waits_for_the_next_start_not_fsr() {
    let waits = dlss_waits_for_next_start;
    assert!(waits(1, 0, false, false, true));
    assert!(waits(3, 1, false, false, true));
    for args in [
        (0, 0, false, false, true),
        (1, 2, false, false, true),
        (1, 0, true, false, true),
        (1, 0, false, true, true),
        (1, 0, false, false, false),
    ] {
        assert!(!waits(args.0, args.1, args.2, args.3, args.4), "{args:?}");
    }
}

#[test]
fn the_menu_says_what_is_made_or_why_not() {
    let said = |asked, who, wanted, refused| told(&(asked, who, wanted), refused, 0, false);
    use leonida_core::i18n::{format, text};
    assert_eq!(said(0, Generator::Fsr, Ok(0), false), text("menu.choice.off"));
    let twice = format("status.fg_mvfg_active", &[&1, &2]);
    assert_eq!(said(1, Generator::Mvfg, Ok(1), false), twice);
    assert_eq!(said(3, Generator::Mvfg, Ok(1), false), twice + " " + &format("status.fg_most", &[&2]));
    for who in [Generator::Dlss, Generator::Fsr, Generator::Mvfg, Generator::Ditto] {
        let made = said(2, who, Ok(2), false);
        assert!(made.contains(who.name()) && made.contains("3x") && !made.contains('{'), "{made}");
        let none = format("status.not_there", &[&who.name()]);
        assert_eq!([said(1, who, Ok(1), true), said(1, who, Err("no library".into()), true)], [none.clone(), none]);
        assert_eq!(said(1, who, Err(later(who)), false), text("status.taken_next_start"));
        assert_eq!(said(1, who, Err(OWN.into()), false), text("status.fg_needs_upscaler"));
    }
    // DLSS was named, and FSR makes them: DLSS cannot here, or it failed in this start.
    let never = "this card or its driver has none (0xbad00001)";
    assert!(super::super::dlssg::never(never));
    let is = [(None, false), (Some(never), false), (Some("8 failures"), false), (None, true), (Some(never), true)].map(|(why, alone)| failed(why, alone));
    assert_eq!(is, [false, false, true, true, true]);
    for (gave_up, key) in [(false, "status.fg_instead"), (true, "status.fg_instead_now")] {
        let instead = format(key, &[&"DLSS", &"FSR"]);
        assert!(instead.contains("DLSS") && instead.contains("FSR") && !instead.contains('{'), "{instead}");
        for asked in [1, 3] {
            assert_eq!(told(&(asked, Generator::Fsr, Ok(1)), false, 1, gave_up), said(asked, Generator::Fsr, Ok(1), false) + " " + &instead);
        }
        // Nothing of it where FSR makes none either, where DLSS does it itself, and where FSR was named.
        for (wanted, refused) in [(Ok(1), true), (Err("no library".into()), false), (Err(OWN.into()), false), (Err(later(Generator::Fsr)), false)] {
            assert_eq!(told(&(1, Generator::Fsr, wanted.clone()), refused, 1, gave_up), said(1, Generator::Fsr, wanted, refused));
        }
        assert_eq!(told(&(0, Generator::Fsr, Ok(0)), false, 1, gave_up), text("menu.choice.off"));
        assert_eq!(told(&(1, Generator::Dlss, Ok(1)), false, 1, gave_up), said(1, Generator::Dlss, Ok(1), false));
        assert_eq!(told(&(1, Generator::Fsr, Ok(1)), false, 2, gave_up), said(1, Generator::Fsr, Ok(1), false));
    }
}

/// An RTX 20 or 30, whose DLSS is Streamline's alone, with AMD's library there.
#[test]
fn a_window_that_stays_streamlines_shows_nobody_elses_pictures() {
    use Generator::{Dlss, Fsr, Mvfg};
    let answers = [Err("an old card".to_owned()), Ok(1), Ok(5), Err("no folder".to_owned())];
    let is = |count, number, around| settled(count, number, &answers, around);
    let plain = Around::default();
    // Without the unlocker FSR does it.
    assert_eq!((is(1, 0, plain), is(1, 1, plain)), ((Fsr, Ok(1)), (Fsr, Ok(1))));
    let kept = Around { kept: true, ..plain };
    let waits = Around { waits: true, ..plain };
    for number in [0, 1] {
        // Streamline makes them; it has given up; it was left out of this start for what the menu can change.
        assert_eq!(is(1, number, Around { streamline: true, ..plain }).0, Dlss);
        for around in [kept, waits] {
            assert_eq!(is(2, number, around), (Dlss, Err(later(Dlss))));
            assert_eq!(is(2, number, Around { own: true, ..around }), (Dlss, Err(OWN.into())));
            assert_eq!(is(0, number, around).1, Ok(0));
        }
    }
    // Whoever is named besides: not in Streamline's buffers, and where the window is ours as ever.
    assert_eq!((is(1, 2, kept), is(3, 3, kept)), ((Fsr, Err(later(Fsr))), (Mvfg, Err(later(Mvfg)))));
    assert_eq!((is(1, 2, waits), is(3, 3, waits)), ((Fsr, Ok(1)), (Mvfg, Ok(3))));
    assert_eq!(is(1, 2, Around { streamline: true, ..plain }), (Fsr, Err(later(Fsr))));
    assert_eq!(is(1, 1, Around { intel: true, ..plain }), (Fsr, Err(later(Fsr))));
    // The game's own upscaler is changed in play, and the next start would need another as well: that is said first.
    for around in [plain, kept, waits, Around { streamline: true, ..plain }, Around { intel: true, ..plain }] {
        assert_eq!(is(1, 2, Around { own: true, ..around }), (Fsr, Err(OWN.into())));
    }
}

#[test]
fn a_library_that_refuses_the_pictures_makes_none_for_the_limit() {
    assert_eq!([counted(Ok(2), false), counted(Ok(2), true), counted(Err("no library".into()), false)], [2, 0, 0]);
}

const SAID: Said =
    Said { render: [64, 32], vectors_size: [64, 32], vectors_scale: [1.0; 2], jitter: [0.0; 2], reset: false, planes: [900.0, 0.2], fov: 1.0, inverted: true, vectors_jittered: false };

#[test]
fn inputs_reach_the_present_after_their_list_and_keep_a_reset() {
    let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
    let one = || texture(&gpu.device, &plain([64, 32], DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let copies = Arc::new(Copies { depth: one(), vectors: one(), of: [(64, 32, 34); 2] });
    let inputs = |x: f32, reset| Inputs { copies: copies.clone(), said: Said { reset, jitter: [x, 0.0], ..SAID }, view: None, consumed: Default::default() };
    let mut way = Way { pending: Vec::new(), ran: None };
    let x = |i: &Option<Inputs>| i.as_ref().map(|i| (i.said.jitter[0], i.said.reset));
    way.recorded(10, inputs(1.0, true));
    way.recorded(11, inputs(2.0, false));
    way.ran(9);
    assert_eq!(x(&way.ran), None, "another list");
    way.ran(10);
    assert_eq!(x(&way.ran), Some((1.0, true)));
    way.ran(11);
    assert_eq!(x(&way.ran.take()), Some((2.0, true)), "nobody showed the first");
    way.ran(11);
    assert_eq!(x(&way.ran), None);
    (0..50).for_each(|n| way.recorded(n, inputs(0.0, false)));
    assert_eq!(way.pending.len(), 8);
}

fn camera_at(at: [f32; 3], yaw: f32) -> Camera {
    let (s, c) = yaw.sin_cos();
    Camera { matrix: [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [at[0], at[1], at[2], 1.0]], near: 0.2, far: 900.0, degrees: 60.0, aspect: 1.5 }
}

/// For whoever turns a picture.
pub(in super::super) const SAID_SMALL: Said = Said { render: [640, 360], vectors_size: [640, 360], ..SAID };

/// For whoever tries the window with it.
pub(in super::super) const SAID_LARGE: Said = Said { render: [1280, 720], vectors_size: [1280, 720], ..SAID };

pub(in super::super) fn view_with(at: [f32; 3], near: f32, far: f32, degrees: f32, aspect: f32) -> View {
    View::of(&Camera { near, far, degrees, aspect, ..camera_at(at, 0.0) }, [far, near], degrees.to_radians(), true).unwrap()
}

pub(in super::super) fn view_at(x: f32) -> View {
    View::of(&camera_at([x, 0.0, 0.0], 0.0), [900.0, 0.2], 60f32.to_radians(), true).unwrap()
}

#[test]
fn a_point_is_where_the_other_camera_sees_it() {
    let fov = 60f32.to_radians();
    let view = |at, yaw| View::of(&camera_at(at, yaw), [900.0, 0.2], fov, true).unwrap();
    let (a, b) = (view([10.0, 2.0, 5.0], 0.1), view([10.5, 2.0, 4.0], 0.15));
    let through = |p: [f64; 4], m: &M4| -> [f64; 4] { std::array::from_fn(|j| (0..4).map(|i| p[i] * m[i][j]).sum()) };
    let flat = |p: [f64; 4]| [p[0] / p[3], p[1] / p[3], p[2] / p[3]];
    let sees = |v: &View, p| flat(through(through(p, &v.from_world), &v.to_clip));
    let point = [12.0, 3.0, -20.0, 1.0];
    let (from, want) = (sees(&a, point), sees(&b, point));
    assert!(from[2] > 0.0 && from[2] < 1.0);
    let got = flat(through([from[0], from[1], from[2], 1.0], &a.to(&b)));
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5), "{got:?} {want:?}");
    // Not the upscaler's camera, or none at all.
    assert!(View::of(&camera_at([0.0; 3], 0.0), [900.0, 0.1], fov, true).is_none());
    assert!(View::of(&camera_at([0.0; 3], 0.0), [900.0, 0.2], fov * 1.1, true).is_none());
    assert!(View::of(&camera_at([f32::NAN; 3], 0.0), [900.0, 0.2], fov, true).is_none());
}

#[test]
fn the_worlds_first_frames_go_without_on_the_cards_that_stopped() {
    // AMD's and Intel's on Windows; who says a number has it on any card.
    assert_eq!([0x1002, 0x8086, 0x10de].map(|maker| holds(None, Some(maker), false)), [HOLDS, HOLDS, 0]);
    assert_eq!([holds(None, Some(0x1002), true), holds(None, None, false), holds(Some("0"), Some(0x1002), false), holds(Some(" 9 "), Some(0x10de), true)], [0, 0, 0, 9]);
    let mut hold = Hold { without: 0, left: 3 };
    let mut run = |n: u32, inputs, paused| (0..n).filter(|_| hold.step(inputs, paused, 3)).count();
    assert_eq!(run(50, true, false), 3, "the start");
    run(LOADS, false, false);
    assert_eq!(run(50, true, false), 0, "a moment without inputs");
    run(LOADS, false, false);
    assert_eq!(run(50, true, false), 0, "another one is not added to it");
    run(1000, false, true);
    assert_eq!(run(50, true, false), 0, "the map");
    run(LOADS + 1, false, false);
    assert_eq!(run(50, true, false), 3, "a loading screen");
}
