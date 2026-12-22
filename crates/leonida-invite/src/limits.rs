//! How often the secret may be tried: by one source, and by all of them.
//!
//! Nobody is shut out. A source that failed a few times waits longer and longer, half a minute at
//! most, and shares what is left for those who failed; one that did not is served before them. So
//! somebody who tries secrets all day does not keep a friend waiting, unless they do it from
//! hundreds of addresses at once. Who is in the session already is never counted here.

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

pub(crate) struct Limits {
    fresh: Bucket,
    failed: Bucket,
    /// How often each failed, and when last.
    sources: HashMap<Source, (u32, u64)>,
}

impl Limits {
    pub(crate) fn new() -> Self {
        Self {
            fresh: Bucket::new(FRESH),
            failed: Bucket::new(FAILED),
            sources: HashMap::new(),
        }
    }

    /// Whether `who` may try now; if not, later.
    pub(crate) fn may_try(&mut self, who: Source, now_ms: u64) -> bool {
        let (times, at_ms) = self.sources.get(&who).copied().unwrap_or_default();
        let since = now_ms.saturating_sub(at_ms);
        if times < FREE || since >= FORGET_MS {
            return self.fresh.take(now_ms);
        }
        let wait = (WAIT_MS << (times - FREE).min(5)).min(WAIT_MOST_MS);
        since >= wait && self.failed.take(now_ms)
    }

    pub(crate) fn failed(&mut self, who: Source, now_ms: u64) {
        if self.sources.len() >= SOURCES && !self.sources.contains_key(&who) {
            self.sources
                .retain(|_, (_, at_ms)| now_ms.saturating_sub(*at_ms) < FORGET_MS);
            let oldest = self
                .sources
                .iter()
                .min_by_key(|(_, (_, at_ms))| *at_ms)
                .map(|(w, _)| *w);
            if let Some(oldest) = oldest.filter(|_| self.sources.len() >= SOURCES) {
                self.sources.remove(&oldest);
            }
        }
        let (times, at_ms) = self.sources.entry(who).or_default();
        if now_ms.saturating_sub(*at_ms) >= FORGET_MS {
            *times = 0;
        }
        (*times, *at_ms) = (times.saturating_add(1), now_ms);
    }

    pub(crate) fn passed(&mut self, who: Source) {
        self.sources.remove(&who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;

    /// How many tries `sources` get in `for_ms`, each trying at every tick of 16 ms, all wrong.
    fn tries(limits: &mut Limits, sources: &[Source], from_ms: u64, for_ms: u64) -> u64 {
        let mut n = 0;
        for tick in 0..for_ms / 16 {
            let now = from_ms + tick * 16;
            for &s in sources {
                if limits.may_try(s, now) {
                    limits.failed(s, now);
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
            if limits.may_try(s, now) {
                limits.failed(s, now);
            }
        }
        let friend = Source::V4(9_999);
        assert!(limits.may_try(friend, now));
        // A friend who read a letter wrong, twice, does not wait either.
        limits.failed(friend, now);
        limits.failed(friend, now);
        assert!(limits.may_try(friend, now + 100));
    }

    #[test]
    fn a_source_is_an_address_or_a_home_of_ipv6_and_few_are_kept() {
        let of = |s: &str| Source::from(s.parse::<IpAddr>().unwrap());
        assert_eq!(of("::ffff:192.0.2.1"), of("192.0.2.1"));
        assert_eq!(of("2001:db8::1"), of("2001:db8::ffff:1"));
        assert_ne!(of("2001:db8::1"), of("2001:db8:0:1::1"));
        let mut limits = Limits::new();
        for n in 0..3 * SOURCES as u32 {
            limits.failed(Source::V4(n), 1_000 + u64::from(n));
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
            limits.failed(Source::V4(1), n);
        }
        assert!(!limits.may_try(Source::V4(1), 29_000) && limits.may_try(Source::V4(1), 31_000));
        limits.failed(Source::V4(1), FORGET_MS + 100);
        assert!(
            limits.may_try(Source::V4(1), FORGET_MS + 101),
            "the count began again"
        );
    }
}
