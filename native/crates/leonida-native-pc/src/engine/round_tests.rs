use std::sync::mpsc;
use std::thread::sleep;

use super::*;

const MS: u64 = 1_000_000;

thread_local! {
    /// It is on for this thread.
    pub(super) static HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The engine's records of jobs, with a phase for each and a view for every other one, and the events they say they are done by.
struct Game {
    jobs: Vec<[usize; 6]>,
    phases: Vec<[usize; 8]>,
    views: Vec<[i32; 0x80]>,
    books: Books,
}

const PHASE_AT: usize = 0x08;
const WAITS_AT: usize = 0x10;

impl Game {
    fn new() -> Game {
        let (mut jobs, mut phases) = (vec![[0usize; 6]; JOBS], vec![[0usize; 8]; JOBS]);
        let views: Vec<[i32; 0x80]> = (0..JOBS as i32).map(|i| std::array::from_fn(|at| if at == 0x184 / 4 { 500 + i } else { -1 })).collect();
        for (i, (job, phase)) in jobs.iter_mut().zip(&mut phases).enumerate() {
            phase[WAITS_AT / 8] = if i % 2 == 1 { views[i].as_ptr() as usize + 0x20 } else { 0 };
            job[PHASE_AT / 8] = phase.as_ptr() as usize;
            job[DONE_AT / 8] = 0x9000 + i;
        }
        let books = Books::new();
        let engines = Engines { first: jobs.as_ptr() as usize, size: size_of::<[usize; 6]>(), phase_at: PHASE_AT, waits_at: WAITS_AT };
        assert!(books.engines.set(engines).is_ok());
        Game { jobs, phases, views, books }
    }

    fn job(&self, i: usize) -> usize {
        self.jobs[i].as_ptr() as usize
    }

    fn event(&self, i: usize) -> usize {
        0x9000 + i
    }

    /// A thread takes job `i`, stands for `stands`, and does it in `f`.
    fn does(&self, mine: &RefCell<Mine>, i: usize, stands: Duration, f: impl FnOnce()) {
        // SAFETY: a record of ours, with a phase of ours.
        unsafe { self.books.takes(mine, self.job(i)) };
        if !stands.is_zero() {
            sleep(stands);
        }
        self.books.records(mine, f);
    }
}

fn way() -> RefCell<Way> {
    RefCell::new(Way { round: NO_ROUND, queued: [(0, 0); JOBS] })
}

fn mine() -> RefCell<Mine> {
    RefCell::new(Mine::NEW)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// In milliseconds, by this PC's clock.
fn of(ticks: u64) -> f64 {
    per_ms();
    sleep(ms(2));
    ticks as f64 / per_ms()
}

/// (By the clock, with sleeps: longer than asked for on a busy PC, never shorter.)
#[test]
fn a_round_has_the_job_it_slept_for_longest_and_what_held_that_up() {
    let game = Game::new();
    let (way, books) = (way(), &game.books);
    books.list(&way, || sleep(ms(3)));
    books.own(&way, &mine(), 62, || sleep(ms(2)));
    (0..3).for_each(|i| books.queues(&way, game.job(i), [7, 1, 11][i], i as u32));
    let (done, is_done) = mpsc::channel();
    std::thread::scope(|s| {
        s.spawn(|| {
            let mine = mine();
            game.does(&mine, 0, Duration::ZERO, || ());
            done.send(0).unwrap();
            // It stands for 20 ms, and then a program is slow to set, and it waits twice, the second time around something asked of Windows.
            game.does(&mine, 1, ms(20), || {
                let mut mine = mine.borrow_mut();
                mine.set(5 * MS);
                mine.set(2 * MS);
                mine.note(3, 0, 4 * MS);
                asks(&mut mine, "a new texture", "a test", 14 << 20, 11 * MS, 13 * MS);
                mine.note(2, 10 * MS, 16 * MS);
                sleep(ms(20));
            });
            done.send(1).unwrap();
            game.does(&mine, 2, Duration::ZERO, || ());
            done.send(2).unwrap();
        });
        for i in 0..3 {
            books.sleeps(&way, game.event(i), || assert_eq!(is_done.recv().unwrap(), i));
        }
    });
    books.own(&way, &mine(), 64, || books.ends_frame(&way, || sleep(ms(4))));
    books.over(&way);

    let (round, usual) = books.longest(Duration::from_secs(60), per_ms()).expect("a round");
    let late = round.late.expect("a job");
    assert_eq!((late.kind, late.job.view, round.jobs), (1, Some(501), 3));
    assert!(late.queued != 0 && late.job.taken >= late.queued && late.job.done > late.job.began, "{late:?}");
    assert!(of(late.job.began - late.job.taken) >= 19.9 && of(late.job.done - late.job.began) >= 19.9 && of(late.slept) >= 39.0, "{late:?}");
    assert!(late.job.cores.iter().all(|&core| core == u8::MAX || usize::from(core) < 64), "{late:?}");
    assert!(late.job.ran.is_some_and(|ran| of(ran) < of(late.job.done - late.job.began)), "it slept all the time: {late:?}");
    let kinds = late.job.noted.kinds;
    assert_eq!((kinds[3], kinds[2], kinds[ASKED]), ((4 * MS, 1), (4 * MS, 1), (2 * MS, 1)), "what was asked of Windows is not in the wait around it");
    assert_eq!((late.job.noted.sets.2, late.job.noted.asked.map(|a| (a.what, a.bytes))), (2, Some(("a new texture", 14 << 20))));
    assert!(of(round.listed) >= 2.9 && of(round.own) >= 5.9 && of(round.end) >= 3.9, "{round:?}");
    // (Which of its own phases was the longest the PC decides.)
    let [one, other, none] = round.longest;
    assert!([[62, 64], [64, 62]].contains(&[one.1, other.1]) && one.0 >= other.0 && one.0 + other.0 == round.own && none == (0, 0), "{round:?}");
    assert!(round.ran > 0 && of(round.ran) < of(round.took()) - 40.0, "it slept nearly all the time: {round:?}");
    assert!(round.done >= late.job.done - round.first && usual == round.done, "{round:?}");
    assert!(round.took() >= round.slept + round.own, "{round:?}");
    // 20 ms until the view's lists were there, 7 setting programs and 10 of waits: that has a name, and what it slept is the most there can be.
    let named = of(round.named(per_ms()));
    assert!((36.5..=of(late.slept) + 0.5).contains(&named), "{named}");
    assert!(game.phases.len() == JOBS && game.views.len() == JOBS);
}

#[test]
fn what_was_noted_outside_of_a_job_is_not_the_next_ones() {
    let game = Game::new();
    let mine = mine();
    mine.borrow_mut().note(1, 0, 9 * MS);
    mine.borrow_mut().set(99);
    let left = |i: usize| *game.books.done[i].0.lock().unwrap();
    game.does(&mine, 4, Duration::ZERO, || mine.borrow_mut().note(2, 20 * MS, 21 * MS));
    assert_eq!((left(4).noted.kinds[1], left(4).noted.kinds[2], left(4).noted.sets), ((0, 0), (MS, 1), (0, 0, 0)));
    assert_eq!((left(4).ran, left(4).view), (None, None), "a short one: nobody asks how much of that it worked");
    game.does(&mine, 5, Duration::ZERO, || ());
    assert_eq!((left(5).noted, left(5).view), (Noted::default(), None), "nor for whom it waited");
    game.does(&mine, 5, ms(4), || ());
    assert_eq!((left(5).ran, left(5).view), (None, Some(505)));
    game.does(&mine, 4, ms(4), || ());
    assert_eq!(left(4).view, None, "it has no view");
    // What is none of the engine's records is done, and nothing is said of it.
    game.does(&mine, 6, Duration::ZERO, || ());
    let before = left(6);
    // SAFETY: nothing is read where no record is.
    unsafe { game.books.takes(&mine, game.job(0) + 8) };
    assert_eq!(game.books.records(&mine, || 5), 5);
    assert_eq!(left(6), before);
}

/// (By the clock, with sleeps and work: on a busy PC it works for longer, and not for more of the processor's time than it asks for.)
#[test]
fn how_much_a_job_was_at_work_is_its_own() {
    let game = Game::new();
    let (way, mine) = (way(), mine());
    let works = |time: f64| {
        let from = cycles();
        while ((cycles() - from) as f64) < time * per_ms() {
            std::hint::spin_loop();
        }
    };
    let ran = |i: usize| game.books.done[i].0.lock().unwrap().ran.map(|ran| ran as f64 / per_ms());
    sleep(ms(5));
    works(20.0);
    game.books.list(&way, || ());
    game.does(&mine, 0, Duration::ZERO, || sleep(ms(5)));
    assert!(ran(0).is_some_and(|ran| ran < 4.0), "what it worked before the round is not the job's: {:?}", ran(0));
    game.does(&mine, 1, Duration::ZERO, || works(10.0));
    assert!(ran(1).is_some_and(|ran| (9.0..14.0).contains(&ran)), "{:?}", ran(1));
    // Short ones in between are taken off, and nobody asks with them.
    (0..40).for_each(|_| game.does(&mine, 2, Duration::ZERO, || works(0.2)));
    assert_eq!(ran(2), None);
    game.does(&mine, 3, Duration::ZERO, || sleep(ms(5)));
    assert!(ran(3).is_some_and(|ran| ran < 4.0), "{:?}", ran(3));
}

#[test]
fn a_wait_inside_another_counts_once_and_a_short_one_not_at_all() {
    let mut mine = Mine::NEW;
    mine.begins();
    for (kind, began, over) in [(0, 0, 10), (1, 21, 25), (1, 26, 30), (2, 20, 40), (3, 15, 50), (0, 50, 60)] {
        mine.note(kind, began * MS, over * MS);
    }
    assert_eq!([0, 1, 2, 3].map(|k| mine.noted.kinds[k]), [(20 * MS, 2), (8 * MS, 2), (12 * MS, 1), (15 * MS, 1)]);
    mine.note(4, 70 * MS, 70 * MS + SHORT - 1);
    assert_eq!(mine.noted.kinds[4], (0, 0));
    // More beside each other than there is room for.
    mine.begins();
    (0..3 * LAST as u64).for_each(|i| mine.note(5, (100 + 2 * i) * MS, (101 + 2 * i) * MS));
    mine.note(6, 90 * MS, 200 * MS);
    assert_eq!((mine.noted.kinds[5], mine.noted.kinds[6]), ((24 * MS, 24), (102 * MS, 1)), "of the last eight it is known");
}

#[test]
fn a_phase_inside_another_is_a_part_of_it_and_another_threads_is_none() {
    let game = Game::new();
    let (way, mine, books) = (way(), mine(), &game.books);
    books.own(&way, &mine, 5, || sleep(ms(2)));
    assert_eq!(way.borrow().round.own, 0, "no round goes on");
    books.list(&way, || ());
    books.own(&way, &mine, 62, || {
        mine.borrow_mut().note(1, 0, 2 * MS);
        books.own(&way, &mine, 99, || sleep(ms(3)));
        asks(&mut mine.borrow_mut(), "Evict", "a test", 1, 4 * MS, 7 * MS);
    });
    let round = way.borrow().round;
    assert_eq!(round.longest, [(round.own, 62), (0, 0), (0, 0)]);
    assert_eq!((round.noted.kinds[1], round.noted.kinds[ASKED], round.noted.asked.map(|a| a.what)), ((2 * MS, 1), (3 * MS, 1), Some("Evict")));
    books.own(&way, &mine, 64, || asks(&mut mine.borrow_mut(), "MakeResident", "a test", 1, 10 * MS, 11 * MS));
    let round = way.borrow().round;
    assert_eq!((round.longest.map(|l| l.1), round.noted.kinds[ASKED], round.noted.asked.map(|a| a.what)), ([62, 64, 0], (4 * MS, 2), Some("Evict")));
    // With nothing it slept for, those are what has a name.
    assert_eq!((round.named(1.0), round.longest[0].0 + round.longest[1].0), (round.own, round.own));
    // Of more than three the longest stay, the longest first.
    way.borrow_mut().round.longest = [(u64::MAX, 1), (ms(1).as_nanos() as u64, 2), (1, 3)];
    books.own(&way, &mine, 7, || ());
    assert_eq!(way.borrow().round.longest.map(|l| l.1), [1, 2, 7]);
    way.borrow_mut().round.longest = [(u64::MAX, 1), (u64::MAX, 2), (u64::MAX, 3)];
    books.own(&way, &mine, 7, || ());
    assert_eq!(way.borrow().round.longest.map(|l| l.1), [1, 2, 3]);
}

/// A round of `took` that was over at `ended`.
fn round(ended: u64, took: u64, done: u64) -> Round {
    Round { began: ended - took, ended, done, ..NO_ROUND }
}

#[test]
fn the_longest_of_the_last_rounds_is_told_of_and_what_is_usual() {
    let mut rounds = Rounds { kept: [None; KEPT], done: [0; ROUNDS], n: 0 };
    assert_eq!((rounds.longest(0), rounds.usual()), (None, 0));
    (1..=40).for_each(|i| rounds.add(round(100 * i, if i == 30 { 95 } else { 10 + i }, i)));
    assert_eq!(rounds.longest(0), Some(round(4000, 50, 40)), "the thirtieth is long forgotten");
    assert_eq!(rounds.usual(), 25, "the middle one of the tenth to the fortieth");
    rounds.add(round(4100, 77, 400));
    rounds.add(round(4200, 9, 3));
    assert_eq!(rounds.longest(4000).map(|r| r.ended), Some(4100));
    assert_eq!(rounds.longest(4101).map(|r| r.ended), Some(4200));
    assert_eq!(rounds.longest(4201), None);
}

#[test]
fn a_round_goes_from_the_list_to_the_wait_for_the_main_thread() {
    let game = Game::new();
    let (way, books) = (way(), &game.books);
    let rounds = || books.rounds().kept;
    books.over(&way);
    assert_eq!(rounds(), [None; KEPT], "none had begun");
    for _ in 0..2 {
        books.list(&way, || ());
        sleep(ms(3));
        books.over(&way);
        books.over(&way);
    }
    let [Some(last), Some(before), None, ..] = rounds() else { panic!("two") };
    assert!(of(last.took()) >= 2.9 && of(before.took()) >= 2.9 && before.ended < last.began, "{last:?} {before:?}");
    // Nothing of a round is left for the next, and when its jobs were done is counted from its own first.
    books.list(&way, || ());
    books.queues(&way, game.job(3), 5, 0);
    game.does(&mine(), 3, ms(2), || ());
    books.over(&way);
    let done = rounds()[0].unwrap().done;
    books.list(&way, || ());
    books.over(&way);
    assert!(of(done) >= 1.9, "{done}");
    assert_eq!(rounds()[0].map(|r| (r.done, r.jobs)), Some((0, 0)));
}

#[test]
fn what_has_a_name_is_no_more_than_what_it_slept() {
    let mut late = Late { kind: 1, queued: 0, from: 100, slept: 50, job: Done { taken: 60, began: 110, done: 150, ..NO_DONE } };
    assert_eq!(late.named(1.0), 10, "it stood before, too, but nobody slept for it then");
    late.job.taken = 104;
    assert_eq!(late.named(1.0), 6);
    late.job.noted.sets = (25 * MS, 20 * MS, 2);
    late.job.noted.kinds[4] = (3 * MS, 2);
    assert_eq!(late.named(1.0), 34);
    late.job.noted.sets.0 = 400 * MS;
    assert_eq!(late.named(1.0), 50);
}

/// No job was late: the thread worked itself, and the line names with what.
#[test]
fn what_it_does_itself_has_a_name() {
    let mut r = Round { began: 1_000, ended: 41_000, ran: 30_000, own: 31_000, longest: [(30_000, 62), (1_000, 64), (0, 0)], slept: 4_000, jobs: 60, ..NO_ROUND };
    assert_eq!(r.named(1000.0), 31_000);
    let line = r.say(1000.0, 0, 0, |kind| format!("phase {kind}"));
    assert!(line.contains("took 40.0 ms, 30.0 of it at work") && line.contains("31.0 in phases of its own (phase 62 30.0, phase 64 1.0; the frame's end 0.0 of all), 5.0 elsewhere"), "{line}");
    // Whichever is longer, for the two lie one after the other and the late job is the usual reason.
    r.late = Some(Late { kind: 1, queued: 0, from: 0, slept: 90_000, job: Done { taken: 0, began: 50_000, done: 90_000, ..NO_DONE } });
    assert_eq!(r.named(1000.0), 50_000);
}

#[test]
fn a_line_says_it_all() {
    // A thousand ticks a millisecond.
    let mut job = Done { thread: 4711, view: Some(7), taken: 10_300, began: 22_300, done: 57_900, ran: Some(2_136), cores: [3, 14], noted: Noted::default() };
    job.noted.sets = (31 * MS, 13_100_000, 12);
    job.noted.kinds[slow::On::Textures as usize] = (4_100_000, 1);
    job.noted.kinds[ASKED] = (2_500_000, 2);
    job.noted.asked = Some(Asked { what: "a new texture", of: "what the engine draws into", bytes: 14 << 20, took: 2_000_000 });
    let late = Late { kind: 1, queued: 10_200, from: 11_000, slept: 47_300, job };
    let mut r = Round { listed: 100, began: 9_600, ended: 67_700, first: 10_000, jobs: 71, done: 48_000, slept: 52_300, handing: 1_200, late: Some(late), ran: 4_900, ..NO_ROUND };
    let name = |kind: usize| format!("job {kind}");
    let say = |r: &Round| r.say(1000.0, 16_200, 0xff << 12, name);
    assert_eq!(
        say(&r),
        "the render thread's longest round took 58.1 ms, 4.9 of it at work (0.1 before it for the frame's list): 52.3 asleep for 71 jobs, 1.2 handing their lists over, 0.0 in phases of its own, 4.6 elsewhere; \
         it slept longest for job 1, 47.3 ms: queued at 0.2, taken at 0.3 by thread 4711, stood 12.0 ms until the lists of view 7 were there, begun at 12.3, done at 47.9, 6 % of it at work, done on a slow core; in it 12 slow settings \
         of programs 31.0 ms (the longest 13.1), waiting for textures 4.1 ms (1), asking Windows for memory 2.5 ms (2), the longest it asked Windows for was a new texture for what the engine \
         draws into (14.0 MiB), 2.0 ms; all jobs were done 48.0 ms after the first was queued, 16.2 as a rule"
    );
    (r.own, r.longest, r.end) = (4_600, [(3_500, 64), (900, 62), (0, 0)], 2_100);
    r.noted.kinds[ASKED] = (1_500_000, 1);
    r.noted.asked = Some(Asked { what: "Evict", of: "old pictures", bytes: 1 << 20, took: 1_500_000 });
    let late = r.late.as_mut().unwrap();
    (late.job.noted, late.job.ran, late.job.cores) = (Noted::default(), None, [u8::MAX, 11]);
    let line = say(&r);
    for has in [
        "4.6 in phases of its own (job 64 3.5, job 62 0.9; the frame's end 2.1 of all), 0.0 elsewhere; in it asking Windows for memory 1.5 ms (1), the longest it asked Windows for was Evict for old pictures (1.0 MiB), 1.5 ms; it slept",
        "view 7 were there, begun at 12.3, done at 47.9; all jobs",
    ] {
        assert!(line.contains(has), "{has}\n{line}");
    }
    r.late.as_mut().unwrap().job.view = None;
    r.noted.asked.as_mut().unwrap().took = 999_999;
    let line = say(&r);
    assert!(line.contains("by thread 4711, begun at 12.3") && !line.contains("Evict"), "{line}");
    for (cores, says) in [([12, 19], ", done at 47.9, on a slow core; all"), ([12, 20], ", done at 47.9, begun on a slow core; all")] {
        r.late.as_mut().unwrap().job.cores = cores;
        assert!(say(&r).contains(says), "{}", say(&r));
    }
    r.late = None;
    assert!(!say(&r).contains("slept longest"));
}

/// Another event than the record's: the engine waits for something else there, and nothing is said of a job.
#[test]
fn a_sleep_for_something_else_names_no_job() {
    let game = Game::new();
    let (way, books) = (way(), &game.books);
    books.list(&way, || ());
    books.queues(&way, game.job(0), 1, 0);
    books.sleeps(&way, game.event(1), || sleep(ms(2)));
    assert!(way.borrow().round.late.is_none() && of(way.borrow().round.slept) >= 1.9);
    // Another row of jobs begins at the first record again, and the first of all counts as the beginning.
    let first = way.borrow().round.first;
    books.queues(&way, game.job(0), 9, 0);
    books.sleeps(&way, game.event(0), || sleep(ms(3)));
    let round = way.borrow().round;
    assert_eq!((round.late.map(|l| l.kind), round.first, round.jobs), (Some(9), first, 2));
    // (Between the two lay the queueing, which is no handing over.)
    assert_eq!(round.handing, 0);
    books.sleeps(&way, game.event(1), || ());
    assert!(way.borrow().round.handing > 0);
}

/// What the line says of a job in which the calling thread does this: for the places in the renderer it is called from.
pub(crate) fn noted_in(f: impl FnOnce()) -> String {
    HERE.set(true);
    MINE.with(|mine| mine.borrow_mut().begins());
    f();
    HERE.set(false);
    let mut line = String::new();
    MINE.with(|mine| {
        mine.borrow_mut().open = false;
        mine.borrow().noted.say(&mut line);
    });
    line
}

/// (By the clock: over many steps it is as fast as the one everybody has.)
#[test]
fn windows_clock_is_where_it_is_looked_for() {
    assert!(is_shared());
    let (began, from) = (Instant::now(), steps());
    while steps() == from {
        std::hint::spin_loop();
    }
    sleep(ms(300));
    let (there, usual) = (100.0 * (steps() - from) as f64 / 1e6, began.elapsed().as_secs_f64() * 1000.0);
    assert!((there - usual).abs() < 40.0, "{there} {usual}");
}

#[test]
fn what_the_renderer_waits_for_comes_here() {
    let line = noted_in(|| {
        let began = Instant::now();
        sleep(ms(2));
        slow::spent(slow::On::Textures, began);
        sets(|| sleep(ms(2)));
    });
    assert!(line.starts_with("; in it 1 slow settings of programs ") && line.contains(", waiting for textures ") && line.ends_with(" ms (1)"), "{line}");
}

/// What a frame costs: 90 jobs on eight threads, with nothing in them. (17 frames written down in the game set 1,787 to 5,051 programs, 4,156 in the middle one, and
/// 907 to 1,046 in the list with the most.) (The numbers are for whoever reads them; the limits are for a busy PC and a build
/// nobody made fast.)
#[test]
fn a_round_costs_next_to_nothing() {
    const ROUNDS: u32 = 100;
    const MANY: usize = 90;
    let game = Game::new();
    let books = &game.books;
    let (way, mine) = (way(), mine());
    let each = |what: &str, n: u32, f: &mut dyn FnMut()| {
        let began = Instant::now();
        (0..n).for_each(|_| f());
        let ns = began.elapsed().as_nanos() as f64 / f64::from(n);
        println!("{what}: {ns:.1} ns");
        ns
    };
    let job = each("a job taken and recorded", 20_000, &mut || game.does(&mine, 1, Duration::ZERO, || ()));
    let asks = each("how long a thread was at work", 20_000, &mut || _ = std::hint::black_box(cycles()));
    HERE.set(true);
    let set = each("a program set", 1_000_000, &mut || sets(|| ()));
    HERE.set(false);
    mine.borrow_mut().begins();
    let note = each("a wait noted", 1_000_000, &mut || mine.borrow_mut().note(1, 0, MS));
    let round = each("the render thread's round of 90 jobs", 2_000, &mut || {
        books.list(&way, || ());
        (0..MANY).for_each(|i| books.queues(&way, game.job(i), 1, i as u32));
        (0..MANY).for_each(|i| books.sleeps(&way, game.event(i), || ()));
        books.own(&way, &mine, 64, || books.ends_frame(&way, || ()));
        books.over(&way);
    });
    let (jobs, long) = (MANY as f64, 20.0);
    println!("all threads of a frame together, with 20 long jobs, 4,200 programs set and 200 waits noted: {:.1} us", (round + job * jobs + asks * (8.0 + long) + set * 4200.0 + note * 200.0) / 1000.0);
    println!("those that follow each other, the render thread and a long job that sets 1,050: {:.1} us", (round + job + asks + set * 1050.0) / 1000.0);

    // The same with the threads beside each other: how much longer a round takes by the clock.
    let beside = |on: bool| {
        let taken: Vec<AtomicU64> = (0..MANY).map(|_| AtomicU64::new(0)).collect();
        let (turn, next) = (AtomicU64::new(0), AtomicU64::new(0));
        let took = Mutex::new(Duration::ZERO);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    let mine = self::mine();
                    loop {
                        let n = next.fetch_add(1, Relaxed);
                        let (of, i) = (n / MANY as u64 + 1, n as usize % MANY);
                        if of > u64::from(ROUNDS) {
                            return;
                        }
                        while turn.load(std::sync::atomic::Ordering::Acquire) < of {
                            std::thread::yield_now();
                        }
                        let work = || (0..200).for_each(|_| std::hint::spin_loop());
                        if on { game.does(&mine, i, Duration::ZERO, work) } else { work() }
                        taken[i].store(of, std::sync::atomic::Ordering::Release);
                    }
                });
            }
            let way = self::way();
            for of in 1..=u64::from(ROUNDS) {
                let began = Instant::now();
                if on {
                    books.list(&way, || ());
                    (0..MANY).for_each(|i| books.queues(&way, game.job(i), 1, i as u32));
                }
                turn.store(of, std::sync::atomic::Ordering::Release);
                for (i, done) in taken.iter().enumerate() {
                    let waits = || while done.load(std::sync::atomic::Ordering::Acquire) < of { std::thread::yield_now() };
                    if on { books.sleeps(&way, game.event(i), waits) } else { waits() }
                }
                if on {
                    books.over(&way);
                }
                *took.lock().unwrap() += began.elapsed();
            }
        });
        took.into_inner().unwrap().as_secs_f64() * 1e6 / f64::from(ROUNDS)
    };
    let mut both = [f64::MAX; 2];
    (0..24).for_each(|k| both[k % 2] = both[k % 2].min(beside(k % 2 == 1)));
    println!("a round of 90 short jobs on eight threads: {:.1} us without, {:.1} with it", both[0], both[1]);
    assert!(job < 100_000.0 && set < 10_000.0 && note < 10_000.0 && round < 5_000_000.0);
}

#[test]
fn the_longest_thing_asked_of_windows_is_kept() {
    let mut mine = Mine::NEW;
    asks(&mut mine, "a new heap", "nobody's job", 1, 0, 9 * MS);
    assert_eq!(mine.noted.asked, None);
    mine.begins();
    for (of, took) in [("the first", 2), ("the second", 5), ("the third", 3)] {
        asks(&mut mine, "a new heap", of, 7, 20 * MS, (20 + took) * MS);
    }
    assert_eq!(mine.noted.asked, Some(Asked { what: "a new heap", of: "the second", bytes: 7, took: 5 * MS }));
}
