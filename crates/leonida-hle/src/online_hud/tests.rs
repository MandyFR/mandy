use leonida_coop::coop::{HudChat, HudRacer};
use leonida_menu::font::{Dots, FontSource};
use leonida_menu::style;

use super::*;

const OUT: (u32, u32) = (1920, 1080);

fn dots() -> Box<dyn FontSource + Send> {
    Box::new(Dots)
}

/// At 1.6 m over the origin, looking along +Y (the title's north, Z up).
fn camera() -> HudCamera {
    HudCamera {
        pos: [0.0, 0.0, 1.6],
        right: [1.0, 0.0, 0.0],
        fwd: [0.0, 1.0, 0.0],
        up: [0.0, 0.0, 1.0],
        vfov_deg: 50.0,
    }
}

fn player(id: u32, name: &str, head: [f32; 3], health_pct: u8) -> HudPlayer {
    HudPlayer {
        id,
        name: name.to_owned(),
        head: Some(head),
        health_pct,
        dead: health_pct == 0,
        silent_ms: 0,
        rtt_ms: Some(10 * id),
    }
}

fn view(players: Vec<HudPlayer>, at: Instant) -> HudView {
    HudView {
        at,
        host: true,
        own_name: "OreoFR".to_owned(),
        rtt_ms: Some(24),
        camera: Some(camera()),
        players,
        chat: Vec::new(),
        shoot: false,
        race: None,
    }
}

/// A race whose finish is 340 m ahead to the right; `rows`: the name, whether it is this player,
/// the time of who arrived and the way left.
fn race(phase: HudRacePhase, rows: &[(&str, bool, Option<u32>, f32)]) -> Option<HudRace> {
    let row = |r: &(&str, bool, Option<u32>, f32)| HudRacer {
        name: r.0.to_owned(),
        own: r.1,
        done_ms: r.2,
        metres: r.3,
    };
    Some(HudRace {
        phase,
        finish: [90.0, 330.0, 1.6],
        rows: rows.iter().map(row).collect(),
    })
}

fn around() -> Around {
    Around {
        screen: Screen::default(),
        height: OUT.1,
        draft: None,
        key: Some("Y".to_owned()),
        covered: false,
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn a_head_falls_where_the_camera_sees_it() {
    let at = |head| seen(&camera(), head, OUT, 30.0);
    // Straight ahead: the middle.
    let mid = at([0.0, 20.0, 1.6]);
    assert!(mid.in_view && (mid.at.0 - 960.0).abs() < 0.5 && (mid.at.1 - 540.0).abs() < 0.5);
    assert!((mid.metres - 20.0).abs() < 0.01);
    // Half the field of view up is the top edge: tan(25 deg) of the way ahead is 540 lines.
    let up = at([0.0, 20.0, 1.6 + 20.0 * 25f32.to_radians().tan() * 0.5]);
    assert!(up.in_view && (up.at.1 - 270.0).abs() < 0.5, "{up:?}");
    // The same angle to the right is as many columns.
    let right = at([20.0 * 25f32.to_radians().tan() * 0.5, 20.0, 1.6]);
    assert!((right.at.0 - 1230.0).abs() < 0.5, "{right:?}");
}

#[test]
fn a_player_out_of_view_is_marked_at_the_edge_on_their_side() {
    let at = |head| seen(&camera(), head, OUT, 30.0);
    let right = at([50.0, 5.0, 1.6]);
    assert!(!right.in_view && (right.at.0 - 1890.0).abs() < 0.5, "{right:?}");
    assert_eq!(way(right.angle), 0, "to the right");
    let left = at([-50.0, 5.0, 1.6]);
    assert!(!left.in_view && (left.at.0 - 30.0).abs() < 0.5);
    assert_eq!(way(left.angle), WAYS / 2);
    // Right behind: the bottom, never a name in the middle of the screen.
    let behind = at([0.0, -20.0, 1.6]);
    assert!(!behind.in_view && (behind.at.1 - 1050.0).abs() < 0.5, "{behind:?}");
    assert_eq!(way(behind.angle), WAYS / 4, "down");
    assert_eq!(way(f32::NAN), 0);
}

#[test]
fn a_name_gets_smaller_and_fainter_with_the_distance() {
    assert_eq!([3.0, 20.0, 60.0, 200.0].map(level), [0, 1, 2, 3]);
    assert_eq!(solid(5.0), 1.0);
    assert!(solid(100.0) < 1.0 && solid(200.0) < solid(100.0) && solid(5000.0) > 0.3);
    let mut brush = Brush::new(dots, 1.0);
    let now = Instant::now();
    let wide = |brush: &mut Brush, level| {
        let paint = Paint::Name {
            name: "Tweek".to_owned(),
            level,
            health: 80,
        };
        brush.paint(paint, now).unwrap().width
    };
    assert!(wide(&mut brush, 3) < wide(&mut brush, 0));
    let said = [0.4, 85.4, 99.6, 423.0, 994.0, 1449.0, f32::NAN].map(distance);
    assert_eq!(said, ["0 m", "85 m", "100 m", "420 m", "990 m", "1.4 km", "0 m"]);
}

#[test]
fn a_long_text_is_cut_to_its_width_and_none_is_read() {
    let mut brush = Brush::new(dots, 1.0);
    let now = Instant::now();
    let mut width = |what| brush.paint(what, now).unwrap().width as f32;
    let long = "W".repeat(300);
    for level in 0..4 {
        let most = size::NAME[level] * (size::NAME_W + 1.2);
        let name = Paint::Name {
            name: long.clone(),
            level,
            health: 100,
        };
        assert!(width(name) <= most, "{level}");
    }
    for said in [
        Said::Chat {
            from: long.clone(),
            text: long.clone(),
        },
        Said::Note(long.clone()),
        Said::Came(long.clone()),
    ] {
        assert!(width(Paint::Message(said.clone())) <= size::MESSAGE_W + 1.0, "{said:?}");
    }
    let card = Paint::Card {
        title: long.clone(),
        ping: "24 ms".to_owned(),
        names: vec![(long.clone(), "250 ms".to_owned()); 3],
        foot: long.clone(),
    };
    assert_eq!(width(card), size::CARD_W);
    assert_eq!(width(Paint::Draft(long.clone())), size::MESSAGE_W);
    // The line being typed shows its end.
    let atlas = Dots.atlas(leonida_menu::font::Face::Body, 10);
    let room = atlas.measure("bcdé") as f32;
    assert_eq!(brush::tail(&atlas, "abcdé", room), "bcdé");
    assert_eq!(brush::tail(&atlas, "", room), "");
    // A name with a place for another text in it stays as it is.
    let came = |name: &str| Paint::Message(Said::Came(name.to_owned()));
    let plain = style::fit(&atlas, "{0}{1}", 1000.0);
    assert_eq!(plain, "{0}{1}");
    assert!(width(came("{0}{1}")) > width(came("")));
}

#[test]
fn who_comes_and_goes_is_said_and_shows_the_card() {
    let start = Instant::now();
    let tweek = || player(1, "Tweek", [0.0, 5.0, 1.0], 100);
    let mooneyes = || player(2, "Mooneyes", [0.0, 5.0, 1.0], 100);
    let said = |story: &Story| story.messages.iter().map(|m| m.0.clone()).collect::<Vec<_>>();
    // A host: everybody who appears came.
    let mut story = Story::new(0);
    story.look(&view(Vec::new(), start), start);
    assert_eq!(story.card_until, Some(start + CARD_FOR));
    assert!(story.messages.is_empty());
    let then = start + Duration::from_secs(20);
    story.look(&view(vec![tweek()], then), then);
    assert_eq!(said(&story), [Said::Came("Tweek".to_owned())]);
    assert_eq!(story.card_until, Some(then + CARD_FOR));
    story.look(&view(vec![tweek()], then), then + ms(100));
    assert_eq!(said(&story).len(), 1, "said once");
    assert_eq!(story.card_until, Some(then + CARD_FOR), "and the card shown once");
    let later = then + Duration::from_secs(4);
    story.look(&view(Vec::new(), later), later);
    assert_eq!(said(&story).last(), Some(&Said::Went("Tweek".to_owned())));
    assert_eq!(story.card_until, Some(later + CARD_FOR));

    // A guest: those there when it came did not just come; one who comes later did.
    let guest = |players, at| HudView {
        host: false,
        ..view(players, at)
    };
    let mut story = Story::new(0);
    story.look(&guest(Vec::new(), start), start);
    story.look(&guest(vec![tweek()], start), start + ms(900));
    assert!(story.messages.is_empty());
    assert_eq!(story.card_until, Some(start + ms(900) + CARD_FOR));
    let later = start + Duration::from_secs(30);
    story.look(&guest(vec![tweek(), mooneyes()], later), later);
    assert_eq!(said(&story), [Said::Came("Mooneyes".to_owned())]);
}

#[test]
fn a_message_stays_six_seconds_and_five_at_most() {
    let start = Instant::now();
    let mut story = Story::new(7);
    let line = |number, text: &str| HudChat {
        number,
        sender: "[PC] Tweek".to_owned(),
        text: text.to_owned(),
    };
    let chat = |chat| HudView {
        chat,
        ..view(Vec::new(), start)
    };
    // The lines of a session before (up to 7) are not shown, the others once.
    let lines = vec![line(6, "old"), line(7, "old"), line(8, "on\n  arrive")];
    story.look(&chat(lines.clone()), start);
    story.look(&chat(lines.clone()), start + ms(100));
    let hello = Said::Chat {
        from: "Tweek".to_owned(),
        text: "on arrive".to_owned(),
    };
    assert_eq!(story.messages, [(hello, start)]);
    story.look(&chat(lines), start + MESSAGE_FOR - ms(1));
    assert_eq!(story.messages.len(), 1);
    story.forget(start + MESSAGE_FOR);
    assert!(story.messages.is_empty());
    let many = (9..20).map(|n| line(n, &n.to_string())).collect();
    story.look(&chat(many), start);
    assert_eq!(story.messages.len(), MOST_MESSAGES);
    let last = story.messages.back().unwrap();
    assert!(matches!(&last.0, Said::Chat { text, .. } if text == "19"), "the newest stay");
    // It fades over its last moments.
    let until = start + MESSAGE_FOR;
    assert_eq!(fading(until, start), 1.0);
    let half = fading(until, until - FADE / 2);
    assert!((half - 0.5).abs() < 0.01, "{half}");
    assert_eq!(fading(until, until + ms(5)), 0.0);
}

/// Without a session there is no thread, no picture and nothing for a present to look at.
#[test]
fn nothing_is_there_without_a_session() {
    assert!(!*lock(&RUNS));
    assert!(lock(&SCENE).is_none() && coop::hud_view().is_none());
    assert!(present(1920, 1080).is_empty());
    tell("lost".to_owned());
    assert!(lock(&NOTES).is_empty());
    let now = Instant::now();
    let mut brush = Brush::new(dots, 1.0);
    let empty = scene(&mut brush, &Story::new(0), None, &around(), now);
    assert!(place(&empty, None, Over::default(), OUT, now).is_empty());
}

#[test]
fn the_switches_leave_out_what_they_say() {
    let now = Instant::now();
    let mut brush = Brush::new(dots, 1.0);
    let v = view(vec![player(1, "Tweek", [0.0, 20.0, 1.6], 90)], now);
    let mut story = Story::new(0);
    story.look(&v, now);
    story.say(Said::Note("ours".to_owned()), now);
    let mut shown = |names, card, messages| {
        let screen = Screen {
            names,
            card,
            messages,
        };
        let around = Around {
            screen,
            ..around()
        };
        let s = scene(&mut brush, &story, Some(&v), &around, now);
        (s.tags.len(), s.card.is_some(), s.messages.len())
    };
    assert_eq!(shown(true, true, true), (1, true, 2));
    assert_eq!(shown(false, true, true), (0, true, 2));
    assert_eq!(shown(true, false, true), (1, false, 2));
    // What Mandy itself says stays.
    assert_eq!(shown(true, true, false), (1, true, 1));
}

/// A name that falls on the player card goes under it, whole on the picture.
#[test]
fn a_name_makes_way_for_the_card() {
    let taken = [(1500, 28, 200, 180)];
    let b = clear_of(&taken, (1550, 60, 80, 20), false);
    assert_eq!(b, (1550, 210, 80, 20));
    assert_eq!(clear_of(&taken, (100, 60, 80, 20), false), (100, 60, 80, 20));
}

#[test]
fn names_are_placed_over_the_heads_and_not_over_a_menu_or_an_old_picture() {
    let now = Instant::now();
    let mut brush = Brush::new(dots, 1.0);
    let v = view(
        vec![
            player(1, "Tweek", [0.0, 20.0, 1.6], 90),
            player(2, "Dada", [0.05, 21.0, 1.6], 90),
            player(3, "Mooneyes", [80.0, -5.0, 1.6], 90),
        ],
        now,
    );
    let mut story = Story::new(0);
    story.look(&v, now);
    story.messages.clear();
    let mut s = scene(&mut brush, &story, Some(&v), &around(), now);
    let at = |s: &Scene, over, now| place(s, Some(&v), over, OUT, now);
    let all = at(&s, Over::default(), now);
    // Two names, a mark with its arrow, the card.
    assert_eq!(all.len(), 5);
    let near = &all[0];
    assert!(Arc::ptr_eq(&near.picture, &s.tags[0].name));
    let middle = near.at.0 + near.picture.width as i32 / 2;
    assert!((middle - 960).abs() <= 1 && near.at.1 + near.picture.height as i32 <= 540);
    // Side by side on the screen: the farther one above the nearer.
    assert!(all[1].at.1 + all[1].picture.height as i32 <= near.at.1);
    assert!(Arc::ptr_eq(&all[2].picture, &s.tags[2].mark) && all[2].at.0 > 1600);
    for p in &all {
        assert!(p.at.0 >= 0 && p.at.0 + p.picture.width as i32 <= 1920, "whole on the screen");
        assert!(p.at.1 >= 0 && p.at.1 + p.picture.height as i32 <= 1080);
    }
    // The card alone beside F1, and not under a menu too wide for it, nor under the trainer's.
    let menu = |wide| Over {
        menu: Some(wide),
        trainer: false,
    };
    assert_eq!(at(&s, menu(1150.0), now).len(), 1);
    assert!(at(&s, menu(1700.0), now).is_empty());
    let trainer = Over {
        menu: None,
        trainer: true,
    };
    assert_eq!(at(&s, trainer, now).len(), 4);
    // After eight seconds it goes, and stays beside F1.
    let v2 = HudView {
        at: now + CARD_FOR,
        ..v.clone()
    };
    let later = |over| place(&s, Some(&v2), over, OUT, now + CARD_FOR);
    assert_eq!(later(Over::default()).len(), 4);
    assert_eq!(later(menu(1150.0)).len(), 1);
    // The title loads (its last update is old), or shows its own menu: no names.
    assert_eq!(at(&s, Over::default(), now + FRESH).len(), 1);
    s.covered = true;
    assert_eq!(at(&s, Over::default(), now).len(), 1);
    s.covered = false;
    // One who says nothing any more: their name fades, and is gone long before they leave the session.
    let silent = |ms: u32| {
        let mut v = v.clone();
        v.players[0].silent_ms = ms;
        place(&s, Some(&v), Over::default(), OUT, now)
    };
    let whole = all[0].opacity;
    let left = [0, 1_900, 2_750, 3_600].map(|ms| {
        let names = silent(ms);
        names.iter().find(|p| Arc::ptr_eq(&p.picture, &s.tags[0].name)).map_or(0.0, |p| p.opacity)
    });
    assert_eq!((left[0], left[1], left[3]), (whole, whole, 0.0));
    assert!(left[2] > 0.3 * whole && left[2] < 0.7 * whole, "{left:?}");
    assert_eq!(silent(3_600).len(), 4, "the others stay");
    // Painted for another size: nothing, until it is painted again.
    assert!(place(&s, Some(&v), Over::default(), (2560, 1440), now).is_empty());
}

#[test]
fn the_card_counts_the_players_past_its_rows() {
    let now = Instant::now();
    let many = |n: u32| (1..=n).map(|i| player(i, &format!("P{i}"), [0.0; 3], 100)).collect();
    let Paint::Card { title, names, .. } = card_of(&view(many(11), now), None) else {
        panic!("a card")
    };
    assert_eq!(title, format("online.status.players", &[&12]));
    assert_eq!(names.len(), MOST_NAMES);
    assert_eq!(names.last(), Some(&(format("online.hud.more", &[&5]), String::new())));
}

/// At a host's each friend has how far they are on their own line; with more friends than lines the farthest is named. A single
/// friend, and a guest's own way to the host, stand above.
#[test]
fn the_card_says_how_far_each_friend_is() {
    let now = Instant::now();
    let friends = |n: u32| -> Vec<HudPlayer> { (1..=n).map(|i| player(i, &format!("P{i}"), [0.0; 3], 100)).collect() };
    let card = |v: &HudView| match card_of(v, None) {
        Paint::Card { names, ping, .. } => (names.iter().map(|n| n.1.clone()).collect::<Vec<_>>(), ping),
        _ => panic!("a card"),
    };
    let mut some = friends(3);
    some[1].rtt_ms = None;
    let (each, above) = card(&view(some, now));
    assert_eq!((each.join("|"), above), ("|10 ms|?|30 ms".to_owned(), String::new()));
    let (each, above) = card(&view(friends(11), now));
    assert_eq!((each.len(), each[6].as_str(), each[7].as_str(), above.as_str()), (MOST_NAMES, "60 ms", "", "P11 110 ms"));
    let (each, above) = card(&view(friends(1), now));
    assert_eq!((each.join(""), above), (String::new(), "24 ms".to_owned()));
    let guests = HudView { host: false, ..view(friends(2), now) };
    assert_eq!(card(&guests), (vec![String::new(); 3], "24 ms".to_owned()));
}

#[test]
fn a_race_counts_down_ranks_and_marks_its_finish() {
    let now = Instant::now();
    let said = |phase| big_of(&race(phase, &[]).unwrap());
    let left = |left_ms| said(HudRacePhase::Countdown { left_ms });
    let count = [3000, 2001, 2000, 900, 0].map(|ms| left(ms).unwrap());
    assert_eq!(count, ["3", "3", "2", "1", "1"]);
    let go = Some(t("online.hud.race.go").to_owned());
    assert_eq!(said(HudRacePhase::Live { ms: 100 }), go);
    assert!(said(HudRacePhase::Live { ms: GO_FOR_MS }).is_none() && said(HudRacePhase::Over).is_none());

    let on = [("Tweek", false, Some(61_240), 3.0), ("OreoFR", true, None, 338.0)];
    let Some(Paint::Board { title, clock, rows }) =
        board_of(&race(HudRacePhase::Live { ms: 65_900 }, &on).unwrap())
    else {
        panic!("a board")
    };
    assert_eq!((title.as_str(), clock.as_str()), (t("online.hud.race"), "1:05"));
    let shown: Vec<_> = rows.iter().map(|r| (r.place.as_str(), r.right.as_str(), r.own)).collect();
    assert_eq!(shown, [("1", "1:01.2", false), ("2", "340 m", true)]);
    let Some(Paint::Board { title, .. }) = board_of(&race(HudRacePhase::Over, &on).unwrap()) else {
        panic!("a board")
    };
    assert_eq!(title, format("online.hud.race.won", &[&"Tweek"]));
    assert!(board_of(&race(HudRacePhase::Countdown { left_ms: 1 }, &[]).unwrap()).is_none());

    // On the screen: the mark on the finish and the board, whatever is turned off.
    let mut brush = Brush::new(dots, 1.0);
    let off = Around {
        screen: Screen { names: false, card: false, messages: false },
        ..around()
    };
    let mut there = |phase, rows: &[_]| {
        let v = HudView { race: race(phase, rows), ..view(Vec::new(), now) };
        let s = scene(&mut brush, &Story::new(0), Some(&v), &off, now);
        place(&s, Some(&v), Over::default(), OUT, now)
    };
    let live = there(HudRacePhase::Live { ms: 9_000 }, &on);
    assert_eq!(live.len(), 2, "the mark, in view, and the board");
    assert!(live[0].at.0 > 960 && live[1].at.1 == 28);
    assert_eq!(there(HudRacePhase::Countdown { left_ms: 2_500 }, &[]).len(), 2, "the mark and 3");
    // Arrived: no mark any more. Over: the board alone.
    let arrived = [("OreoFR", true, Some(58_000), 2.0)];
    assert_eq!(there(HudRacePhase::Live { ms: 60_000 }, &arrived).len(), 1);
    assert_eq!(there(HudRacePhase::Over, &on).len(), 1);
}

#[test]
fn the_players_are_told_when_the_shooting_is_on() {
    let now = Instant::now();
    let mut story = Story::new(0);
    let look = |story: &mut Story, shoot| {
        story.look(&HudView { shoot, ..view(Vec::new(), now) }, now);
        story.messages.iter().map(|m| m.0.clone()).collect::<Vec<_>>()
    };
    let note = |key: &str| Said::Note(t(key).to_owned());
    assert!(look(&mut story, false).is_empty(), "off is how it begins");
    assert_eq!(look(&mut story, true), [note("online.hud.shoot.on")]);
    assert_eq!(look(&mut story, true).len(), 1, "said once");
    assert_eq!(look(&mut story, false).last(), Some(&note("online.hud.shoot.off")));
}

/// A picture behind the previews: sky, ground and a few boxes, no game picture.
fn backdrop(w: u32, h: u32) -> Vec<[u8; 3]> {
    let (fw, fh) = (w as f32, h as f32);
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 / fw, (i / w) as f32 / fh);
            let tower = [(0.08, 0.20, 0.22), (0.24, 0.33, 0.34), (0.62, 0.74, 0.15), (0.80, 0.90, 0.30)]
                .iter()
                .any(|&(a, b, top)| x > a && x < b && y > top && y < 0.52);
            if tower {
                let lit = (x * 160.0) as u32 % 3 == 0 && (y * 90.0) as u32 % 3 == 0;
                if lit { [214, 186, 140] } else { [92, 84, 96] }
            } else if y < 0.5 {
                [(150.0 + 90.0 * y) as u8, (170.0 + 40.0 * y) as u8, (214.0 - 40.0 * y) as u8]
            } else {
                let far = 1.0 - (y - 0.5) * 2.0;
                [(72.0 + 60.0 * far) as u8, (74.0 + 58.0 * far) as u8, (70.0 + 50.0 * far) as u8]
            }
        })
        .collect()
}

/// Writes what a session shows over the game as PNGs into the folder `LEONIDA_F1_SHOTS` names,
/// with sample players, one of them out of view:
/// `cargo test -p leonida-hle --lib ohud_previews -- --ignored`.
#[test]
#[ignore = "writes PNG previews: set LEONIDA_F1_SHOTS to a folder"]
fn ohud_previews() {
    let Some(dir) = std::env::var_os("LEONIDA_F1_SHOTS").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("the folder");
    let now = Instant::now();
    let players = vec![
        player(1, "Tweek", [-1.7, 7.0, 1.75], 100),
        player(2, "Enlighted", [9.5, 30.0, 1.9], 22),
        player(3, "Mooneyes", [-60.0, 55.0, 4.0], 70),
        player(4, "Дада", [22.0, 330.0, 8.0], 70),
    ];
    let three = players[..3].to_vec();
    let tag = std::env::var("LEONIDA_F1_SHOTS_TAG").unwrap_or_else(|_| "ohud".to_owned());
    let running = std::cell::RefCell::new(None);
    let draw = |file: &str, lang: &str, out: (u32, u32), players: Vec<HudPlayer>, draft: Option<&str>| {
        leonida_core::i18n::set_language(Some(lang));
        let v = HudView { race: running.borrow().clone(), ..view(players, now) };
        let mut story = Story::new(0);
        story.look(&view(Vec::new(), now), now);
        story.say(Said::Went("Dada".to_owned()), now);
        story.say(Said::Came("Tweek".to_owned()), now);
        story.say(
            Said::Chat {
                from: "Tweek".to_owned(),
                text: "on se retrouve au port ? je prends la voiture rouge et je passe te chercher devant la \
                       banque"
                    .to_owned(),
            },
            now,
        );
        story.say(
            Said::Chat {
                from: "OreoFR".to_owned(),
                text: "ok j'arrive".to_owned(),
            },
            now,
        );
        let mut brush = Brush::new(settings::font_source, scale(out.1));
        let around = Around {
            height: out.1,
            draft: draft.map(str::to_owned),
            ..around()
        };
        let s = scene(&mut brush, &story, Some(&v), &around, now);
        let mut rgb = backdrop(out.0, out.1);
        for p in place(&s, Some(&v), Over::default(), out, now) {
            for (i, px) in p.picture.pixels.iter().enumerate() {
                let i = i as i32;
                let (x, y) = (
                    p.at.0 + i % p.picture.width as i32,
                    p.at.1 + i / p.picture.width as i32,
                );
                if !(0..out.0 as i32).contains(&x) || !(0..out.1 as i32).contains(&y) {
                    continue;
                }
                let under = &mut rgb[(y * out.0 as i32 + x) as usize];
                let a = f32::from(px[3]) / 255.0 * p.opacity;
                for c in 0..3 {
                    under[c] = (f32::from(px[c]) * a + f32::from(under[c]) * (1.0 - a)) as u8;
                }
            }
        }
        let bytes: Vec<u8> = rgb.into_iter().flatten().collect();
        let png = leonida_menu::png::encode(out.0, out.1, 3, (out.0 * 3) as usize, &bytes);
        std::fs::write(dir.join(format!("{tag}-{file}.png")), png).expect("the preview is written");
    };
    draw("1080p", "fr", OUT, three.clone(), None);
    draw("1440p", "fr", (2560, 1440), three.clone(), Some("j'arrive dans deux min"));
    draw("typing", "fr", OUT, players[..1].to_vec(), Some(""));
    draw("ru", "ru", OUT, players.clone(), None);
    draw("en-720p", "en", (1280, 720), players, Some("on my way"));
    // A race: the countdown, on the way, and its end.
    *running.borrow_mut() = race(HudRacePhase::Countdown { left_ms: 2_600 }, &[]);
    draw("race-3", "fr", OUT, three.clone(), None);
    let live = [("Tweek", false, None, 212.0), ("OreoFR", true, None, 341.0), ("Mooneyes", false, None, 655.0)];
    *running.borrow_mut() = race(HudRacePhase::Live { ms: 400 }, &live);
    draw("race-go", "fr", OUT, three.clone(), None);
    *running.borrow_mut() = race(HudRacePhase::Live { ms: 42_000 }, &live);
    draw("race-live", "fr", OUT, three.clone(), None);
    let end = [("OreoFR", true, Some(63_400), 4.0), ("Tweek", false, Some(65_120), 9.0), ("Mooneyes", false, None, 120.0)];
    *running.borrow_mut() = race(HudRacePhase::Over, &end);
    draw("race-end", "fr", OUT, three.clone(), None);
    draw("race-end-ru", "ru", OUT, three, None);
}
