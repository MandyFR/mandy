//! Where a host's street ends for a guest: the one rule of it, for the host that goes by it and for a pretend one in a trial.
//! Written for Leonida.
//!
//! A game makes a street around its own player only. A guest had the host's within 200 m of the host, until 235 m, and all
//! their own beyond: 6.5 s behind at 130 km/h, and each time the whole street changed at once around them. A guest whose
//! game goes on making its own where the host's makes nothing ([`KEEPS_ITS_OWN`](crate::able::KEEPS_ITS_OWN)) has both: so
//! the host's may begin and end where neither of the two sees it.

/// As far as a game has cars that go around its player, and people, in metres on the map: counted in the real game. Most of
/// what it parks is within the first of them too.
pub const CARS_GO_M: f32 = 300.0;
pub const PEOPLE_ARE_M: f32 = 150.0;

/// A guest with one street at a time has the host's from the first distance on, and until the second.
const WITHIN_M: f32 = 200.0;
const UNTIL_M: f32 = 235.0;
/// One with both has it from the first of these on, until they were farther than the second for so long, or farther than the
/// third. Two who follow each other by car are 600 m apart for a moment now and then.
const BOTH_WITHIN_M: f32 = 560.0;
const BOTH_UNTIL_M: f32 = 600.0;
const BOTH_UNTIL_MS: u64 = 8_000;
const BOTH_GONE_M: f32 = 800.0;
/// How high the one flies over the other does not count, up to this; and once they have it, a little more.
const HIGH_M: f32 = 400.0;
const HIGHER_M: f32 = 50.0;

/// Whether a guest has the host's street, by how far they are from the host and for how long.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edge {
    pub shares: bool,
    /// Since when they have been too far for it.
    out_since_ms: Option<u64>,
}

impl Edge {
    /// Of a guest who is `apart_m` from the host on the map and `high_m` over or under. `keeps`: their game has its own street
    /// beside the host's.
    pub fn follow(&mut self, apart_m: f32, high_m: f32, keeps: bool, now_ms: u64) -> bool {
        let high = high_m <= if self.shares { HIGH_M + HIGHER_M } else { HIGH_M };
        if !keeps {
            self.shares = high && apart_m <= if self.shares { UNTIL_M } else { WITHIN_M };
            self.out_since_ms = None;
        } else if !self.shares {
            self.shares = high && apart_m <= BOTH_WITHIN_M;
            self.out_since_ms = None;
        } else if high && apart_m <= BOTH_UNTIL_M {
            self.out_since_ms = None;
        } else {
            let since = *self.out_since_ms.get_or_insert(now_ms);
            self.shares = apart_m <= BOTH_GONE_M && now_ms.saturating_sub(since) < BOTH_UNTIL_MS;
        }
        self.shares
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_falls_back_for_some_seconds_keeps_the_street_and_who_leaves_does_not() {
        let mut edge = Edge::default();
        let mut now = 0;
        let mut goes = |edge: &mut Edge, apart_m: f32, for_ms: u64| {
            for _ in 0..for_ms / 100 {
                now += 100;
                edge.follow(apart_m, 0.0, true, now);
            }
            edge.shares
        };
        assert!(!goes(&mut edge, 590.0, 5_000) && goes(&mut edge, 550.0, 100));
        assert!(goes(&mut edge, 700.0, 7_900) && goes(&mut edge, 590.0, 100) && goes(&mut edge, 700.0, 7_900));
        assert!(!goes(&mut edge, 700.0, 300) && !goes(&mut edge, 590.0, 1_000));
        assert!(goes(&mut edge, 400.0, 100) && !goes(&mut edge, 820.0, 100), "gone");
    }

    /// A guest of an older game: what it was, to the metre.
    #[test]
    fn who_has_one_street_at_a_time_has_it_as_ever() {
        let mut old = Edge::default();
        assert!(!old.follow(210.0, 0.0, false, 1) && old.follow(190.0, 0.0, false, 2));
        assert!(old.follow(230.0, 440.0, false, 3) && !old.follow(240.0, 0.0, false, 4));
        assert!(!old.follow(190.0, 440.0, false, 5) && old.follow(190.0, 390.0, false, 6));
        assert!(!old.follow(190.0, 460.0, false, 7));
    }

    /// Their game says it now, or no more: from then on the other rule holds, and nothing of the time before.
    #[test]
    fn who_says_it_in_between_goes_by_the_other_rule_from_then_on() {
        let mut edge = Edge::default();
        assert!(!edge.follow(400.0, 0.0, false, 0) && edge.follow(400.0, 0.0, true, 100));
        assert!(edge.follow(650.0, 0.0, true, 200) && !edge.follow(650.0, 0.0, false, 300));
        assert!(edge.follow(500.0, 0.0, true, 60_000) && edge.follow(650.0, 0.0, true, 60_100));
    }
}
