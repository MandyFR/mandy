use super::*;

#[test]
fn it_is_abba_then_baab_and_then_the_other_way_round() {
    let order: String = (0..16).map(|block| if place(12, 4, block * 12).on { 'B' } else { 'A' }).collect();
    assert_eq!(order, "ABBABAABBAABABBA");
}

#[test]
fn a_line_and_a_curve_fall_out_of_eight_blocks_wherever_they_are() {
    for first in (0..4096).step_by(8) {
        let side = |on: bool| (first..first + 8).filter(move |&block| is_on(block) == on);
        assert_eq!((side(false).count(), side(true).count()), (4, 4));
        assert_eq!(side(false).sum::<u64>(), side(true).sum::<u64>());
        assert_eq!(side(false).map(|b| b * b).sum::<u64>(), side(true).map(|b| b * b).sum::<u64>());
    }
}

#[test]
fn what_comes_back_every_so_many_blocks_is_never_all_on_one_side() {
    // (With ABBABAAB again and again all of what comes every eighth block is.)
    for every in 2..=64 {
        let sides: Vec<_> = (0..1 << 14).step_by(every).map(is_on).collect();
        let on = sides.iter().filter(|&&on| on).count() as f64 / sides.len() as f64;
        assert!((on - 0.5).abs() < 0.3, "{on} at every {every}");
    }
}

#[test]
fn the_first_frames_of_a_block_do_not_count() {
    let of = |frame| place(10, 3, frame);
    assert_eq!(of(0), Place { block: 0, on: false, counted: false });
    assert!(!of(2).counted && of(3).counted && of(9).counted);
    assert_eq!(of(10), Place { block: 1, on: true, counted: false });
}

#[test]
fn a_trial_is_read_as_it_is_written() {
    let read = |said| Trial::read(said).map(|t| (t.called(), t.same, t.block, t.skip));
    assert_eq!(read("LEONIDA_A"), Ok(("LEONIDA_A".into(), false, BLOCK, SKIP)));
    // (One of this engine's needs no more than what it is called behind the word they all begin with.)
    assert_eq!(read(" LEONIDA_A + B , same, block = 40,skip=10,"), Ok(("LEONIDA_A+LEONIDA_NATIVE_B".into(), true, 40, 10)));
    for wrong in ["", "+", ",same", "A,40", "A,block=x", "A,skip=0", "A,skip=12", "A,block=4", "A,block=10001", "A,quartets=2"] {
        assert!(read(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn the_middle_does_without_the_ends_and_says_how_sure_it_is() {
    let near = |of: &[f64], (mean, about): (f64, f64)| {
        let (m, a) = middle(of).unwrap();
        assert!((m - mean).abs() < 1e-9 && (a - about).abs() < 1e-9, "{m} {a}");
    };
    // (Student's factor for one degree of freedom, times the error of the mean.)
    near(&[3.0, 1.0], (2.0, 12.71));
    // One of five at either end: the mean of 0.2, 0.3 and 0.4, by the spread of 0.2, 0.2, 0.3, 0.4 and 0.4.
    near(&[0.4, 9.0, 0.1, 0.3, 0.2], (0.3, 4.30 * (0.01f64 / 5.0).sqrt() * 5.0 / 3.0));
    assert_eq!(middle(&[1.0]), None);
    let (mean, about) = middle(&vec![0.5; 400]).unwrap();
    assert!((mean - 0.5).abs() < 1e-12 && about < 1e-9);
}

#[test]
fn a_place_is_what_it_is_by_itself_where_nobody_tries_it() {
    let trial = Live::new(Trial::read("LEONIDA_OTHER").unwrap());
    trial.turns(true);
    for live in [None, Some(&trial)] {
        for own in [false, true] {
            let site = Site::new("LEONIDA_THIS");
            assert_eq!(site.by(live, || own), own);
            // (It is asked once, and the short way has it from then on.)
            assert_eq!(site.on(|| unreachable!()), own);
        }
    }
    assert!(!trial.trial.names[0].1.load(Relaxed));
}

/// A game whose frames take turns of 17 and 23 ms, get heavier, hang now and then, cut to another place, and are done `gain` sooner with the switch on (by
/// what the place in the code is told while the frame is made). What the log says.
fn played(said: &str, gain: f64, frames: u32) -> Vec<String> {
    let (live, site) = (Live::new(Trial::read(said).unwrap()), Site::new("LEONIDA_THIS"));
    let (mut now, mut noise, mut lines) = (Instant::now(), 0x2545_f491_4f6c_dd1du64, Vec::new());
    let mut lists_before = false;
    for frame in 0..frames {
        let on = site.by(Some(&live), || true);
        noise ^= noise << 13;
        noise ^= noise >> 7;
        noise ^= noise << 17;
        let usual = if frame % 2 == 0 { 17.0 } else { 23.0 };
        // (A menu now and then, in which a frame takes next to nothing.)
        let menu = frame % 3000 > 2950;
        let mut took = if menu { 2.0 } else { usual } + f64::from(frame) * 1e-4 + (noise % 2000) as f64 / 1000.0 - 1.0;
        // The card is a frame behind: what was recorded before the turn counts for one frame more. (In a menu there is nothing to save.)
        if std::mem::replace(&mut lists_before, on) && !menu {
            took -= gain;
        }
        if frame % 701 == 700 {
            took += 90.0;
        }
        if frame > frames / 3 {
            took += 6.0;
        }
        now += Duration::from_secs_f64(took / 1000.0);
        lines.extend(live.frame(now, frame > 50 && !menu));
    }
    lines
}

/// What the last line says was saved, and give or take how much.
fn result(lines: &[String]) -> (f64, f64) {
    let line = lines.last().unwrap();
    let (saved, rest) = line.split_once(": ").unwrap().1.split_once(" ms").unwrap();
    let about = rest.split_once("give or take ").unwrap().1.split(';').next().unwrap();
    (saved.parse().unwrap(), about.parse().unwrap())
}

#[test]
fn a_tenth_of_a_millisecond_is_found_in_a_game_that_drifts_hangs_and_cuts() {
    let lines = played("LEONIDA_THIS", 0.1, 20_000);
    assert!(lines[0].starts_with("LEONIDA_THIS takes turns from here on"), "{}", lines[0]);
    // (One line for every eight times eight blocks of twelve frames, but for those a menu cut short.)
    let most = 1 + (20_000 - 52) / (12 * 8 * 8);
    assert!((most - 2..=most).contains(&lines.len()), "{} of {most}", lines.len());
    let (saved, about) = result(&lines);
    assert!((saved - 0.1).abs() <= about && saved > about && about < 0.05, "{}", lines.last().unwrap());
    assert!(lines.last().unwrap().contains(" long frames left out with it off and "));
}

#[test]
fn nothing_is_found_where_nothing_is_turned_or_nothing_gained() {
    for (said, gain) in [("LEONIDA_THIS,same", 5.0), ("LEONIDA_THIS", 0.0)] {
        let lines = played(said, gain, 20_000);
        let (saved, about) = result(&lines);
        assert!(saved.abs() <= about, "{}", lines.last().unwrap());
        assert_eq!(lines.last().unwrap().contains("nothing turned"), said.ends_with("same"));
    }
}

#[test]
fn a_name_no_place_asks_for_turns_nothing_and_is_told_of_once() {
    let lines = played("LEONIDA_THIS+LEONIDA_READ_ONCE", 1.0, 3 * PATIENCE);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("asks for LEONIDA_READ_ONCE in play") && lines[0].ends_with("nothing is turned"), "{}", lines[0]);
}

/// A menu stands before the world: nothing is turned or counted there, and the next eight blocks begin whole behind it.
#[test]
fn a_menu_is_no_part_of_it() {
    let (live, site) = (Live::new(Trial::read("LEONIDA_THIS").unwrap()), Site::new("LEONIDA_THIS"));
    let (mut now, on) = (Instant::now(), || site.by(Some(&live), || true));
    let mut frame = |world| {
        now += Duration::from_millis(16);
        live.frame(now, world)
    };
    on();
    assert!(frame(true).unwrap().contains("takes turns from here on") && !on());
    (0..BLOCK + 3).for_each(|_| _ = frame(true));
    assert!(on(), "in the second block");
    assert_eq!(live.run.lock().unwrap().took.len(), (BLOCK - SKIP) as usize);
    // (The switch is what it is by itself meanwhile.)
    (0..5).for_each(|_| assert!(frame(false).is_none() && on()));
    assert!(live.run.lock().unwrap().took.is_empty());
    assert!(frame(true).is_none());
    let run = live.run.lock().unwrap();
    assert_eq!((run.frames, run.saved.len()), (u64::from(BLOCK) * TOGETHER, 0));
    assert_eq!(live.turn.load(Relaxed), if is_on(TOGETHER) { NOW_ON } else { NOW_OFF });
}

/// Every switch that can take turns.
const ALL: [&str; 15] = [
    "BARRIERS_SETTLE",
    "DETILE_FAST",
    "JOB_SHORT_RAISED",
    "LISTS_NEAR",
    "RAY_BUILDS_NAMED",
    "RENDER_CONSTANTS_KEPT",
    "RENDER_LOOK_ONCE",
    "RENDER_PLACES_KEPT",
    "RENDER_RUNS_KEPT",
    "RENDER_SHORTCUTS",
    "RENDER_VIEWS_APART",
    "RENDER_VIEWS_ONCE",
    "RENDER_WAITS_THERE",
    "TABLES_STAY",
    "WRITTEN_PARTS",
];

/// With `LEONIDA_NATIVE_TEST_AB_BY_CHANCE=1`: what a switch that takes turns says to this use alone.
pub(super) fn by_chance() -> Option<bool> {
    static ON: OnceLock<bool> = OnceLock::new();
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x9e37_79b9);
    ON.get_or_init(|| std::env::var_os("LEONIDA_NATIVE_TEST_AB_BY_CHANCE").is_some()).then(|| {
        // (Two threads may get the same: that is chance as well.)
        let last = LAST.load(Relaxed).wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        LAST.store(last, Relaxed);
        last >> 31 == 1
    })
}

/// The document names them all, and has no other.
#[test]
fn the_document_has_every_switch_that_takes_turns() {
    let all = include_str!("../../../../docs/PC_RENDER.md");
    let part = all.split_once("### A switch against itself in one run").unwrap().1.split("\n#").next().unwrap();
    let named: Vec<_> = part.lines().filter_map(|l| l.strip_prefix("| `LEONIDA_NATIVE_")?.split('`').next()).collect();
    assert_eq!(named, ALL);
}

/// "Each use is decided by itself", tried: the tests that draw, copy, build and lay out on the card pass where each of these switches says something else at
/// each use, by chance. In a process of its own, since all others read the environment too. (Not those that count how often something was kept: that is what the
/// switches change.)
#[test]
fn what_is_drawn_is_the_same_whatever_each_use_says() {
    const TESTS: [&str; 6] = [
        "render::recorder::tests::draws_of_every_kind_make_the_picture_they_should",
        "render::recorder::tests::clears_copies_and_queries_do_what_the_engine_asks",
        "render::recorder::tests::a_stream_of_calls_reads_what_was_bound_for_each",
        "render::recorder::tests::tables_that_change_places_show_what_they_hold_now",
        "render::layouts::tests::what_shaders_write_of_a_depth_texture_goes_there_and_comes_back",
        "render::recorder::tests::structures::rays_hit_what_the_engine_described",
    ];
    if std::env::var_os("LEONIDA_NATIVE_TEST_AB_BY_CHANCE").is_some() || super::super::testgpu::Gpu::get().is_none() {
        return;
    }
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--test-threads=1"])
        .args(TESTS)
        .env("LEONIDA_NATIVE_TEST_AB_BY_CHANCE", "1")
        .env(ASKS, ALL.join("+"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && said.contains(&format!("{} passed", TESTS.len())), "{said}{}", String::from_utf8_lossy(&run.stderr));
}
