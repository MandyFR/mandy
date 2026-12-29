use super::{Preparation, ToDo};
use crate::{Pipelines, Times, step};

fn remembered(name: &str) -> (std::path::PathBuf, Preparation) {
    let dir = std::env::temp_dir().join(format!("leonida-preparation-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(Times::FILE);
    let took = [
        (step::LOOK_OVER, 10.0, 100_000.0),
        (step::OTHERS, 1_600.0, 100_000.0),
        (step::STARTS, 8_000.0, 2_500.0),
        (step::STORE, 10.0, 100_000.0),
        (step::DRIVER_BLOBS, 40.0, 10_000.0),
    ];
    Times::add(&file, &took).unwrap();
    let preparation = Preparation::new(Some(file));
    (dir, preparation)
}

const WHOLE: ToDo = ToDo {
    looked_over: 100_000,
    pipelines: Pipelines { drawn: 0, others: 100_000, at_once: 16, each: 40 },
    stored: 100_000,
    driver_blobs: 10_000,
    driver_blobs_most: Some(120.0),
};

/// The shaders' own time and that of all that comes after them: 10 + (1,600 + 8,000) / 16 + 10 + 40 s.
#[test]
fn one_time_is_said_for_all_that_is_left() {
    let (dir, preparation) = remembered("all");
    assert!(preparation.foresees());
    preparation.then(&WHOLE);
    assert_eq!(preparation.say(0.0, Some(170.0)).round(), 830.0);
    // (The step at hand goes on, none of the later ones has begun.)
    assert_eq!(preparation.say(1.0, Some(169.0)).round(), 829.0);
    // The shaders are done: what comes after them is left, and it is not 0.
    assert_eq!(preparation.say(170.0, Some(0.0)).round(), 660.0);
    // Two steps later only the last one is left.
    preparation.then(&ToDo { driver_blobs: 10_000, ..ToDo::default() });
    let said = preparation.say(171.0, Some(609.0));
    assert!((640.0..660.0).contains(&said), "{said}");
    // The driver's step has a time limit.
    let (other, preparation) = remembered("limit");
    preparation.then(&ToDo { driver_blobs: 90_000, driver_blobs_most: Some(12.0), ..ToDo::default() });
    assert_eq!(preparation.say(201.0, Some(3.0)), 15.0);
    std::fs::remove_dir_all(other).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// Until it is known how much comes later no time is said: the step's own would be too little by far.
#[test]
fn nothing_is_said_until_what_comes_later_is_known() {
    let (dir, preparation) = remembered("waits");
    assert_eq!(preparation.say(5.0, Some(170.0)), 0.0);
    preparation.then(&WHOLE);
    assert_eq!(preparation.say(6.0, Some(169.0)).round(), 829.0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A PC's first preparation remembers nothing. "3, 2, 1 min", nothing and then "8 min" was said: while the shaders are
/// made no time is, and once the pipelines begin it is theirs.
#[test]
fn a_first_preparation_says_no_time_before_its_pipelines_begin() {
    let preparation = Preparation::new(None);
    assert!(!preparation.foresees());
    assert_eq!(preparation.each(step::SHADERS), None);
    assert_eq!(preparation.say(20.0, Some(150.0)), 0.0);
    preparation.then(&WHOLE);
    assert_eq!(preparation.say(170.0, Some(0.0)), 0.0, "nobody timed a pipeline here");
    // The pipelines begin. What comes after them is guessed: 0.1 ms and 3 ms for each.
    preparation.then(&ToDo { looked_over: 0, pipelines: Pipelines::default(), ..WHOLE });
    assert_eq!(preparation.say(180.0, None), 0.0);
    assert_eq!(preparation.say(195.0, Some(700.0)), 740.0);
    assert_eq!(preparation.say(196.0, None), 739.0, "a time that was said does not go away");
    assert!(preparation.say(900.0, Some(0.0)) >= 35.0, "nor is it 0 with steps to come");
    // What it takes is noted for the next one all the same, where there is a place for it.
    preparation.note(&[(step::SHADERS, 173.0, 400_000.0)]);
}

/// What a step took is in the file at once: a preparation that is stopped later has it.
#[test]
fn what_a_step_took_is_kept_when_it_ends() {
    let (dir, preparation) = remembered("notes");
    preparation.note(&[(step::SHADERS, 200.0, 400_000.0)]);
    assert_eq!(Times::read(&dir.join(Times::FILE)).each(step::SHADERS), Some(0.0005));
    // (This one goes on with what it knew when it began.)
    assert_eq!(preparation.each(step::SHADERS), None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// After a preparation of 8 pipelines (2 s of looking them over) an update of the whole list was said to take 7 hours;
/// after that one it is known.
#[test]
fn a_small_preparation_does_not_tell_the_time_of_a_whole_one() {
    let dir = std::env::temp_dir().join(format!("leonida-preparation-small-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(Times::FILE);
    let goes = |made: usize, looks: f64| {
        let of = Pipelines { drawn: 0, others: made, at_once: 16, each: 40 };
        let mut work = crate::WorkLeft::new(of, 0.0, &Times::default());
        for _ in 0..made.div_ceil(40) {
            work.begins(0.0);
        }
        (0..made).for_each(|_| work.made(false, 40.0));
        for _ in 0..made.div_ceil(40) {
            work.ends(5.0, 3_000.0);
        }
        let preparation = Preparation::new(Some(file.clone()));
        preparation.note_list(step::LOOK_OVER, looks, made, 100_000);
        preparation.note(&work.took());
        preparation.note_list(step::STORE, 7.0, 100_000, 100_000);
    };
    let whole = |shaders: f64| {
        let preparation = Preparation::new(Some(file.clone()));
        preparation.then(&WHOLE);
        preparation.say(0.0, Some(shaders))
    };
    goes(8, 2.0);
    assert!(!Preparation::new(Some(file.clone())).foresees(), "8 pipelines foresee nothing");
    assert!(whole(170.0) < 200.0, "{}", whole(170.0));
    goes(100_000, 10.0);
    // 10 + (4,000 + 2,500 starts of 3 s) / 16 + 7 s, and 30 s guessed for the driver's step, which nobody timed.
    let known = whole(170.0);
    assert!((920.0..950.0).contains(&known), "{known}");
    // Two hundred small ones later it is the same.
    (0..200).for_each(|_| goes(8, 2.0));
    assert_eq!(whole(170.0).round(), known.round());
    std::fs::remove_dir_all(dir).unwrap();
}

/// What a shorter list took is all that is counted of a longer one: 5 + 5 + 5 s here, and not twenty times that.
#[test]
fn a_shorter_list_is_not_multiplied() {
    let dir = std::env::temp_dir().join(format!("leonida-preparation-shorter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(Times::FILE);
    let took = [(step::STARTS, 0.001, 1.0), (step::LOOK_OVER, 5.0, 5_000.0), (step::STORE, 5.0, 5_000.0), (step::DRIVER_BLOBS, 5.0, 500.0)];
    Times::add(&file, &took).unwrap();
    let preparation = Preparation::new(Some(file));
    preparation.then(&ToDo { pipelines: Pipelines::default(), ..WHOLE });
    assert_eq!(preparation.say(0.0, Some(1.0)).round(), 16.0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The driver's step is guessed where nobody timed it, and never counted for more than its limit.
#[test]
fn the_drivers_step_counts_before_it_was_ever_timed() {
    let says = |driver_blobs, most| {
        let preparation = Preparation::new(None);
        preparation.then(&ToDo { driver_blobs, driver_blobs_most: most, ..ToDo::default() });
        preparation.say(0.0, Some(10.0))
    };
    assert_eq!([says(10_000, Some(120.0)), says(90_000, Some(120.0)), says(0, Some(120.0))], [40.0, 130.0, 10.0]);
    // It begins at that pace, too. Of the long ones nothing is guessed.
    let preparation = Preparation::new(None);
    assert_eq!([step::DRIVER_BLOBS, step::OTHERS].map(|step| preparation.each(step)), [Some(0.003), None]);
}
