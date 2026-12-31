//! The end of a game that stands still, put off for a while where the card has begun nothing of what it was given (Intel's cards).
//!
//! The engine ends itself when none of its frames got anywhere for half a minute. Of the reports of an Arc A750 that ended so, five had none of our lists begun: the
//! card had work and was at none of it. In all of them threads of the driver's were at work in its compiler, half a minute after the last picture.
//! Whether the driver holds the lists back until it is done with that nobody could see, for the game ended first. So the engine is told for up to [`AT_MOST`] that it
//! gets on, and the log says every ten seconds how far the queues are and how much those threads worked. (We hold them to a few processors ourselves on some of these
//! PCs, `driver_aside.rs`: what they get done is measured under that.)
//!
//! Nothing is put off where a list is begun and not finished, one of ours without programs of the game's among them: then the card stands in our work, and waiting does
//! not help. Nor where every queue that has work waits for a word the game has yet to write: then the game stands, and the card is well. Nor where either is not known.
//!
//! It has a thread of its own that asks Windows for nothing that may stand as the card does. What the log says of it another thread finds out.
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::card::Intel;
use super::driver::{self, Its};
use super::standing::{Far, signals};
use super::submit::{QUEUES, Submission};

/// The queues are looked at so often.
const LOOKS: Duration = Duration::from_millis(250);
/// The card has to have stood so long first: half of what the engine waits.
const FROM: Duration = Duration::from_secs(15);
/// From here on it is counted what the driver's threads do: ten seconds before the first line.
const NEAR: Duration = Duration::from_secs(5);
/// So long the end is put off in one start, in all. (The engine then counts its half minute anew.)
pub(super) const AT_MOST: Duration = Duration::from_secs(180);
/// The log says so often how it is.
const TELLS: Duration = Duration::from_secs(10);
/// It has not been put off for so long: then that is over. (In a single look somebody may have the books.)
const OVER: Duration = Duration::from_secs(2);
/// A look counts for no more than this: the PC may have slept in between.
const COUNTS: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Why {
    /// The three minutes are used up.
    UsedUp,
    /// A list is begun now, or the game has to write a word first, or that is not known any more.
    NotNow,
    /// Windows took the device away.
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Says {
    /// The card has stood for a moment. (Not for the log.)
    Near,
    /// It is put off, and the card has stood for so long.
    Waits(Duration),
    /// The queues come further after it was put off, or there is nothing to do any more.
    GoesOn(Duration),
    /// It is put off no longer.
    Ends(Duration, Why),
}

#[derive(Default)]
pub(super) struct PutOff {
    seen: [u64; QUEUES],
    stood: Duration,
    /// For how long it was put off since the start.
    off: Duration,
    /// Since when it was not, though the card stands.
    not: Duration,
    /// How long the card had stood when the log was told last. `None`: it is not put off.
    told: Option<Duration>,
}

impl PutOff {
    /// `passed` since the last look; how far the queues are now; whether waiting may help, for all that is known. Whether the engine is to be told that it gets on,
    /// and what the log is to say.
    fn look(&mut self, passed: Duration, far: [Far; QUEUES], may: impl FnOnce() -> bool) -> (bool, Option<Says>) {
        let done = far.map(|(done, _)| done);
        let further = std::mem::replace(&mut self.seen, done) != done;
        // (All ones: the device is gone.)
        let gone = done.contains(&u64::MAX);
        let waits = far.iter().any(|&(done, all)| all.is_none_or(|all| done < all));
        if further || gone || !waits {
            let (stood, told) = (std::mem::take(&mut self.stood), self.told.take());
            self.not = Duration::ZERO;
            return (false, told.map(|_| if gone { Says::Ends(stood, Why::Gone) } else { Says::GoesOn(stood) }));
        }
        let (passed, before) = (passed.min(COUNTS), self.stood);
        self.stood += passed;
        if self.stood < FROM {
            return (false, (before < NEAR && self.stood >= NEAR).then_some(Says::Near));
        }
        let used_up = self.off >= AT_MOST;
        if used_up || !may() {
            self.not += passed;
            let over = used_up || self.not >= OVER;
            let why = if used_up { Why::UsedUp } else { Why::NotNow };
            return (false, if over { self.told.take().map(|_| Says::Ends(self.stood, why)) } else { None });
        }
        self.not = Duration::ZERO;
        self.off += passed;
        let tells = self.told.is_none_or(|told| self.stood >= told + TELLS);
        if tells {
            self.told = Some(self.stood);
        }
        (true, tells.then_some(Says::Waits(self.stood)))
    }

    /// One look at the queues of `lists`: on a card of Intel's alone. `beats`: what the engine looks at to see whether it gets on. `begun`: how many lists the card
    /// has begun and not finished, if that is known.
    pub(super) fn turn(&mut self, intel: Option<Intel>, beats: &AtomicU64, passed: Duration, lists: &Submission, begun: impl FnOnce() -> Option<usize>) -> Option<Says> {
        intel?;
        let far = lists.far();
        let (off, says) = self.look(passed, far, || begun() == Some(0) && lists.waits_for_no_word(&far) == Some(true));
        if off {
            beats.fetch_add(1, Relaxed);
        }
        says
    }
}

/// Looks at the queues until the process ends, on a card of Intel's.
pub(super) fn work(lists: &Submission, beats: &AtomicU64, intel: Option<Intel>) {
    if intel.is_none() {
        return;
    }
    // (Without this nobody could tell a thread that never ran from a card that stood otherwise.)
    tracing::info!("PC renderer: should this card stand with work and nothing of it begun, the end of the game is put off, for {} s in one start at the most", AT_MOST.as_secs());
    let (tells, told) = channel();
    if std::thread::Builder::new().name("pc-put-off-log".into()).spawn(move || tell_all(&told)).is_err() {
        tracing::warn!("PC renderer: no thread to say so in the log");
    }
    let (mut put_off, mut looked) = (PutOff::default(), Instant::now());
    loop {
        std::thread::sleep(LOOKS);
        let passed = std::mem::replace(&mut looked, Instant::now()).elapsed();
        if let Some(says) = put_off.turn(intel, beats, passed, lists, super::stood::begun) {
            let _ = tells.send((says, lists.far()));
        }
    }
}

/// What each of the driver's own threads did since `before`, a moment that so long ago passed: whether its work grows less, ends, or goes on.
fn worked(before: &[Its], now: &[Its], passed: Duration) -> String {
    let mut text = format!("{} threads of the driver's own", now.len());
    for (i, (id, name, all)) in now.iter().enumerate() {
        let was = before.iter().find(|b| b.0 == *id);
        let worked = all.saturating_sub(was.map_or(Duration::ZERO, |b| b.2)).as_secs_f64();
        let begins = if i == 0 { format!(" worked in the last {:.1} s: ", passed.as_secs_f64()) } else { ", ".into() };
        let _ = write!(text, "{begins}{name} {worked:.1} s{}", if was.is_none() { " (new)" } else { "" });
    }
    let ended = before.iter().filter(|b| now.iter().all(|n| n.0 != b.0)).count();
    if ended != 0 {
        let _ = write!(text, "; {ended} of those before have ended");
    }
    text
}

/// Says in the log what comes, until the process ends.
fn tell_all(told: &Receiver<(Says, [Far; QUEUES])>) {
    let mut last = (Instant::now(), Vec::new());
    for (says, far) in told {
        // (First, for what follows asks for every thread of the process and looks into folders.)
        tell(says, &signals(far));
        let before = std::mem::replace(&mut last, (Instant::now(), driver::each_behind()));
        if says == Says::Near {
            continue;
        }
        tracing::info!("PC renderer: as the card stands: {}", worked(&before.1, &last.1, last.0 - before.0));
        let kept = driver::kept().map_or_else(
            || "nothing is in the folders this log knows".to_owned(),
            |(files, bytes, since)| format!("{files} files, {:.1} MiB, the last written to {:.0} s ago", bytes as f64 / f64::from(1 << 20), since.as_secs_f64()),
        );
        tracing::info!("PC renderer: as the card stands: finished code that Windows and Intel's driver keep, of all programs: {kept}");
    }
}

/// The log says it, and the window's title does. (With a card that begins nothing no picture can.) `far`: to which signal each queue has come.
fn tell(says: Says, far: &str) {
    match says {
        Says::Near => {}
        Says::Waits(stood) => {
            crate::system::window::titled(Some("The graphics card has not begun its work yet: please wait, up to three minutes"));
            let bare = match super::stood::bare() {
                0 => String::new(),
                n => format!(" ({n} of the lists without programs of the game's had no marks: whether it is in one of those is not known)"),
            };
            tracing::warn!(
                "PC renderer: the card has stood for {:.0} s with work, and has begun none of it{bare}: the end of the game is put off, for {} s in one start at the most; the queues have \
                 come to signal {far}",
                stood.as_secs_f64(),
                AT_MOST.as_secs()
            );
        }
        Says::GoesOn(stood) => {
            crate::system::window::titled(None);
            tracing::info!("PC renderer: the card goes on after {:.0} s, and the end of the game was put off meanwhile; the queues have come to signal {far}", stood.as_secs_f64());
        }
        Says::Ends(stood, why) => {
            crate::system::window::titled(None);
            let why = match why {
                Why::UsedUp => "the time for that is used up",
                Why::NotNow => "a list is begun now, or the game has to write a word first, or that is not known any more",
                Why::Gone => "the device is gone",
            };
            tracing::error!(
                "PC renderer: the end of the game is put off no longer, after {:.0} s in which the card stood: {why}; the queues have come to signal {far}",
                stood.as_secs_f64()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Duration = Duration::from_millis(250);

    fn far(done: u64, all: u64) -> [Far; QUEUES] {
        [(done, Some(all)), (0, Some(0)), (0, Some(0)), (0, Some(0)), (0, Some(0))]
    }

    /// For so many seconds, a look every quarter: how many seconds the engine was told that it gets on, and what was said.
    fn looks(p: &mut PutOff, seconds: u32, far: [Far; QUEUES], may: bool) -> (f64, Vec<Says>) {
        let all: Vec<_> = (0..4 * seconds).map(|_| p.look(LOOK, far, || may)).collect();
        (all.iter().filter(|(off, _)| *off).count() as f64 / 4.0, all.iter().filter_map(|(_, says)| *says).filter(|says| *says != Says::Near).collect())
    }

    #[test]
    fn the_end_is_put_off_for_three_minutes_in_one_start_and_no_more() {
        let mut p = PutOff::default();
        let (off, said) = looks(&mut p, 400, far(5, 9), true);
        assert_eq!(off, 180.0);
        let waits = said.iter().filter(|s| matches!(s, Says::Waits(_))).count();
        assert_eq!((waits, said[0]), (18, Says::Waits(FROM)), "{said:?}");
        assert!(matches!(said.last(), Some(Says::Ends(_, Why::UsedUp))), "{said:?}");
        // The card goes on after all, and stands again: the time is used up.
        assert_eq!(p.look(LOOK, far(6, 9), || true), (false, None));
        assert_eq!(looks(&mut p, 400, far(6, 9), true), (0.0, vec![]));
        // One that comes a signal further every minute has no more of it either.
        let mut p = PutOff::default();
        let off: f64 = (0..60).map(|n| looks(&mut p, 60, far(n, 99), true).0).sum();
        assert_eq!(off, 180.0);
    }

    /// A card that stands in our work is dead for the game: it ends as it always did, and is asked for in no line.
    #[test]
    fn nothing_is_put_off_where_waiting_does_not_help() {
        assert_eq!(looks(&mut PutOff::default(), 400, far(5, 9), false), (0.0, vec![]));
        // Later, after it had been put off: that is said once. A single look in which nobody knows is no end.
        let mut p = PutOff::default();
        let (off, said) = looks(&mut p, 24, far(5, 9), true);
        assert!((9.0..10.0).contains(&off) && said.len() == 1, "{off} {said:?}");
        assert_eq!((p.look(LOOK, far(5, 9), || false), p.look(LOOK, far(5, 9), || true).0), ((false, None), true));
        let (off, said) = looks(&mut p, 100, far(5, 9), false);
        assert!(off == 0.0 && matches!(said[..], [Says::Ends(_, Why::NotNow)]), "{off} {said:?}");
        assert!(matches!(looks(&mut p, 1, far(5, 9), true).1[..], [Says::Waits(_)]), "and again");
    }

    #[test]
    fn nothing_is_put_off_for_a_card_that_works_has_nothing_to_do_or_is_gone() {
        let mut p = PutOff::default();
        for n in 0..200 {
            assert_eq!(looks(&mut p, 14, far(n, n + 3), true), (0.0, vec![]), "it comes further every fourteen seconds");
        }
        assert_eq!(looks(&mut PutOff::default(), 400, far(5, 5), true), (0.0, vec![]), "nothing to do");
        for lost in [far(u64::MAX, 9), [(u64::MAX, Some(9)); QUEUES], [(u64::MAX, None); QUEUES]] {
            let mut p = PutOff::default();
            looks(&mut p, 20, far(5, 9), true);
            let (off, said) = looks(&mut p, 400, lost, true);
            assert!(off == 0.0 && matches!(said[..], [Says::Ends(_, Why::Gone)]), "Windows took the card away: {off} {said:?}");
        }
        // The card goes on.
        let mut p = PutOff::default();
        looks(&mut p, 20, far(5, 9), true);
        assert!(matches!(p.look(LOOK, far(6, 9), || true), (false, Some(Says::GoesOn(_)))));
    }

    #[test]
    fn what_each_of_the_drivers_threads_did_is_told_by_itself() {
        let its = |id: u32, name: &str, ms: u64| (id, format!("D3D Background Thread {name}"), Duration::from_millis(ms));
        let (before, now) = ([its(7, "0", 9000), its(8, "1", 500), its(9, "2", 100)], [its(7, "0", 14_300), its(8, "1", 500), its(5, "3", 2000)]);
        let told = "3 threads of the driver's own worked in the last 10.0 s: D3D Background Thread 0 5.3 s, D3D Background Thread 1 0.0 s, D3D Background Thread 3 2.0 s (new); \
                    1 of those before have ended";
        assert_eq!(worked(&before, &now, Duration::from_secs(10)), told);
        assert_eq!(worked(&[], &[], Duration::from_secs(10)), "0 threads of the driver's own");
    }

    #[test]
    fn a_long_sleep_of_the_pc_is_no_standing_card() {
        let mut p = PutOff::default();
        let off = (0..15).filter(|_| p.look(Duration::from_secs(3600), far(5, 9), || true).0).count();
        assert_eq!((off, p.stood), (0, 14 * COUNTS), "the first look finds the queues where it had not seen them");
    }
}
