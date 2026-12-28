use super::{Pipelines, WorkLeft};
use crate::{Times, step};

/// A precompile of `of` whose pipelines take `ms` each and whose processes take `start` seconds to begin their first,
/// `running` of them at once: what is said at each second, what is truly left then, and what it took.
fn goes(of: Pipelines, running: usize, start: f64, ms: f64, times: &Times) -> (Vec<(f64, Option<f64>, f64)>, WorkLeft) {
    enum Event {
        Begins,
        Made(bool),
        Ends,
    }
    let all = of.drawn + of.others;
    let mut free = vec![0.0f64; running];
    let mut events = Vec::new();
    for given in (0..all).step_by(of.each) {
        let slot = (0..free.len()).min_by(|&a, &b| free[a].total_cmp(&free[b])).unwrap();
        events.push((free[slot], Event::Begins));
        let mut at = free[slot] + start;
        for n in given..all.min(given + of.each) {
            at += ms / 1000.0;
            events.push((at, Event::Made(n < of.drawn)));
        }
        events.push((at, Event::Ends));
        free[slot] = at;
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let end = events.last().map_or(0.0, |last| last.0);
    let mut work = WorkLeft::new(of, 0.0, times);
    let mut said = Vec::new();
    let mut second = 0.0;
    for (at, event) in events {
        while second < at {
            said.push((second, work.left(second), end - second));
            second += 1.0;
        }
        match event {
            Event::Begins => work.begins(at),
            Event::Made(drawn) => work.made(drawn, ms),
            Event::Ends => work.ends(at, start * 1000.0),
        }
    }
    (said, work)
}

const WHOLE: Pipelines = Pipelines { drawn: 0, others: 92_000, at_once: 16, each: 40 };

/// A process takes 4 s to begin its first pipeline and a second for its 40: what is left is mostly starting processes.
/// With the pipelines' own time alone, a third of it was said.
#[test]
fn the_start_of_each_process_counts() {
    let (said, _) = goes(WHOLE, 16, 4.0, 25.0, &Times::default());
    assert!((700.0..740.0).contains(&said[0].2), "{}", said[0].2);
    assert!(said.iter().take_while(|s| s.0 < 15.0).all(|s| s.1.is_none()), "nothing is known yet");
    for (secs, left, truly) in said.into_iter().filter(|s| s.0 >= 45.0 && s.2 > 30.0) {
        let left = left.unwrap_or_else(|| panic!("{secs} s: not known"));
        assert!((0.75..1.25).contains(&(left / truly)), "{secs} s: {left:.0} said, {truly:.0} left");
    }
}

/// What it took is what the next one is told by: that one says its time from the first second.
#[test]
fn the_next_precompile_knows_its_time_from_the_first_second() {
    let (_, work) = goes(WHOLE, 16, 4.0, 25.0, &Times::default());
    let mut times = Times::default();
    for (step, secs, units) in work.took() {
        times.note(step, secs, units);
    }
    assert!((times.each(step::STARTS).unwrap() - 4.0).abs() < 0.1, "{times:?}");
    assert!((times.each(step::OTHERS).unwrap() - 0.025).abs() < 0.001, "{times:?}");
    assert_eq!(times.each(step::DRAWN), None, "none was made");
    let (said, _) = goes(WHOLE, 16, 4.0, 25.0, &times);
    for (secs, left, truly) in said.into_iter().filter(|s| s.2 > 30.0) {
        let left = left.unwrap_or_else(|| panic!("{secs} s: not known"));
        assert!((0.8..1.2).contains(&(left / truly)), "{secs} s: {left:.0} said, {truly:.0} left");
    }
}

/// Remembered of 8,900 pipelines that took half a second each: 92,000 are not told by that, but by their processes'
/// starts and what those 8,900 took. And a wrong memory is gone within the first minutes.
#[test]
fn a_few_dear_pipelines_do_not_tell_the_time_of_all() {
    let mut times = Times::default();
    times.note(step::OTHERS, 4_272.0, 8_914.0);
    times.note(step::STARTS, 713.0, 223.0);
    let first = WorkLeft::new(WHOLE, 0.0, &times).left(0.0).unwrap();
    assert!((600.0..900.0).contains(&first), "{first}");
    let (said, _) = goes(WHOLE, 16, 8.0, 100.0, &times);
    for (secs, left, truly) in said.into_iter().filter(|s| s.0 >= 120.0 && s.2 > 30.0) {
        let left = left.unwrap();
        assert!((0.75..1.25).contains(&(left / truly)), "{secs} s: {left:.0} said, {truly:.0} left");
    }
}

/// Short of memory, fewer processes run than were to: what is left takes them longer.
#[test]
fn fewer_processes_than_asked_take_longer() {
    let (said, _) = goes(WHOLE, 4, 4.0, 25.0, &Times::default());
    for (secs, left, truly) in said.into_iter().filter(|s| s.0 >= 60.0 && s.2 > 30.0) {
        let left = left.unwrap();
        assert!((0.75..1.25).contains(&(left / truly)), "{secs} s: {left:.0} said, {truly:.0} left");
    }
}

#[test]
fn nothing_is_left_once_all_are_made() {
    let of = Pipelines { drawn: 30, others: 27, at_once: 2, each: 40 };
    let (_, work) = goes(of, 2, 1.0, 10.0, &Times::default());
    assert_eq!(work.left(20.0), Some(0.0));
    assert_eq!(work.took(), [], "57 pipelines say nothing of a list's");
    let nothing = Pipelines { drawn: 0, others: 0, at_once: 16, each: 40 };
    assert_eq!(WorkLeft::new(nothing, 0.0, &Times::default()).left(0.0), Some(0.0));
}

/// Each kind is remembered as itself: those drawn before take ten times as long, and are an eighteenth of a list.
#[test]
fn each_kind_is_remembered_as_itself() {
    let of = Pipelines { drawn: 5_000, others: 85_000, at_once: 16, each: 40 };
    let mut work = WorkLeft::new(of, 0.0, &Times::default());
    work.begins(0.0);
    (0..5_000).for_each(|_| work.made(true, 400.0));
    (0..85_000).for_each(|_| work.made(false, 40.0));
    work.ends(5_400.0, 3_000.0);
    let took = work.took();
    assert_eq!(took, [(step::DRAWN, 2_000.0, 5_000.0), (step::OTHERS, 3_400.0, 85_000.0), (step::STARTS, 3.0, 1.0)]);
    let mut times = Times::default();
    took.iter().for_each(|&(step, secs, units)| times.note(step, secs, units));
    // 2,000 and 3,400 s of pipelines and 2,250 starts of 3 s, by 16.
    assert_eq!(WorkLeft::new(of, 0.0, &times).left(0.0).unwrap().round(), 759.0);
    // An update of the drawn ones alone takes their time.
    let drawn = Pipelines { others: 0, ..of };
    assert_eq!(WorkLeft::new(drawn, 0.0, &times).left(0.0).unwrap().round(), 148.0);
}

/// Two processes are enough for 57 pipelines, whatever the PC could run.
#[test]
fn no_more_processes_run_than_there_are() {
    let mut times = Times::default();
    times.note(step::STARTS, 300.0, 100.0);
    let few = Pipelines { drawn: 0, others: 57, at_once: 16, each: 40 };
    let left = WorkLeft::new(few, 0.0, &times).left(0.0).unwrap();
    assert!((2.0..2.3).contains(&left), "57 / 40 starts of 3 s, by two: {left}");
}

/// The PC sleeps for eight hours while 16 pipelines are being made: their processes count them, and nobody else does.
#[test]
fn a_pipeline_that_took_a_night_is_not_remembered() {
    let night = |slept: f64| {
        let mut work = WorkLeft::new(WHOLE, 0.0, &Times::default());
        work.begins(0.0);
        (0..50_000).for_each(|_| work.made(false, 25.0));
        (0..16).for_each(|_| work.made(false, 25.0 + slept));
        let left = work.left(100.0).unwrap();
        (0..41_984).for_each(|_| work.made(false, 25.0));
        work.ends(700.0, 3_000.0);
        (left, work.took()[1].1)
    };
    let ((left, took), (truly, truly_took)) = (night(28_800_000.0), night(0.0));
    assert!((left - truly).abs() < 0.02 * truly, "{left:.0} s left, {truly:.0} without the night");
    assert!((took - truly_took).abs() < 0.01 * truly_took, "{took:.0} s, {truly_took:.0} without the night");
}
