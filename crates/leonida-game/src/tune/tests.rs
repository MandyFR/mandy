use super::*;

/// A made-up PC: what a frame costs its card and its processor with the player's settings, and what of that goes with
/// each lever. The slower of the two is the frame.
struct Pc {
    card: f64,
    cpu: f64,
    /// Shares of the card's work that go with the pixels, the light and the shadows; of the processor's with the objects.
    pixels: f64,
    light: f64,
    shadows: f64,
    objects: f64,
    cap: Option<f64>,
    memory: f64,
    /// A setup that differs from the player's in this option is not taken.
    refuses: Option<&'static str>,
    /// How the scene costs more or less as time goes by.
    drift: fn(f64) -> f64,
    /// Every so many frames one takes this many times as long, with a setup that is not the player's.
    hitches: Option<(u64, f64)>,
}

const PC: Pc = Pc { card: 22.0, cpu: 12.0, pixels: 0.6, light: 0.15, shadows: 0.1, objects: 0.5, cap: None, memory: 0.6, refuses: None, drift: |_| 1.0, hitches: None };

fn levers() -> Vec<Lever> {
    let own = [("upscaler_mode", Some("quality"), 2.0 / 3.0), ("object_detail_distance", None, 1.0), ("global_illumination_quality", None, 2.0), ("directional_shadow_quality", None, 2.0)];
    own.into_iter().filter_map(|(key, wanted, runs)| Lever::of(key, wanted, runs)).collect()
}

impl Pc {
    fn frame(&self, levers: &[Lever], setup: &Setup, now: f64) -> f64 {
        let part = |key: &str| {
            let of = levers.iter().position(|l| l.key == key);
            of.map_or(1.0, |i| levers[i].rungs[setup[i]].work / levers[i].rungs[levers[i].own].work)
        };
        let with = |share: f64, key: &str| share * (part(key) - 1.0);
        let card = self.card * (1.0 + with(self.pixels, "upscaler_mode") + with(self.light, "global_illumination_quality") + with(self.shadows, "directional_shadow_quality"));
        let cpu = self.cpu * (1.0 + with(self.objects, "object_detail_distance"));
        let ms = card.max(cpu) * (self.drift)(now);
        self.cap.map_or(ms, |cap| ms.max(1000.0 / cap))
    }

    /// A whole run, and every setup put in force.
    fn run(&self) -> (Result<Verdict, Stop>, Vec<Vec<(&'static str, &'static str)>>, f64) {
        self.run_with(|_, _| {})
    }

    fn run_with(&self, change: impl Fn(f64, &mut Seen)) -> (Result<Verdict, Stop>, Vec<Vec<(&'static str, &'static str)>>, f64) {
        let levers = levers();
        let mut tuner = Tuner::new(Ask { levers: levers.clone(), cap: self.cap });
        let (mut now, mut put, mut taken_at, mut left, mut shown) = (0.0, Vec::new(), 0.0, 0.0, 0u64);
        loop {
            now += 0.1;
            let setup = tuner.now.clone();
            let ms = self.frame(&levers, &setup, now);
            left += 100.0;
            let mut frames = Vec::new();
            while left >= ms && now >= taken_at {
                shown += 1;
                let long = self.hitches.filter(|(every, _)| shown % every == 0 && setup != tuner.ask.own());
                // (A little noise, the same in every run.)
                frames.push((ms * long.map_or(1.0, |h| h.1) * (1.0 + 0.01 * ((shown % 7) as f64 - 3.0) / 3.0)) as f32);
                left -= ms;
            }
            left = left.min(ms);
            let refused = self.refuses.is_some_and(|key| put.last().is_some_and(|p: &Vec<(&str, &str)>| p.iter().any(|(k, _)| *k == key)));
            let draws = 5000 * frames.len() as u64;
            let memory = Some(((self.memory * 1000.0) as u64, 1000));
            let mut seen = Seen { now, frames: &frames, draws, place: Place::World, front: true, changing: now < taken_at || refused, refused, making: false, memory };
            change(now, &mut seen);
            match tuner.look(&seen) {
                Do::Nothing => {}
                Do::Put(values) => {
                    put.push(values);
                    taken_at = now + 1.5;
                }
                Do::Done(end) => return (end, put, now),
            }
            assert!(now < 400.0, "it ends");
        }
    }
}

fn picked(v: &Verdict) -> Vec<(&'static str, &'static str)> {
    values(&levers(), &v.pick)
}

#[test]
fn a_ladder_has_the_players_own_and_ray_tracing_is_none() {
    let mode = Lever::of("upscaler_mode", Some("quality"), 2.0 / 3.0).unwrap();
    assert_eq!(mode.rungs.iter().map(|r| r.value).collect::<Vec<_>>(), ["native", "ultra quality", "quality", "balanced", "performance"]);
    assert_eq!((mode.own, mode.chosen), (2, true));
    // The lowest of all is the player's to choose, never proposed; from it there is only up.
    let last = Lever::of("upscaler_mode", Some("ultra performance"), 1.0 / 3.0).unwrap();
    assert_eq!((last.own, last.rungs.len()), (5, 6));
    let far = Lever::of("object_detail_distance", None, 0.8).unwrap();
    assert_eq!(far.rungs.iter().map(|r| r.value).collect::<Vec<_>>(), ["1", "default", "0.75", "0.5"]);
    // The light of the rays is not put at its least, and no more of it is tried.
    let light = Lever::of("global_illumination_quality", None, 2.0).unwrap();
    assert_eq!(light.rungs.iter().map(|r| r.value).collect::<Vec<_>>(), ["default", "medium"]);
    assert_eq!(Lever::of("global_illumination_quality", None, 1.0), None);
    assert!(keys().all(|k| !k.contains("ray") && !k.contains("frame_generation")));
    for ladder in LADDERS {
        let def = SETTINGS.iter().find(|s| s.key == ladder.key).unwrap();
        for (value, _) in ladder.steps {
            assert!(def.choices.iter().any(|c| (c.value - value).abs() < 0.005), "{} {value}", ladder.key);
        }
    }
}

#[test]
fn a_slow_card_gets_the_best_picture_that_reaches_the_target_measured_twice() {
    let (end, put, took) = PC.run();
    let v = end.unwrap();
    assert_eq!((v.outcome, v.limit), (Outcome::Faster, Limit::Card), "{v:?}");
    let (before, after) = (v.before.unwrap(), v.after.unwrap());
    assert!((before.fps - 1000.0 / PC.card).abs() < 1.0 && after.fps > 60.0 && !v.short, "{v:?}");
    // The objects cost the processor, which waits: they stay.
    assert!(picked(&v).iter().all(|(key, _)| *key != "object_detail_distance"), "{:?}", picked(&v));
    assert!(put.iter().filter(|p| **p == picked(&v)).count() >= 2, "{put:?}");
    assert_eq!(put.last(), Some(&Vec::new()), "the player's own settings are in force at the end");
    assert!(took < 60.0 * f64::from(length(&levers())), "{took}");
}

#[test]
fn a_slow_processor_gets_nearer_objects_and_keeps_its_picture() {
    let v = Pc { card: 9.0, cpu: 22.0, ..PC }.run().0.unwrap();
    assert_eq!((v.outcome, v.limit), (Outcome::Faster, Limit::Processor), "{v:?}");
    assert!(picked(&v).iter().all(|(key, _)| *key == "object_detail_distance"));
}

#[test]
fn nothing_is_given_for_nothing() {
    // The processor, with nothing here that helps it.
    let v = Pc { card: 9.0, cpu: 30.0, objects: 0.0, ..PC }.run().0.unwrap();
    assert_eq!((v.outcome, v.limit, picked(&v).len()), (Outcome::NothingHelps, Limit::Neither, 0));
    assert!(v.short);
}

#[test]
fn room_that_is_left_goes_into_the_picture_and_no_further() {
    let (end, put, _) = Pc { card: 11.0, cpu: 8.0, ..PC }.run();
    let v = end.unwrap();
    assert_eq!((v.outcome, picked(&v)), (Outcome::Finer, vec![("upscaler_mode", "ultra quality")]), "{v:?}");
    assert!(put.contains(&vec![("upscaler_mode", "native")]), "the next was tried, and is too slow: {put:?}");
    // With the card's memory full nothing more is tried, nor where the target is only just held.
    for pc in [Pc { card: 11.0, cpu: 8.0, memory: 0.95, ..PC }, Pc { card: 16.5, cpu: 8.0, ..PC }] {
        let (end, put, _) = pc.run();
        assert_eq!((end.unwrap().outcome, put.len()), (Outcome::Already, 0));
    }
}

#[test]
fn a_frame_limit_of_the_players_is_the_target() {
    let v = Pc { card: 28.0, cap: Some(30.0), ..PC }.run().0.unwrap();
    assert!(matches!(v.outcome, Outcome::Already | Outcome::Finer), "{v:?}");
    assert!(v.before.unwrap().fps < 31.0);
}

#[test]
fn a_scene_that_slowly_changes_cancels_out_and_one_that_jumps_gives_no_answer() {
    let slowly = Pc { drift: |now| 1.0 + 0.0008 * now, ..PC }.run().0.unwrap();
    assert_eq!((slowly.outcome, slowly.limit), (Outcome::Faster, Limit::Card), "{slowly:?}");
    // One jump: the run begins anew, and is right.
    let once = Pc { drift: |now| if now < 40.0 { 1.0 } else { 1.3 }, ..PC }.run().0.unwrap();
    assert_eq!(once.outcome, Outcome::Faster, "{once:?}");
    assert!((once.before.unwrap().fps - 1000.0 / PC.card / 1.3).abs() < 1.0);
    let always = Pc { drift: |now| 1.0 + 0.4 * f64::from((now / 25.0) as u32 % 2), ..PC }.run().0.unwrap();
    assert!(matches!(always.outcome, Outcome::DontKnow(_)), "{always:?}");
    assert!(picked(&always).is_empty());
}

#[test]
fn more_frames_that_come_less_evenly_are_not_proposed() {
    let v = Pc { hitches: Some((50, 5.0)), ..PC }.run().0.unwrap();
    assert_eq!((v.outcome, picked(&v).len()), (Outcome::Uneven, 0), "{v:?}");
}

#[test]
fn what_the_game_does_not_take_is_left_out() {
    let v = Pc { refuses: Some("upscaler_mode"), ..PC }.run().0.unwrap();
    assert!(picked(&v).iter().all(|(key, _)| *key != "upscaler_mode"), "{v:?}");
    assert_eq!(v.limit, Limit::Unknown);
}

#[test]
fn shaders_in_the_making_are_waited_for_and_never_counted() {
    let (end, ..) = PC.run_with(|now, seen| seen.making = (20.0..32.0).contains(&now));
    assert_eq!(end.unwrap().outcome, Outcome::Faster);
    let (end, ..) = PC.run_with(|_, seen| seen.making = true);
    assert_eq!(end.unwrap().outcome, Outcome::DontKnow(Unsure::ShadersMade));
}

#[test]
fn a_run_stops_by_itself_when_the_player_is_elsewhere() {
    type Change = fn(f64, &mut Seen);
    let cases: [(Change, Stop); 3] = [
        (|now, seen| if now > 30.0 { seen.place = Place::Elsewhere }, Stop::Elsewhere),
        (|now, seen| seen.front = now < 30.0, Stop::Focus),
        (|now, seen| if now > 50.0 { seen.frames = &[] }, Stop::Stuck),
    ];
    for (change, why) in cases {
        assert_eq!(PC.run_with(change).0, Err(why));
    }
    // The menu it was begun from is still there for a moment.
    assert!(PC.run_with(|now, seen| if now < 0.5 { seen.place = Place::Elsewhere }).0.is_ok());
}

#[test]
fn the_answer_says_what_was_measured_and_what_the_player_chose() {
    let v = PC.run().0;
    let answer = said(&levers(), &v, true);
    assert_eq!(answer.changes.len(), picked(v.as_ref().unwrap()).len());
    let mode = answer.changes.iter().find(|c| c.key == "upscaler_mode").unwrap();
    assert!(mode.why.contains(text("tune.why.chosen")), "{mode:?}");
    assert!(!answer.lines.iter().any(|l| l == text("tune.generate")), "the target is reached");
    let slow = Pc { card: 80.0, ..PC }.run().0;
    assert!(said(&levers(), &slow, true).lines.iter().any(|l| l == text("tune.generate")));
    assert!(!said(&levers(), &slow, false).lines.iter().any(|l| l == text("tune.generate")));
    let stopped = said(&levers(), &Err(Stop::Focus), true);
    assert!(stopped.changes.is_empty() && stopped.lines.len() == 2);
}

/// Every key of here has its own words in every language, and the two lines on the screen fit beside a 4:3 picture.
#[test]
fn every_word_is_there_in_every_language() {
    let source = include_str!("../tune.rs");
    let keys: std::collections::BTreeSet<&str> = source.split('"').filter(|s| s.starts_with("tune.") && !s.contains(' ')).collect();
    assert!(keys.len() > 25, "{keys:?}");
    for (tag, _) in leonida_core::i18n::languages() {
        for key in &keys {
            let said = leonida_core::i18n::text_of(tag, key).unwrap_or_else(|| panic!("{tag}: {key}"));
            assert!(tag == "en" || Some(said) != leonida_core::i18n::text_of("en", key), "{tag}: {key} is English");
            assert!(!key.starts_with("tune.card.") || leonida_core::i18n::display_width(said) <= 92, "{tag}: {said}");
        }
    }
}

#[test]
fn the_way_back_is_read_as_it_was_written() {
    let before = [("settings.ini", "upscaler_mode", "quality"), ("menu_style.ini", "console", "series-x"), ("settings.ini", "resolution", "default")];
    assert_eq!(undo_of(&undo_text(before)), before);
    assert_eq!(undo_of("nonsense; a/b"), []);
}

/// The player steps before every measure and never in one, and is never still for the half minute the idle camera waits.
#[test]
fn a_step_there_and_back_keeps_the_idle_camera_away() {
    let mut tuner = Tuner::new(Ask { levers: levers(), cap: None });
    let (mut now, mut last, mut pushes) = (0.0, 5.0, Vec::new());
    loop {
        now += 0.05;
        // (Never level: the longest wait there is.)
        let ms = if (now * 4.0) as u32 % 2 == 0 { 10.0 } else { 30.0 + now as f32 };
        let seen = Seen { now, frames: &[ms, ms], draws: 10_000, place: Place::World, front: true, changing: false, refused: false, making: false, memory: None };
        if let Do::Done(_) = tuner.look(&seen) {
            break;
        }
        let push = tuner.stick(now);
        if push != 0.0 {
            assert_ne!(tuner.phase, Phase::Recording);
            last = now;
        }
        pushes.push(push);
        assert!(now - last < 28.0, "still since {last}, at {now}");
    }
    let sum: f32 = pushes.iter().sum();
    assert!(sum.abs() < 0.5 && pushes.iter().any(|p| *p > 0.0) && pushes.iter().any(|p| *p < 0.0), "{sum}");
}
