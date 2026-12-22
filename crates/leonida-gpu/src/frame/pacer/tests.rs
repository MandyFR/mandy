use super::*;

const TICK: Duration = Duration::from_micros(16_667);

/// One frame's work on the title's update, render and submit threads, in
/// microseconds.
type Work = (u32, u32, u32);

/// What the frames of a chain of the title's threads came to.
struct Shown {
    /// Between the presents.
    gaps: Vec<u32>,
    /// From a frame's first work to its present, on average.
    age_us: f64,
    sums: Sums,
}

/// The title's chain: each thread gives its frame to the next when that one
/// has given its own on, and the submit thread waits for the flip before
/// each present.
fn chain(frames: &[Work], mut pacer: Option<Pacer>) -> Shown {
    let t0 = Instant::now();
    let (mut update, mut render, mut submit) = (0u64, 0u64, 0u64);
    let mut shown = Shown {
        gaps: vec![],
        age_us: 0.0,
        sums: Sums::default(),
    };
    for &(u, r, s) in frames {
        let began = update;
        update = (began + u64::from(u)).max(render);
        render = (update + u64::from(r)).max(submit);
        let arrived = render + u64::from(s);
        let mut gone = arrived;
        if let Some(p) = &mut pacer {
            let now = t0 + Duration::from_micros(arrived);
            let until = p.arrived(now, TICK).unwrap_or(now);
            p.released(until);
            gone = (until - t0).as_micros() as u64;
        }
        shown.gaps.push((gone - submit) as u32);
        shown.age_us += (gone - began) as f64 / frames.len() as f64;
        submit = gone;
    }
    shown.sums = pacer.map_or(Sums::default(), |p| p.sums);
    shown
}

fn mean(gaps: &[u32]) -> f64 {
    gaps.iter().map(|&g| f64::from(g)).sum::<f64>() / gaps.len() as f64
}

/// The mean step from one interval to the next.
fn step(gaps: &[u32]) -> f64 {
    let steps: Vec<u32> = gaps.windows(2).map(|w| w[0].abs_diff(w[1])).collect();
    mean(&steps)
}

/// Numbers with no pattern, the same each time.
fn random() -> impl FnMut(u32) -> u32 {
    let mut x = 0x9E37_79B9u32;
    move |under| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x % under
    }
}

fn both(frames: &[Work]) -> (Shown, Shown) {
    (chain(frames, None), chain(frames, Some(Pacer::new())))
}

#[test]
fn the_steady_mode_is_the_one_unless_another_is_named() {
    for on in ["1", " on ", "TRUE", "yes"] {
        assert_eq!(parse(Some(on)), Mode::Even, "{on}");
    }
    for steady in [None, Some(""), Some(" "), Some("steady"), Some(" Steady ")] {
        assert_eq!(parse(steady), Mode::Steady, "{steady:?}");
    }
    for off in ["0", "off", "false", "2"] {
        assert_eq!(parse(Some(off)), Mode::Off, "{off}");
    }
    // The settings' on is the variable's mode, or this pacer.
    assert_eq!(mode_of(true, Mode::Steady), Mode::Steady);
    assert_eq!(mode_of(true, Mode::Off), Mode::Even);
    assert_eq!(mode_of(true, Mode::Even), Mode::Even);
    assert_eq!(mode_of(false, Mode::Steady), Mode::Off);
}

#[test]
fn what_comes_with_the_steady_mode_can_be_said_by_hand() {
    use std::ffi::OsStr;
    for unsaid in [None, Some(""), Some(" ")] {
        assert!(comes("X", unsaid.map(OsStr::new), true));
        assert!(!comes("X", unsaid.map(OsStr::new), false));
    }
    for steady in [true, false] {
        assert!(comes("X", Some(OsStr::new("1")), steady));
        assert!(comes("X", Some(OsStr::new("on")), steady));
        assert!(!comes("X", Some(OsStr::new("0 ")), steady));
        assert!(!comes("X", Some(OsStr::new("off")), steady));
    }
}

#[test]
fn even_frames_and_frames_at_the_cap_are_never_held() {
    let mut any = random();
    let even: Vec<Work> = (0..2_000)
        .map(|_| (26_000 + any(800), 14_000, 9_000))
        .collect();
    let capped: Vec<Work> = vec![(16_667, 9_000, 5_000); 2_000];
    // Slower than the pacer holds, however uneven.
    let slow: Vec<Work> = (0..2_000)
        .map(|i| (if i % 2 == 0 { 45_000 } else { 70_000 }, 14_000, 9_000))
        .collect();
    for frames in [even, capped, slow] {
        let (raw, paced) = both(&frames);
        assert_eq!(paced.sums.held, 0);
        assert_eq!(paced.gaps, raw.gaps);
    }
}

#[test]
fn alternating_frames_come_even_at_the_same_rate() {
    let frames: Vec<Work> = (0..2_000)
        .map(|i| (if i % 2 == 0 { 18_000 } else { 34_000 }, 12_000, 10_000))
        .collect();
    let (raw, paced) = both(&frames);
    let (raw_late, paced_late) = (&raw.gaps[100..], &paced.gaps[100..]);
    assert_eq!(step(raw_late), 16_000.0);
    assert!(step(paced_late) < 1_500.0, "{}", step(paced_late));
    assert!(
        mean(paced_late) < mean(raw_late) * 1.005,
        "{} {}",
        mean(paced_late),
        mean(raw_late)
    );
    // What it costs: the frames are shown a few milliseconds older.
    let older = paced.age_us - raw.age_us;
    assert!((0.0..6_000.0).contains(&older), "{older}");
}

#[test]
fn randomly_uneven_frames_come_more_even_at_nearly_the_same_rate() {
    let mut any = random();
    let frames: Vec<Work> = (0..5_000)
        .map(|_| {
            (
                20_000 + any(12_000),
                14_000 + any(4_000),
                9_000 + any(3_000),
            )
        })
        .collect();
    let (raw, paced) = both(&frames);
    assert!(
        step(&paced.gaps) < step(&raw.gaps) * 0.4,
        "{} {}",
        step(&paced.gaps),
        step(&raw.gaps)
    );
    assert!(
        mean(&paced.gaps) < mean(&raw.gaps) * 1.01,
        "{} {}",
        mean(&paced.gaps),
        mean(&raw.gaps)
    );
    assert!(
        paced.age_us - raw.age_us < 10_000.0,
        "{}",
        paced.age_us - raw.age_us
    );
}

#[test]
fn one_very_slow_frame_is_not_made_up_for_and_hardly_moves_the_target() {
    let t0 = Instant::now();
    let at = |us: u64| t0 + Duration::from_micros(us);
    let mut p = Pacer::new();
    p.tick_us = us(TICK);
    (p.target_us, p.mean_us, p.pace_us) = (26_000, 26_396.0, 26_396);
    p.released(at(0));
    // 110 ms for one frame: let go as it comes.
    assert_eq!(p.arrived(at(110_000), TICK), None);
    p.released(at(110_000));
    assert!((26_000..26_260).contains(&p.target_us), "{}", p.target_us);
    // The next ones, ready soon: a target apart, none sooner to catch up and
    // none later for the slow one.
    let mut last = 110_000;
    for _ in 0..8 {
        let due = p.arrived(at(last + 9_000), TICK).expect("held");
        let gap = (due - at(last)).as_micros() as u64;
        assert!((25_900..26_260).contains(&gap), "{gap}");
        p.released(due);
        last += gap;
    }
}

#[test]
fn slow_frames_now_and_then_are_no_slower_with_the_pacer() {
    let mut any = random();
    let mut slow = |every: usize, more: u32| -> Vec<Work> {
        (0..6_000)
            .map(|i| {
                (
                    20_000 + any(12_000) + if i % every == every / 2 { more } else { 0 },
                    15_000,
                    10_000,
                )
            })
            .collect()
    };
    for frames in [slow(700, 90_000), slow(90, 45_000)] {
        let (raw, paced) = both(&frames);
        let worst = |s: &Shown| *s.gaps.iter().max().unwrap();
        // The worst frame is where the lowest percentiles come from.
        assert!(
            worst(&paced) <= worst(&raw) + 1_000,
            "{} {}",
            worst(&paced),
            worst(&raw)
        );
        assert!(
            mean(&paced.gaps) < mean(&raw.gaps) * 1.01,
            "{} {}",
            mean(&paced.gaps),
            mean(&raw.gaps)
        );
    }
}

#[test]
fn a_hold_alone_never_makes_an_interval_longer_than_its_bound() {
    let mut any = random();
    let frames: Vec<Work> = (0..5_000)
        .map(|_| (30_000 + any(40_000), 14_000, 5_000 + any(20_000)))
        .collect();
    let t0 = Instant::now();
    let (mut p, mut now) = (Pacer::new(), t0);
    let mut from = None;
    for &(u, _, _) in &frames {
        now += Duration::from_micros(u64::from(u));
        if let Some(due) = p.arrived(now, TICK) {
            assert!(due - from.unwrap() <= Duration::from_micros(u64::from(MOST_US)));
            now = due;
        }
        p.released(now);
        from = Some(now);
    }
    assert!(p.target_us <= MOST_US);
}

#[test]
fn the_target_follows_a_lasting_change_of_pace_both_ways() {
    let mut any = random();
    let mut stretch = |base: u32, n: usize| -> Vec<Work> {
        (0..n)
            .map(|_| (base + any(8_000), 15_000, 10_000))
            .collect()
    };
    // 24 ms a frame, 40 ms, then 24 ms again.
    let mut frames = stretch(20_000, 400);
    frames.extend(stretch(36_000, 400));
    frames.extend(stretch(20_000, 400));
    let (raw, paced) = both(&frames);
    // The heavier scene costs nothing at any time.
    assert!(mean(&paced.gaps[400..800]) < mean(&raw.gaps[400..800]) * 1.01);
    // The lighter one has its frames back within a second and a half.
    let after = &paced.gaps[800..];
    let mut time = 0;
    let back = after
        .windows(8)
        .position(|w| {
            time += w[0];
            mean(w) < 26_000.0
        })
        .expect("back at the lighter scene's pace");
    assert!(time < 1_500_000, "{back} frames, {time} us");
    assert!(mean(&after[back..]) < mean(&raw.gaps[800 + back..]) * 1.02);
}

#[test]
fn a_pace_that_swings_costs_few_frames_and_is_no_less_even() {
    let mut any = random();
    for period in [6.0f64, 30.0, 120.0] {
        let frames: Vec<Work> = (0..4_000)
            .map(|i| {
                (
                    (24_000.0 + 8_000.0 * (f64::from(i) / period).sin()) as u32 + any(6_000),
                    15_000,
                    10_000,
                )
            })
            .collect();
        let (raw, paced) = both(&frames);
        // The worst is a swing of a third every second: 4 % (what a chain two
        // frames deep cannot store, the quick half of it loses).
        assert!(
            mean(&paced.gaps) < mean(&raw.gaps) * 1.05,
            "{period}: {} {}",
            mean(&paced.gaps),
            mean(&raw.gaps)
        );
        assert!(step(&paced.gaps) <= step(&raw.gaps), "{period}");
    }
}

#[test]
fn a_title_its_submit_thread_limits_is_soon_left_alone() {
    // The hold is time that thread loses: held for good it would show a
    // frame every 34 ms, not 26.
    let frames: Vec<Work> = (0..10_000)
        .map(|i| (12_000, 12_000, if i % 2 == 0 { 18_000 } else { 34_000 }))
        .collect();
    let (raw, paced) = both(&frames);
    assert!(paced.sums.looks > 0);
    assert!(
        mean(&paced.gaps) < mean(&raw.gaps) * 1.03,
        "{} {}",
        mean(&paced.gaps),
        mean(&raw.gaps)
    );
}

#[test]
fn a_loading_or_a_new_cap_forgets_the_pace() {
    let t0 = Instant::now();
    let holding = || {
        let mut p = Pacer::new();
        p.tick_us = us(TICK);
        (p.target_us, p.mean_us, p.pace_us) = (26_000, 26_396.0, 26_396);
        p.released(t0);
        p
    };
    let mut p = holding();
    assert_eq!(p.arrived(t0 + GONE + Duration::from_micros(1), TICK), None);
    assert_eq!((p.target_us, p.gaps.len, p.from), (0, 0, None));
    let mut p = holding();
    assert_eq!(
        p.arrived(t0 + Duration::from_millis(10), Duration::from_millis(25)),
        None
    );
    assert_eq!((p.target_us, p.tick_us), (0, 25_000));
}

#[test]
fn a_timers_small_lateness_does_not_add_up() {
    let t0 = Instant::now();
    let at = |us: u64| t0 + Duration::from_micros(us);
    for (ended, next_from) in [(26_300, 26_000), (29_000, 29_000), (20_000, 20_000)] {
        let mut p = Pacer::new();
        p.tick_us = us(TICK);
        (p.target_us, p.mean_us, p.pace_us) = (26_000, 26_396.0, 26_396);
        p.released(t0);
        let due = p.arrived(at(18_000), TICK).expect("held");
        // The mean moves the target by a few microseconds.
        assert!(due.saturating_duration_since(at(25_900)) < Duration::from_micros(110));
        p.due = Some(at(26_000));
        p.released(at(ended));
        assert_eq!(p.from, Some(at(next_from)), "ended at {ended}");
        assert_eq!(p.went, Some(at(ended)));
    }
}
