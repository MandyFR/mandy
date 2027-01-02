//! A card that stands: it was given work, and none of its queues comes any further. The log says so after [`STANDS`], and how far each queue is, and
//! again when the card goes on.
//!
//! Two reports are near to this one, and there is a gap between them. Windows takes a card away that is at one piece of work for two seconds, as a rule; then the report on a lost
//! card speaks ([`super::crash`]). The engine ends a game whose first thread has not gone on for half a minute, and that is reported as well (`system/ending.rs`). But a card can
//! stand without Windows taking it away, and a game be ended from outside before the half minute is over: its log just stopped, and said nothing of where the card was. (So it
//! was on an RTX 3090 with a build of ours that never came out: the driver wrote an error into Windows' own log, and the picture stood.)
//!
//! A queue may also wait for a word that the engine's processor writes late, at a load for instance. That is no fault, and the line says for what it waits.
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::submit::{QUEUES, Submission};

/// So long no queue comes further: more than Windows gives a card for one piece of work, and little enough to be in the log of a game that is ended soon.
const STANDS: Duration = Duration::from_secs(3);
/// The queues are looked at so often.
const LOOKS: Duration = Duration::from_millis(500);
/// A look counts for no more than this: the PC may have slept in between, or whoever looks had no processor.
const COUNTS: Duration = Duration::from_secs(1);
/// So long after it was told it is not told again: a load can have many such waits, and the one that counts may come hours later.
const AGAIN: Duration = Duration::from_secs(60);
/// One that has lasted so long is told in any case: a game is ended after half a minute.
const LASTS: Duration = Duration::from_secs(10);

/// How far a queue is, and of how many signals; `None`: a thread is just handing it work.
pub(super) type Far = (u64, Option<u64>);

#[derive(Debug, PartialEq)]
enum Says {
    Stands(Duration),
    GoesOn(Duration),
}

#[derive(Default)]
struct Standing {
    seen: [u64; QUEUES],
    /// For how long none has come further though there is work.
    stood: Duration,
    /// It was told, and for how long it is not to be told again.
    told: bool,
    holds: Duration,
}

impl Standing {
    /// `passed` since the last look; how far the queues are now.
    fn look(&mut self, passed: Duration, far: [Far; QUEUES]) -> Option<Says> {
        self.holds = self.holds.saturating_sub(passed);
        let done = far.map(|(done, _)| done);
        // (The queues of a device that is gone say all ones. That has a report of its own.)
        let gone = done.contains(&u64::MAX);
        let further = std::mem::replace(&mut self.seen, done) != done;
        let waits = far.iter().any(|&(done, all)| all.is_none_or(|all| done < all));
        if further || gone || !waits {
            let stood = std::mem::take(&mut self.stood);
            return (std::mem::take(&mut self.told) && !gone).then_some(Says::GoesOn(stood));
        }
        self.stood += passed.min(COUNTS);
        if self.told || self.stood < STANDS || !self.holds.is_zero() && self.stood < LASTS {
            return None;
        }
        (self.told, self.holds) = (true, AGAIN);
        Some(Says::Stands(self.stood))
    }
}

/// How far each queue is, for the log.
pub(super) fn signals(far: [Far; QUEUES]) -> String {
    far.map(|(done, all)| all.map_or_else(|| format!("{done} of more"), |all| format!("{done} of {all}"))).join(", ")
}

/// Looks at the queues until the process ends.
pub(super) fn work(lists: &Arc<Submission>) {
    let (mut standing, mut last) = (Standing::default(), Instant::now());
    loop {
        std::thread::sleep(LOOKS);
        let passed = std::mem::replace(&mut last, Instant::now()).elapsed();
        let far = lists.far();
        lists.look_at_mappings();
        match standing.look(passed, far) {
            Some(Says::Stands(stood)) => {
                let (stood, far) = (stood.as_secs_f64(), signals(far));
                tracing::warn!("PC renderer: THE CARD STANDS: for {stood:.1} s none of the engine's queues has come further, though there is work for them; they have come to signal {far}");
                super::stood::which().iter().for_each(|which| tracing::warn!("PC renderer: as the card stands, begun and not finished: {which}"));
                // (Behind that, for the driver is asked whether the device is there, and that may stand as well.)
                tracing::warn!("PC renderer: as the card stands: {}", super::how_far());
                // (By itself, for Windows is asked for it and may stand as well.)
                let full = || super::how_full().into_iter().for_each(|full| tracing::warn!("PC renderer: as the card stands: {full}"));
                let _ = std::thread::Builder::new().name("pc-how-full".into()).spawn(full);
            }
            Some(Says::GoesOn(stood)) => tracing::info!("PC renderer: the card goes on, after {:.1} s", stood.as_secs_f64()),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: Duration = Duration::from_millis(500);

    fn far(first: Far) -> [Far; QUEUES] {
        [first, (7, Some(7)), (0, Some(0)), (0, Some(0)), (0, Some(0))]
    }

    /// Looks every half second, so many times; what was said, and at which look.
    fn looks(s: &mut Standing, many: usize, passed: Duration, first: Far) -> Vec<(usize, Says)> {
        (1..=many).filter_map(|n| s.look(passed, far(first)).map(|says| (n, says))).collect()
    }

    #[test]
    fn a_card_that_stands_is_told_of_once_and_again_when_it_goes_on() {
        let mut s = Standing::default();
        assert_eq!(looks(&mut s, 1, HALF, (4, Some(5))), [], "the first look: it has just come there");
        assert_eq!(looks(&mut s, 40, HALF, (4, Some(5))), [(6, Says::Stands(STANDS))]);
        assert_eq!(looks(&mut s, 40, HALF, (4, Some(9))), [], "more work changes nothing");
        assert_eq!(looks(&mut s, 40, HALF, (4, None)), [], "nor does a thread that hands it some");
        assert_eq!(looks(&mut s, 1, HALF, (5, Some(9))), [(1, Says::GoesOn(HALF * 120))]);
        assert_eq!(looks(&mut s, 6, HALF, (5, Some(9))), [(6, Says::Stands(STANDS))], "it can stand again");
    }

    #[test]
    fn a_card_that_works_or_has_nothing_to_do_is_not_told_of() {
        let mut s = Standing::default();
        assert_eq!(looks(&mut s, 100, HALF, (5, Some(5))), [], "nothing to do");
        for n in 5..100 {
            assert_eq!(looks(&mut s, 5, HALF, (n, Some(n + 3))), [], "it comes further every two and a half seconds");
        }
        // The other queue comes further, and this one waits for it.
        for n in 0..100 {
            assert_eq!(s.look(HALF, [(99, Some(100)), (n, Some(200)), (0, Some(0)), (0, Some(0)), (0, Some(0))]), None);
        }
    }

    #[test]
    fn a_long_sleep_of_the_pc_is_no_standing_card() {
        let mut s = Standing::default();
        assert_eq!(looks(&mut s, 3, Duration::from_secs(3600), (4, Some(5))), []);
        assert_eq!(looks(&mut s, 1, Duration::from_secs(3600), (4, Some(5))), [(1, Says::Stands(3 * COUNTS))]);
    }

    #[test]
    fn a_card_that_is_gone_does_not_go_on() {
        let mut s = Standing::default();
        assert_eq!(looks(&mut s, 7, HALF, (4, Some(5))).len(), 1);
        assert_eq!(s.look(HALF, [(u64::MAX, Some(5)); QUEUES]), None);
        assert_eq!(s.look(HALF, [(u64::MAX, None); QUEUES]), None);
    }

    #[test]
    fn it_is_told_of_once_a_minute_for_as_long_as_the_game_runs() {
        let mut s = Standing::default();
        let mut told = |rounds: std::ops::Range<u64>| -> usize {
            rounds.map(|n| looks(&mut s, 7, HALF, (n, Some(1 << 20))).iter().filter(|(_, says)| matches!(says, Says::Stands(_))).count()).sum()
        };
        assert_eq!(told(0..50), 3, "175 s of a card that stands for three seconds again and again");
        assert!(told(50..5000) > 200, "hours later as well");
        // One that comes soon after another and lasts is told of once, before the engine ends the game.
        let mut s = Standing::default();
        assert_eq!(looks(&mut s, 7, HALF, (4, Some(9))).len(), 1);
        assert_eq!(looks(&mut s, 200, HALF, (5, Some(9))), [(1, Says::GoesOn(STANDS)), (21, Says::Stands(LASTS))]);
        assert_eq!(signals(far((5, None))), "5 of more, 7 of 7, 0 of 0, 0 of 0, 0 of 0");
    }
}
