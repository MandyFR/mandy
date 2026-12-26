// How another player's character keeps up with them on foot, included into `hook.rs`. See docs/credits.md.
//
// The character walks by the title's own task, to a point ahead of its player. It was sent 1.2 to 5 m ahead, which the title
// slows down for, was hurried only once it was 1.5 m behind, and learnt of a turn 160 ms after 26 degrees of it. Now
// the point is far enough for it never to slow down, its pace follows how far behind or ahead of its player it is at
// every update, and a turn is known at 12 degrees. The title walks at any pace between a walk (1), a run (2) and a sprint (3).

/// How far ahead of its player the character is sent, for how fast they go: a second and a half of their way.
fn sent_ahead_m(speed: f32, low: bool) -> f32 {
    let far = if low { 3.5..=4.5 } else { 4.5..=9.5 };
    let speed = if speed.is_finite() { speed.max(0.0) } else { 0.0 };
    (speed * 1.4).clamp(*far.start(), *far.end())
}

/// The pace of a character `behind_m` its player on their way (less than nothing: ahead), whose own is `pace`.
fn pace_to_keep_up(pace: f32, behind_m: f32, low: bool) -> f32 {
    let more = if behind_m.is_finite() { (behind_m * 0.55).clamp(-0.4, 1.2) } else { 0.0 };
    let most = if low { 2.0 } else { 3.0 };
    // (Who creeps does not start to run.)
    let least = pace.min(1.0);
    (pace + more).clamp(least, most)
}

/// What is known of the way a character was last sent on.
#[derive(Clone, Copy)]
struct SentOn {
    since_ms: u64,
    /// How much their player's way has turned since: the cosine.
    turned: f32,
    /// How far the character still is from where it was sent.
    left_m: f32,
    behind_m: f32,
    /// Another pace: a walk, a run, a sprint.
    gait: bool,
}

/// Whether it is sent again. Each time it is, its stride begins anew: not without a reason.
fn is_sent_again(on: SentOn) -> bool {
    let after = |ms: u64| on.since_ms >= ms;
    // 12 degrees.
    (after(110) && on.turned < 0.978)
        || (after(140) && on.gait)
        || (after(180) && on.left_m < 3.0)
        || (after(350) && on.behind_m > 1.0)
        || after(1_200)
}

/// `LEONIDA_ONLINE_WALK=0`: the characters walk as before.
fn walks_closer() -> bool {
    static CLOSER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CLOSER.get_or_init(|| std::env::var("LEONIDA_ONLINE_WALK").map_or(true, |v| v.trim() != "0"))
}

/// `LEONIDA_ONLINE_STREET_WALK=0`: the host's people go at a walk, a run or a sprint and nothing between, as before.
fn street_walks_closer() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    stays_on(&ON, "LEONIDA_ONLINE_STREET_WALK")
}

/// The pace of one of the host's people, `behind_m` where they are, whose gait is `pace`: slower than a walk as well, for who
/// strolls was two metres ahead before long.
fn pace_of_a_stroller(pace: f32, behind_m: f32) -> f32 {
    let more = if behind_m.is_finite() { (behind_m * 0.55).clamp(-0.25 - 0.2 * pace, 1.2) } else { 0.0 };
    (pace + more).clamp(0.55, 3.0)
}

/// How fast one of the host's people goes by the last two words of them and the time between the two getting here. Of two
/// that come in one picture after a late one that is twice as fast and more, and whoever walked broke into a run for a
/// moment. Whose way is known (`leonida_path.rs`) goes as fast as that says.
fn speed_by_words(way_is_known: bool, by_words: f32) -> f32 {
    if way_is_known && street_walks_closer() { 0.0 } else { by_words }
}

#[cfg(test)]
mod leonida_walk_tests {
    use super::fake_title::{self, BASE, Did, Kind, title};
    use super::*;

    /// Somebody of the host's who goes at `mps` for twenty seconds: how far off the one here is at the most once it is on its way,
    /// and how often it was moved by hand.
    fn goes_along(mps: f32) -> (f32, usize) {
        let mut t = title();
        t.can_walk();
        COOP_WS_NPC_LOCO_STATE.lock().unwrap().clear();
        let ped = t.make(Kind::Ped, [100.0, 100.0, 20.0]);
        let (dt, mut most, mut by_hand) = (1.0 / 30.0, 0.0f32, 0);
        for i in 0..600 {
            let to = [100.0 + mps * dt * i as f32, 100.0, 20.0];
            assert!(drive_world_sync_npc_locomotion(BASE, &t.table, 7, ped, to, -90.0, [mps, 0.0, 0.0], 0.0, dt));
            // (An update takes no time here: when they were sent on goes back by as much.)
            COOP_WS_NPC_LOCO_STATE.lock().unwrap().iter_mut().for_each(|one| one.last_dispatch -= Duration::from_millis(33));
            by_hand += t.did().iter().filter(|d| matches!(d, Did::Moved(..))).count();
            let is = fake_title::place(ped);
            most = most.max(if i > 60 { (to[0] - is[0]).abs() } else { 0.0 });
            fake_title::set_place(ped, [is[0] + fake_title::walks_at(ped) * dt, is[1], is[2]]);
        }
        fake_title::forget_orders();
        (most, by_hand)
    }

    /// The title's walk is one speed and its run another; people go at any. They were two metres off and fetched along by hand,
    /// for as long as they went.
    #[test]
    fn the_hosts_people_go_at_their_own_pace() {
        for mps in [1.0, 1.4, 1.9, 2.8, 4.4] {
            let (off, by_hand) = goes_along(mps);
            println!("{mps} m/s: {off:.2} m off, {by_hand} times by hand");
            assert!(off < 1.0 && by_hand == 0, "{mps} m/s: {off} m off, {by_hand} times by hand");
        }
        SAY_NO.with_borrow_mut(|no| no.push("LEONIDA_ONLINE_STREET_WALK"));
        let before = [1.9, 4.4].map(goes_along);
        SAY_NO.with_borrow_mut(Vec::clear);
        println!("before: {before:?}");
        assert!(before.iter().all(|(off, by_hand)| *off > 2.0 && *by_hand > 40), "before: {before:?}");
        // Two words of a walk that came in one picture of 33 ms, after a late one.
        assert_eq!([speed_by_words(true, 0.093 / 0.033), speed_by_words(false, 1.4)], [0.0, 1.4]);
    }

    #[test]
    fn a_character_behind_hurries_and_one_ahead_waits() {
        assert_eq!(pace_to_keep_up(1.0, 0.0, false), 1.0);
        assert!((pace_to_keep_up(1.0, 1.0, false) - 1.55).abs() < 1e-6);
        assert!((pace_to_keep_up(1.95, 5.0, false) - 3.0).abs() < 1e-6, "no faster than a sprint");
        assert!((pace_to_keep_up(1.95, -3.0, false) - 1.55).abs() < 1e-6);
        assert_eq!(pace_to_keep_up(0.95, -3.0, true), 0.95, "nor slower than a walk");
        assert_eq!(pace_to_keep_up(1.4, 4.0, true), 2.0);
        assert_eq!(pace_to_keep_up(1.0, f32::NAN, false), 1.0);
    }

    #[test]
    fn it_is_sent_far_enough_not_to_slow_down() {
        assert_eq!((sent_ahead_m(1.4, false), sent_ahead_m(20.0, false)), (4.5, 9.5));
        assert!((sent_ahead_m(4.5, false) - 6.3).abs() < 1e-5);
        assert_eq!((sent_ahead_m(f32::NAN, true), sent_ahead_m(9.0, true)), (3.5, 4.5));
    }

    #[test]
    fn it_is_sent_again_at_a_turn_and_not_at_every_update() {
        let on = SentOn { since_ms: 500, turned: 1.0, left_m: 5.0, behind_m: 0.3, gait: false };
        assert!(!is_sent_again(on));
        assert!(is_sent_again(SentOn { turned: 0.97, ..on }) && !is_sent_again(SentOn { turned: 0.97, since_ms: 90, ..on }));
        assert!(is_sent_again(SentOn { gait: true, ..on }) && is_sent_again(SentOn { left_m: 2.0, ..on }));
        assert!(is_sent_again(SentOn { behind_m: 1.2, ..on }) && is_sent_again(SentOn { since_ms: 1_200, ..on }));
    }
}
