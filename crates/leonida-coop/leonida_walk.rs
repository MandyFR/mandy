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

#[cfg(test)]
mod leonida_walk_tests {
    use super::*;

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
