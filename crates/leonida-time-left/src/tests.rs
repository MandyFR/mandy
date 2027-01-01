use super::{Countdown, Measured, Pace, Times, awake, plausible, step};

/// A folder of its own for a test, gone with it.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("leonida-time-left-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn file(&self) -> std::path::PathBuf {
        self.0.join(Times::FILE)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn near(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 1e-6 * b.abs().max(1.0))
}

#[test]
fn what_a_step_took_is_there_at_the_next_preparation() {
    let folder = Folder::new("kept");
    let file = folder.file();
    Times::add(&file, &[("shaders", 181.0, 400_000.0), ("starts", 710.5, 223.0)]).unwrap();
    // Another step's, later: the first ones stay.
    Times::add(&file, &[("store", 7.0, 100_000.0)]).unwrap();
    let times = Times::read(&file);
    assert!(near(times.each("shaders"), 181.0 / 400_000.0), "{times:?}");
    assert!(near(times.each("starts"), 710.5 / 223.0), "{times:?}");
    assert!(near(times.each("store"), 7.0 / 100_000.0), "{times:?}");
    assert_eq!(times.each("another"), None);
    // Nothing else is left beside it.
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
}

#[test]
fn a_file_that_is_missing_torn_or_of_another_version_is_no_obstacle() {
    let folder = Folder::new("torn");
    let file = folder.file();
    assert_eq!(Times::read(&file), Times::default());
    let text = "# of a later version\nshaders 100 50\r\nstarts x 3\nstore 5\nlater 1 2 3\nnaming -4 10\nothers 3 0\n\
                drawn NaN 4\nblobs inf 4\npipelines 4500 22";
    std::fs::write(&file, text).unwrap();
    let times = Times::read(&file);
    assert!(near(times.each("shaders"), 2.0));
    // (The last line has no end: it was cut, and its numbers with it.)
    for what in ["starts", "store", "later", "naming", "others", "drawn", "blobs", "pipelines"] {
        assert_eq!(times.each(what), None, "{what}");
    }
    std::fs::write(&file, [0xff, 0xfe, 0, 10, b'a', b' ', b'8', b' ', b'2', 10]).unwrap();
    assert!(near(Times::read(&file).each("a"), 4.0), "bytes that are no text cost their line");
    // A step this version does not know stays for the one that does.
    std::fs::write(&file, "of-a-later-version 6 2\n").unwrap();
    Times::add(&file, &[("shaders", 1.0, 1.0)]).unwrap();
    assert!(near(Times::read(&file).each("of-a-later-version"), 3.0));
}

/// The last time counts most, but twenty small updates of 27 pipelines do not wipe out the 90,000 of a whole list.
#[test]
fn the_last_time_counts_by_how_much_it_did() {
    let mut times = Times::default();
    times.note("others", 900.0, 90_000.0);
    times.note("others", 1800.0, 90_000.0);
    let each = times.each("others").unwrap();
    assert!(each > 0.016 && each < 0.02, "{each}");
    (0..20).for_each(|_| times.note("others", 27.0, 27.0));
    assert!(times.each("others").unwrap() < 0.025, "{times:?}");
    // What says nothing is not noted.
    for (secs, units) in [(0.0, 5.0), (5.0, 0.0), (f64::NAN, 1.0), (1.0, f64::INFINITY), (-1.0, 2.0)] {
        times.note("nothing", secs, units);
    }
    assert_eq!(times.each("nothing"), None);
}

/// 8,914 pipelines that took half a second each say nothing of 80,000 others: those are not counted at that pace.
#[test]
fn what_was_timed_is_not_counted_for_more_than_there_were() {
    let mut times = Times::default();
    times.note("others", 4_000.0, 8_000.0);
    assert!(near(times.of("others", 2_000.0), 1_000.0));
    assert!(near(times.of("others", 90_000.0), 4_000.0));
    assert_eq!(times.of("drawn", 1.0), None);
}

/// With nothing remembered: how it went since the first, and none before half a minute.
#[test]
fn a_pace_nobody_knows_is_measured_first() {
    let mut pace = Pace::new(None, 1000.0, 0.0);
    assert_eq!(pace.left(8.0, 1.0, 1000.0), None);
    assert_eq!(pace.left(37.9, 290.0, 710.0), None);
    assert!(near(pace.left(38.0, 301.0, 699.0), 69.9), "ten a second since the first");
    // Nothing done since the first: nobody knows.
    let mut pace = Pace::new(None, 1000.0, 0.0);
    assert!((0..=10).all(|call| pace.left(10.0 * call as f64, 5.0, 10.0).is_none()));
}

/// The end of a list goes faster than the whole did: the last half minute tells it. When that goes slower, the whole
/// stands: a few dear ones between are not how the rest goes.
#[test]
fn the_last_half_minute_counts_when_it_goes_faster() {
    for known in [Some(1.0), None] {
        let mut pace = Pace::new(known, 1000.0, 0.0);
        let mut done = 0.0;
        let mut goes = |from: i32, to: i32, each: f64, all: f64| {
            let mut left = None;
            for second in from..to {
                done += each;
                left = pace.left(f64::from(second), done, all - done);
            }
            (left.unwrap(), all - done)
        };
        let (left, more) = goes(0, 400, 1.0, 1000.0);
        assert!((left - more).abs() < 0.02 * more, "{known:?}: {left:.0} s for {more:.0}");
        // Four times as slow for half a minute: 592 are left at about one a second.
        let (left, more) = goes(400, 432, 0.25, 1000.0);
        assert!(left < 1.2 * more, "{known:?}: {left:.0} s for {more:.0}");
        // Then four times as fast.
        let (left, more) = goes(432, 463, 4.0, 1000.0);
        assert!((left - more / 4.0).abs() < 0.1 * more, "{known:?}: {left:.0} s for {more:.0}");
    }
}

/// Remembered, it is said from the first second; what this time shows counts more and more.
#[test]
fn a_remembered_pace_is_used_at_once_and_corrected() {
    // Remembered: 2 s a unit. This time: 1 s.
    let mut pace = Pace::new(Some(2.0), 500.0, 100.0);
    assert_eq!(pace.left(100.0, 0.0, 500.0), None);
    let mut before = pace.left(101.0, 1.0, 499.0).unwrap();
    assert!((950.0..1000.0).contains(&before), "from the first second on: {before}");
    for s in 2..=250 {
        let left = pace.left(100.0 + s as f64, s as f64, 500.0 - s as f64).unwrap();
        assert!(left < before, "{s} s: {left}");
        before = left;
    }
    assert!((250.0..300.0).contains(&before), "half way, 250 s are left: {before}");
    // A PC that has something else to do from here on: five minutes later it is mostly the new pace that counts.
    let mut pace = Pace::new(Some(1.0), 1000.0, 0.0);
    for s in 1..=300 {
        pace.left(s as f64, s as f64, 1000.0);
    }
    for s in 1..=600 {
        pace.left(300.0 + s as f64, 300.0 + s as f64 / 4.0, 1000.0);
    }
    let left = pace.left(900.0, 450.0, 100.0).unwrap();
    assert!(left > 300.0, "100 left at 4 s each: {left}");
}

#[test]
fn the_time_said_goes_down_with_the_clock_and_moves_slowly_to_a_new_one() {
    let mut said = Countdown::default();
    assert_eq!(said.say(0.0, Some(600.0)), 600.0, "the first one is said as it is");
    assert_eq!(said.say(1.0, Some(599.0)), 599.0);
    // The estimate doubles: no jump, a twentieth of the way a second.
    let next = said.say(1.25, Some(1200.0));
    assert!((598.0..608.0).contains(&next), "{next}");
    // It halves: a fifth of the way a second.
    let lower = said.say(1.5, Some(300.0));
    assert!((580.0..595.0).contains(&lower), "{next}, then {lower}");
    // Nor after a step that said nothing for half a minute: a quarter of the way.
    let mut said = Countdown::default();
    said.say(0.0, Some(600.0));
    let next = said.say(30.0, Some(100.0));
    assert!((440.0..570.0).contains(&next), "{next}");
    // It gets there, as the estimate goes down with the clock too.
    let mut last = next;
    for s in 1..=80 {
        last = said.say(30.0 + s as f64, Some(100.0 - s as f64));
    }
    assert!((20.0..30.0).contains(&last), "{last}");
}

#[test]
fn it_never_says_0_while_something_is_left_and_says_0_for_not_known() {
    let mut said = Countdown::default();
    assert_eq!(said.say(0.0, None), 0.0);
    said.say(1.0, Some(3.0));
    for s in 2..20 {
        assert!(said.say(s as f64, Some(0.2)) >= 1.0, "{s}");
    }
    // Forgotten, then known again: said as it is, not counted on from what was said before.
    said.forget();
    assert_eq!(said.say(20.0, None), 0.0);
    assert_eq!(said.say(21.0, Some(500.0)), 500.0);
}

/// Once a time was said it does not go away because nobody can tell just now how it goes: the clock goes on.
#[test]
fn a_time_that_was_said_goes_on() {
    let mut said = Countdown::default();
    said.say(0.0, Some(60.0));
    assert_eq!([10.0, 11.0, 59.0, 90.0].map(|secs| said.say(secs, None)), [50.0, 49.0, 1.0, 1.0]);
}

/// A start that goes on where one was stopped passes over what is made in no time: that is not this PC's pace, and no
/// time is known while it lasts.
#[test]
fn what_was_there_already_says_nothing_of_the_pace() {
    let mut pace = Pace::new(Some(0.2), 2000.0, 0.0);
    pace.left(0.5, 300.0, 1700.0);
    pace.left(1.0, 600.0, 1400.0);
    assert_eq!(pace.left(1.5, 1000.0, 1000.0), None, "it does not go as remembered");
    pace.left(2.0, 1000.0, 1000.0);
    let left = pace.left(3.0, 1005.0, 995.0).unwrap();
    assert!((190.0..210.0).contains(&left), "{left}");
    // From there on it goes as before.
    for s in 4..=100 {
        let more = 1000.0 - 5.0 * (s - 1) as f64;
        let left = pace.left(s as f64, 2000.0 - more, more).unwrap();
        assert!((left - 0.2 * more).abs() < 0.1 * more, "{s} s: {left:.0} said for {:.0}", 0.2 * more);
    }
    let left = pace.left(101.0, 1500.0, 500.0).unwrap();
    assert!((95.0..105.0).contains(&left), "{left}");
    // Nor does the time go away when it goes that fast later: it is how it goes then.
    let mut pace = Pace::new(Some(1.0), 1000.0, 0.0);
    for s in 0..=60 {
        pace.left(s as f64, s as f64, 1000.0 - s as f64);
    }
    for s in 1..=20 {
        let more = 940.0 - 12.0 * s as f64;
        let left = pace.left(60.0 + s as f64, 1000.0 - more, more).unwrap();
        assert!((left - more / 12.0).abs() < 1.0, "{s} s: {left:.0} said for {:.0}", more / 12.0);
    }
    // A PC that is four times as fast is one, though.
    let mut pace = Pace::new(Some(0.2), 2000.0, 0.0);
    for s in 1..=60 {
        pace.left(s as f64, 20.0 * s as f64, 100.0);
    }
    let left = pace.left(61.0, 1220.0, 400.0).unwrap();
    assert!((20.0..40.0).contains(&left), "{left}");
}

/// The native engine asks twenty times a second, and one pipeline that ends is seconds of work at once: that is how it
/// goes, not work that was there.
#[test]
fn a_dear_one_that_ends_is_work_done() {
    let (known, all) = (0.07, 10_000.0);
    let mut pace = Pace::new(Some(known), all, 0.0);
    for call in 1..=6_000 {
        let secs = f64::from(call) / 20.0;
        // One of two seconds every other second.
        let done = (secs / 2.0).floor() * 2.0 / known;
        let left = pace.left(secs, done, all - done);
        if secs > 1.0 {
            let left = left.unwrap_or_else(|| panic!("{secs} s: not known"));
            assert!((left - (700.0 - secs)).abs() < 0.12 * (700.0 - secs) + 5.0, "{secs} s: {left:.0} said");
        }
    }
}

/// Everything there already (the shaders of a short preparation): 14 s of what took 170. "4 min" was said for them.
#[test]
fn a_step_that_was_all_there_says_no_time() {
    let mut pace = Pace::new(Some(170.0 / 400.0), 400.0, 0.0);
    for quarter in 0..56 {
        let secs = f64::from(quarter) / 4.0;
        let left = pace.left(secs, 400.0 * secs / 14.0, 400.0 * (1.0 - secs / 14.0));
        assert_eq!(left, None, "{secs} s");
    }
}

/// A remembered pace that is far too slow (another PC's, a faster card since) is dropped once this one has gone on for
/// half a minute: taken for "there already" for good, 4,047 s were said for 350.
#[test]
fn a_pace_far_too_slow_is_dropped() {
    for wrong in [2.0, 5.0, 9.0, 11.0, 40.0, 1000.0] {
        let real = 700.0 / 10_000.0;
        let mut pace = Pace::new(Some(real * wrong), 10_000.0, 0.0);
        for quarter in 1..1400 {
            let secs = f64::from(quarter) / 4.0;
            pace.left(secs, secs / real, 10_000.0 - secs / real);
        }
        let left = pace.left(350.0, 5_000.0, 5_000.0).unwrap();
        let most = if wrong < 10.0 { 420.0 } else { 370.0 };
        assert!((330.0..most).contains(&left), "{wrong} times too slow: {left:.0} said, 350 left");
    }
}

/// The PC sleeps for eight hours at 100 s of 700: neither pace takes that for work.
#[test]
fn a_night_asleep_is_no_work() {
    for known in [Some(0.07), None] {
        let mut pace = Pace::new(known, 10_000.0, 0.0);
        for second in 1..=690 {
            let secs = f64::from(second) + if second > 100 { 28_800.0 } else { 0.0 };
            let left = pace.left(secs, f64::from(second) / 0.07, 10_000.0 - f64::from(second) / 0.07);
            if second > 31 {
                let (left, truly) = (left.unwrap(), 700.0 - f64::from(second));
                assert!((left - truly).abs() < 0.05 * truly + 5.0, "{known:?}, {second} s: {left:.0} said, {truly:.0} left");
            }
        }
    }
}

/// Seconds that go on with the clock (those the PC slept are left out, which no test can show).
#[test]
fn the_clock_goes_on() {
    let (from, began) = (awake(), std::time::Instant::now());
    std::thread::sleep(std::time::Duration::from_millis(300));
    let (went, truly) = (awake() - from, began.elapsed().as_secs_f64());
    assert!((went - truly).abs() < 0.1, "{went} s, {truly} s");
}

/// A file with numbers nobody can have measured costs those lines: they were days, or a panic, at every start.
#[test]
fn numbers_nobody_can_have_measured_are_not_read() {
    let folder = Folder::new("huge");
    let file = folder.file();
    for line in ["1e300 1", "1e16 1", "700000 100000", "4000 1", "1 1e-320", "1e-300 1e300", "0 5", "-3 5", "5 -3", "1e308 1e-5"] {
        std::fs::write(&file, format!("{} {line}\nstore 7 100000\n", step::NATIVE_PIPELINES)).unwrap();
        let times = Times::read(&file);
        assert_eq!(times.each(step::NATIVE_PIPELINES), None, "{line}");
        assert!(times.each(step::STORE).is_some(), "{line}");
    }
    // Nor written: what would not be read says nothing.
    let mut times = Times::default();
    times.note(step::STARTS, 1e9, 1.0);
    assert_eq!(times, Times::default());
    // Four hours of one PC's list, and a pipeline that takes a minute, are.
    std::fs::write(&file, "native-list 14400 100\nothers 60 1\n").unwrap();
    assert!(Times::read(&file).each(step::OTHERS).is_some() && Times::read(&file).each(step::NATIVE_LIST).is_some());
}

/// Whatever is estimated, what is said has five digits at most and is a number.
#[test]
fn what_is_said_can_always_be_read() {
    for left in [1e300, f64::INFINITY, f64::NAN, 1e7] {
        let mut said = Countdown::default();
        for second in 0..3 {
            let line = format!("{:.0}", said.say(f64::from(second), Some(left)));
            assert!(line.parse::<u64>().is_ok_and(|n| n <= 359_999), "{left}: {line}");
        }
    }
}

/// A step tells how long a list takes only by most of a large one: it has costs of its own before the first.
#[test]
fn only_most_of_a_large_list_tells_its_time() {
    let folder = Folder::new("list");
    let preparation = super::Preparation::new(Some(folder.file()));
    preparation.note_list(step::LOOK_OVER, 2.0, 8, 100_000);
    preparation.note_list(step::LOOK_OVER, 2.0, 50_000, 100_000);
    preparation.note_list(step::STORE, 1.0, 30, 30);
    assert_eq!(Times::read(&folder.file()), Times::default());
    preparation.note_list(step::LOOK_OVER, 10.0, 95_000, 100_000);
    assert_eq!(Times::read(&folder.file()).each(step::LOOK_OVER), Some(10.0 / 95_000.0));
}

/// The pace of another PC is there for the first seconds alone: nothing is said in them, and from then on it goes by what this one does.
#[test]
fn another_pcs_pace_gives_way_within_seconds() {
    let all = 26_422.0;
    for slower in [0.5, 1.0, 2.5] {
        let (theirs, here) = (0.0175, 0.0175 * slower);
        let mut pace = Pace::of_another(theirs);
        for second in 1..=300 {
            let done = f64::from(second) / here;
            match pace.left(f64::from(second), done, all - done) {
                None => assert!(second < 10, "{second}"),
                Some(left) => {
                    let (off, allowed) = (left / (here * (all - done)) - 1.0, if second < 30 { 0.35 } else if second < 60 { 0.2 } else { 0.12 });
                    assert!(second >= 10 && off.abs() < allowed, "{slower} times as slow, {second} s: {off:+.2}");
                }
            }
        }
    }
}

/// How long the pipelines take is told from the programs: twice as slow a PC takes twice as long for both, whatever its threads.
#[test]
fn what_comes_behind_goes_by_how_fast_a_pc_is() {
    for kind in ["nvidia-32", "nvidia-32-without-rays", "amd-64-rdna3", "amd-64-later", "intel-32", "other-32"] {
        let pc = Measured::of(kind);
        // (An RTX 5070 Ti's took 583 s, an RTX 4060's 918 and an RTX 5090's 474, and the pack between them 46 and 75; the last one's was timed with the programs, 230 s.)
        for (programs, threads, beside, list) in [(192.0, 27, 46.0, 583.0), (320.0, 15, 75.0, 918.0), (186.0, 31, 44.0, 474.0)] {
            let each = programs / 26_422.0;
            let told = [pc.list_behind(each, threads, threads - 1) / list, each * pc.beside / beside];
            assert!(told.iter().all(|part| (0.9..1.1).contains(part)), "{kind}: {told:?}");
        }
    }
    // An M4 Max took 333 and 368 s behind programs that took it 464.
    for kind in ["amd-32-later-mac", "amd-32-later-mac-without-rays"] {
        let (mac, each) = (Measured::of(kind), 464.0 / 26_422.0);
        assert!([mac.list_behind(each, 13, 12), 11.04e6 * mac.unit_behind(each, 13, 12)].iter().all(|secs| (315.0..385.0).contains(secs)) && mac.beside == 0.0, "{kind}: {mac:?}");
    }
    // A time from before goes first, but for one that was none.
    assert_eq!([plausible(Some(120.0), 330.0), plausible(Some(900.0), 330.0), plausible(Some(52.0), 330.0), plausible(None, 330.0)], [120.0, 900.0, 330.0, 330.0]);
}

/// A list the driver had already, 52 s, is not what the next one takes; nor does such a one spoil what is known.
#[test]
fn what_a_driver_had_already_is_not_kept_as_its_time() {
    let folder = Folder::new("had-already");
    let (file, list) = (folder.file(), |secs: f64| [(step::NATIVE_LIST, secs, step::NATIVE_LIST_PARTS)]);
    let known = || Times::read(&file).each(step::NATIVE_LIST).map(|part| part * step::NATIVE_LIST_PARTS);
    Times::take(&file, &list(52.0)).unwrap();
    Times::take(&file, &list(333.0)).unwrap();
    assert!(near(known(), 333.0), "{:?}", known());
    Times::take(&file, &list(52.0)).unwrap();
    assert!(near(known(), 333.0), "{:?}", known());
    Times::take(&file, &list(360.0)).unwrap();
    assert!(known().is_some_and(|secs| (333.0..360.0).contains(&secs)), "{:?}", known());
    // What nobody timed is there as it was put last.
    Times::put(&file, step::NATIVE_FORESEEN, 30.0, 1e6).unwrap();
    Times::put(&file, step::NATIVE_FORESEEN, 70.0, 1e6).unwrap();
    assert!(near(Times::read(&file).each(step::NATIVE_FORESEEN).map(|each| each * 1e6), 70.0));
    assert!(known().is_some());
}
