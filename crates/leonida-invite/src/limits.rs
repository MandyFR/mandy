//! How often the secret may be tried: by one source, and by all of them.
//!
//! Nobody is shut out. A source that failed a few times waits longer and longer, half a minute at
//! most, and shares what is left for those who failed; one that did not is served before them. So
//! somebody who tries secrets all day does not keep a friend waiting, unless they do it from
//! hundreds of addresses at once. Who is in the session already is never counted here.
//!
//! Those of one source (one home, one PC) wait for the same moment. The next try is for the one of
//! them who failed least, and of those for who has waited longest: else who has another secret and
//! goes on could take each one, and the friend beside them would wait on, twice as long each time.

use std::collections::HashMap;
use std::net::IpAddr;

/// Who tries: an address (a /64 of IPv6, which one home has whole), or a player of a room whose
/// relay did not say from where.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Source {
    V4(u32),
    V6(u64),
    Player(u32),
}

/// One of those who try from a source: their number, and the port they come from.
pub(crate) type Who = (u32, u16);

impl From<IpAddr> for Source {
    fn from(ip: IpAddr) -> Self {
        match ip.to_canonical() {
            IpAddr::V4(ip) => Self::V4(ip.into()),
            IpAddr::V6(ip) => Self::V6((u128::from(ip) >> 64) as u64),
        }
    }
}

/// So many tries fail before a source waits: a letter read wrong, a second player of the home.
const FREE: u32 = 3;
const WAIT_MS: u64 = 1_000;
const WAIT_MOST_MS: u64 = 30_000;
/// A source's failures are forgotten after this long without one.
const FORGET_MS: u64 = 600_000;
/// Sources kept: past that the oldest failure goes.
const SOURCES: usize = 4_096;

/// Of one source, those who are told apart; and how long after their last word one still waits: a
/// guest says it again every second.
const LINE: usize = 8;
const STILL_MS: u64 = 2_500;

/// Tries a second, and at once: of the sources that have not failed much, and of the others.
pub(crate) const FRESH: (u64, u64) = (10, 20);
pub(crate) const FAILED: (u64, u64) = (5, 10);

/// So many a second, so many at once.
struct Bucket {
    a_second: u64,
    most: u64,
    /// In thousandths.
    left: u64,
    at_ms: u64,
}

impl Bucket {
    fn new((a_second, most): (u64, u64)) -> Self {
        Self {
            a_second,
            most,
            left: most * 1_000,
            at_ms: 0,
        }
    }

    fn take(&mut self, now_ms: u64) -> bool {
        let since = now_ms.saturating_sub(self.at_ms);
        self.at_ms = now_ms;
        let more = since.saturating_mul(self.a_second);
        self.left = self.left.saturating_add(more).min(self.most * 1_000);
        let there = self.left >= 1_000;
        if there {
            self.left -= 1_000;
        }
        there
    }
}

/// One of a source that failed: how often, since when they are known, and when they asked last.
struct InLine {
    who: Who,
    failed: u32,
    since_ms: u64,
    asked_ms: u64,
}

/// How often a source failed, when last, and who is there.
#[derive(Default)]
struct Failures {
    times: u32,
    at_ms: u64,
    line: Vec<InLine>,
}

impl Failures {
    /// `who`'s place in the line. For one more than it holds one who asks no more goes, or who
    /// failed most; `None` when all are there and nobody has.
    fn place(&mut self, who: Who, now_ms: u64) -> Option<usize> {
        if let Some(n) = self.line.iter().position(|w| w.who == who) {
            return Some(n);
        }
        if self.line.len() >= LINE {
            let worth = |w: &InLine| (now_ms.saturating_sub(w.asked_ms) >= STILL_MS, w.failed);
            let least = (0..LINE).max_by_key(|n| worth(&self.line[*n]))?;
            if worth(&self.line[least]) == (false, 0) {
                return None;
            }
            self.line.remove(least);
        }
        self.line.push(InLine {
            who,
            failed: 0,
            since_ms: now_ms,
            asked_ms: now_ms,
        });
        Some(self.line.len() - 1)
    }

    /// `who` asks. Whether the next try is theirs, of those who still ask.
    fn is_next(&mut self, who: Who, now_ms: u64) -> bool {
        let Some(n) = self.place(who, now_ms) else {
            return false;
        };
        self.line[n].asked_ms = now_ms;
        let turn = |w: &InLine| (w.failed, w.since_ms);
        let still = |w: &&InLine| now_ms.saturating_sub(w.asked_ms) < STILL_MS;
        let ours = turn(&self.line[n]);
        self.line.iter().filter(still).all(|w| turn(w) >= ours)
    }
}

pub(crate) struct Limits {
    fresh: Bucket,
    failed: Bucket,
    sources: HashMap<Source, Failures>,
}

impl Limits {
    pub(crate) fn new() -> Self {
        Self {
            fresh: Bucket::new(FRESH),
            failed: Bucket::new(FAILED),
            sources: HashMap::new(),
        }
    }

    /// Whether `who`, of that source, may try now; if not, later.
    pub(crate) fn may_try(&mut self, from: Source, who: Who, now_ms: u64) -> bool {
        let since = |f: &Failures| now_ms.saturating_sub(f.at_ms);
        let known = self.sources.get_mut(&from);
        let Some(f) = known.filter(|f| f.times >= FREE && since(f) < FORGET_MS) else {
            return self.fresh.take(now_ms);
        };
        let wait = (WAIT_MS << (f.times - FREE).min(5)).min(WAIT_MOST_MS);
        // (Asked first: who waits is in the line from their first word on.)
        f.is_next(who, now_ms) && since(f) >= wait && self.failed.take(now_ms)
    }

    pub(crate) fn failed(&mut self, from: Source, who: Who, now_ms: u64) {
        if self.sources.len() >= SOURCES && !self.sources.contains_key(&from) {
            self.sources
                .retain(|_, f| now_ms.saturating_sub(f.at_ms) < FORGET_MS);
            let oldest = self
                .sources
                .iter()
                .min_by_key(|(_, f)| f.at_ms)
                .map(|(w, _)| *w);
            if let Some(oldest) = oldest.filter(|_| self.sources.len() >= SOURCES) {
                self.sources.remove(&oldest);
            }
        }
        let f = self.sources.entry(from).or_default();
        if now_ms.saturating_sub(f.at_ms) >= FORGET_MS {
            *f = Failures::default();
        }
        (f.times, f.at_ms) = (f.times.saturating_add(1), now_ms);
        if let Some(n) = f.place(who, now_ms) {
            f.line[n].failed = f.line[n].failed.saturating_add(1);
        }
    }

    pub(crate) fn passed(&mut self, from: Source) {
        self.sources.remove(&from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;
    const EVE: Who = (66, 40_066);
    const ANA: Who = (20, 40_020);

    /// How many tries `sources` get in `for_ms`, each trying at every tick of 16 ms, all wrong.
    fn tries(limits: &mut Limits, sources: &[Source], from_ms: u64, for_ms: u64) -> u64 {
        let mut n = 0;
        for tick in 0..for_ms / 16 {
            let now = from_ms + tick * 16;
            for &s in sources {
                if limits.may_try(s, EVE, now) {
                    limits.failed(s, EVE, now);
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn one_address_gets_two_tries_a_minute() {
        let mut limits = Limits::new();
        let n = tries(&mut limits, &[Source::V4(1)], 1_000_000, HOUR);
        assert!((100..=140).contains(&n), "{n} in an hour");
    }

    /// What `docs/online.md` counts with: all the sources together, over a long session.
    #[test]
    fn all_of_them_together_get_fifteen_a_second_at_most() {
        let mut limits = Limits::new();
        let many: Vec<Source> = (0..3_000).map(Source::V4).collect();
        let n = tries(&mut limits, &many, 1_000_000, HOUR / 6);
        let most = (FRESH.0 + FAILED.0) * 600 + FRESH.1 + FAILED.1;
        assert!(n <= most, "{n} in ten minutes, of {most}");
    }

    #[test]
    fn who_tries_all_day_does_not_keep_a_friend_waiting() {
        let mut limits = Limits::new();
        let them: Vec<Source> = (0..50).map(Source::V4).collect();
        tries(&mut limits, &them, 1_000_000, 60_000);
        // They go on, before the friend at every tick: the friend is in with the first try.
        let now = 1_060_000;
        for &s in &them {
            if limits.may_try(s, EVE, now) {
                limits.failed(s, EVE, now);
            }
        }
        let friend = Source::V4(9_999);
        assert!(limits.may_try(friend, ANA, now));
        // A friend who read a letter wrong, twice, does not wait either.
        limits.failed(friend, ANA, now);
        limits.failed(friend, ANA, now);
        assert!(limits.may_try(friend, ANA, now + 100));
    }

    /// From one address: they try at every tick with a number that failed, the friend asks once a second.
    #[test]
    fn of_one_address_the_next_try_is_for_who_has_not_failed() {
        let home = Source::V4(1);
        for tried_ms in [2_000, 10_000, 60_000, 300_000] {
            let mut limits = Limits::new();
            tries(&mut limits, &[home], 1_000_000, tried_ms);
            let from = 1_000_000 + tried_ms;
            let friend_in = (0..60_000 / 16).map(|tick| from + tick * 16).find(|&now| {
                if limits.may_try(home, EVE, now) {
                    limits.failed(home, EVE, now);
                }
                (now - from).is_multiple_of(1_008) && limits.may_try(home, ANA, now)
            });
            let after = friend_in.expect("the friend gets a try") - from;
            assert!(
                after <= WAIT_MOST_MS + 1_100,
                "{after} ms, after {tried_ms} of tries"
            );
        }
    }

    /// The one whose turn it is went away: the others do not wait for them for ever.
    #[test]
    fn who_asks_no_more_keeps_nobody_waiting() {
        let (home, mut limits) = (Source::V4(1), Limits::new());
        (0..4).for_each(|_| limits.failed(home, EVE, 1_000));
        assert!(!limits.may_try(home, ANA, 1_100));
        assert!(!limits.may_try(home, EVE, 3_100), "it is hers");
        assert!(limits.may_try(home, EVE, 1_100 + STILL_MS));
        // Nor do as many as the line is long, who all went away at once.
        (0..LINE as u32).for_each(|n| assert!(!limits.may_try(home, (n, 1), 1_200)));
        assert!(limits.may_try(home, ANA, 1_200 + STILL_MS));
    }

    /// Many of one address who have not failed yet: each in their turn, and no more are kept than the line is long.
    #[test]
    fn of_one_address_each_has_their_turn() {
        let (home, mut limits) = (Source::V4(1), Limits::new());
        (0..3).for_each(|_| limits.failed(home, EVE, 1_000));
        let them: Vec<Who> = (0..20).map(|n| (n, 1)).collect();
        let mut in_turn = Vec::new();
        for now in (1_100..400_000u64).step_by(100) {
            for who in &them {
                if !in_turn.contains(who) && limits.may_try(home, *who, now) {
                    limits.failed(home, *who, now);
                    in_turn.push(*who);
                }
            }
            assert!(limits.sources[&home].line.len() <= LINE);
        }
        assert!(
            in_turn.len() >= 12 && in_turn[..LINE - 1] == them[..LINE - 1],
            "{in_turn:?}"
        );
    }

    #[test]
    fn a_source_is_an_address_or_a_home_of_ipv6_and_few_are_kept() {
        let of = |s: &str| Source::from(s.parse::<IpAddr>().unwrap());
        assert_eq!(of("::ffff:192.0.2.1"), of("192.0.2.1"));
        assert_eq!(of("2001:db8::1"), of("2001:db8::ffff:1"));
        assert_ne!(of("2001:db8::1"), of("2001:db8:0:1::1"));
        let mut limits = Limits::new();
        for n in 0..3 * SOURCES as u32 {
            limits.failed(Source::V4(n), EVE, 1_000 + u64::from(n));
        }
        assert!(limits.sources.len() <= SOURCES);
        assert!(
            limits
                .sources
                .contains_key(&Source::V4(3 * SOURCES as u32 - 1))
        );
        limits.passed(Source::V4(3 * SOURCES as u32 - 1));
        assert!(
            !limits
                .sources
                .contains_key(&Source::V4(3 * SOURCES as u32 - 1))
        );
    }

    #[test]
    fn failures_are_forgotten() {
        let mut limits = Limits::new();
        for n in 0..20 {
            limits.failed(Source::V4(1), EVE, n);
        }
        assert!(!limits.may_try(Source::V4(1), EVE, 29_000));
        assert!(limits.may_try(Source::V4(1), EVE, 31_000));
        limits.failed(Source::V4(1), EVE, FORGET_MS + 100);
        assert!(
            limits.may_try(Source::V4(1), EVE, FORGET_MS + 101),
            "the count began again"
        );
    }
}
