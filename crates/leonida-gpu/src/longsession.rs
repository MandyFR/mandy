//! What a long session changes (`LEONIDA_LONG_SESSION`, on; `0` off): a line a minute, and a warning when the frame rate
//! falls for good.
//!
//! Players tell of a game that runs well for 15 to 90 minutes, then stays at a few frames a second until it is started
//! again. In the log the wait for the card goes from a few milliseconds a frame to a hundred or more and stays there, in a
//! menu too, with the card's memory at its budget; nothing says what grew up to it. So, once a minute, the frame rate
//! and the wait for the card in the world beside those of the run's best minute. And when a minute's wait is several times
//! the best one's, a warning with what changed since the last minute that was still near it: the step that came with the
//! fall. (`crate::unnamed` has a minute's line of its own of what the system and the driver hold.)
//!
//! It is told each second what the frame line has worked out already; the memory's account is read once a minute.
// Adapted: see docs/credits.md.

use std::sync::{Mutex, OnceLock};

use crate::hostmem::Place;

/// A minute's seconds, and how many of them the world has to be in for its figures to be compared.
const EVERY: f64 = 60.0;
const LEAST: u32 = 20;
/// Draws a frame from which a second counts as the world: not a menu, a loading or a cut to black.
const WORLD: f64 = 1000.0;
/// A wait of this many times the best minute's, and of this many ms at least, is a fall; under [`NEAR`] times, or under
/// those ms, a minute is still near the best.
const FALL: f64 = 4.0;
const FALL_MS: f64 = 20.0;
const NEAR: f64 = 2.0;
/// A change of less than this many MB is not said.
const SAID_MB: i64 = 16;

/// A figure of the layer's, and its value: MB, or a count.
type Figure = (&'static str, i64);

/// The mean of a minute's seconds in the world.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Minute {
    fps: f64,
    /// Of a frame, ms waiting for the card.
    wait: f64,
    seconds: u32,
}

impl Minute {
    fn add(&mut self, fps: f64, wait: f64) {
        self.seconds += 1;
        let share = 1.0 / f64::from(self.seconds);
        self.fps += (fps - self.fps) * share;
        self.wait += (wait - self.wait) * share;
    }

    /// Whether the card was waited for less than in `other`. Waits that no fall could be told from are alike (where the
    /// processor sets the pace the wait is about nothing): then the higher frame rate.
    fn better_than(&self, other: &Minute) -> bool {
        let wait = |m: &Minute| m.wait.max(FALL_MS / FALL);
        wait(self) < wait(other) || wait(self) == wait(other) && self.fps > other.fps
    }
}

/// The session so far.
#[derive(Default)]
struct Session {
    seconds: f64,
    minutes: u32,
    minute: Minute,
    best: Option<Minute>,
    /// The figures of the last minute near the best, and its number.
    near: Option<(u32, Vec<Figure>)>,
    /// The last minute compared was a fallen one: said once a fall, not once a minute.
    fallen: bool,
}

/// What a minute's end says: its line, and the warning of a fall.
#[derive(Debug, PartialEq)]
struct Said {
    line: String,
    fall: Option<String>,
}

impl Session {
    /// A second `secs` long; at the end of a minute, what there is to say, `figures` asked then alone.
    fn second(&mut self, secs: f64, fps: f64, wait: f64, draws: f64, figures: impl FnOnce() -> Vec<Figure>) -> Option<Said> {
        if draws >= WORLD {
            self.minute.add(fps, wait);
        }
        self.seconds += secs;
        if self.seconds < EVERY {
            return None;
        }
        self.seconds = 0.0;
        self.minutes += 1;
        let (minute, now) = (std::mem::take(&mut self.minute), figures());
        let figures: Vec<String> = now.iter().filter(|f| f.1 != 0).map(|(name, value)| format!("{name} {value}")).collect();
        let best = self.best.map_or(String::new(), |b| format!(" (the best minute: {:.1} fps, {:.1} ms)", b.fps, b.wait));
        let world = match minute.seconds {
            0 => "not in the world".to_owned(),
            n => format!("{n} s in the world at {:.1} fps, {:.1} ms a frame waiting for the card{best}", minute.fps, minute.wait),
        };
        let line = format!("session: minute {}, {world}; MB and counts now: {}", self.minutes, figures.join(", "));
        Some(Said { line, fall: (minute.seconds >= LEAST).then(|| self.compare(minute, now)).flatten() })
    }

    /// Compares a minute with the best, which it may become: the warning, at the first minute of a fall.
    fn compare(&mut self, minute: Minute, now: Vec<Figure>) -> Option<String> {
        let best = *self.best.get_or_insert(minute);
        let near = minute.wait < FALL_MS || minute.wait <= best.wait * NEAR;
        let fallen = minute.wait >= FALL_MS && minute.wait >= best.wait * FALL;
        let warning = (fallen && !self.fallen).then(|| {
            let since = self.near.as_ref().map_or_else(
                || "no minute before was near the best".to_owned(),
                |(at, then)| format!("since minute {at}, the last near the best: {}", changes(then, &now)),
            );
            format!(
                "session: a frame waits {:.0} ms for the card in the world, {:.0} times the best minute's {:.1} ms: {:.1} fps, not \
                 {:.1}. If it stays so in a menu too, Windows has likely moved the game's memory off the card; starting the game \
                 again puts it right. What changed {since}",
                minute.wait,
                minute.wait / best.wait.max(0.1),
                best.wait,
                minute.fps,
                best.fps,
            )
        });
        // (Between the two: neither the end of a fall nor a minute to compare a fall with.)
        if fallen || near {
            self.fallen = fallen;
        }
        if near {
            self.near = Some((self.minutes, now));
        }
        if minute.better_than(&best) {
            self.best = Some(minute);
        }
        warning
    }
}

/// The figures that moved from `then` to `now`, the largest change first.
fn changes(then: &[Figure], now: &[Figure]) -> String {
    let mut moved: Vec<(i64, String)> = now
        .iter()
        .map(|&(name, value)| {
            let was = then.iter().find(|f| f.0 == name).map_or(0, |f| f.1);
            (value - was, format!("{name} {:+} (now {value})", value - was))
        })
        .chain(then.iter().filter(|f| !now.iter().any(|n| n.0 == f.0)).map(|&(name, was)| (-was, format!("{name} {:+} (now 0)", -was))))
        .filter(|(by, _)| by.abs() >= SAID_MB)
        .collect();
    moved.sort_by_key(|(by, _)| std::cmp::Reverse(by.abs()));
    if moved.is_empty() {
        return "nothing by 16 or more".to_owned();
    }
    moved.into_iter().map(|(_, said)| said).collect::<Vec<_>>().join(", ")
}

/// The figures the layer keeps anyway: the card's use and budget by the system's count, the pools on it, what they take of
/// the PC's memory, and the objects that grow with a session.
fn figures() -> Vec<Figure> {
    let mb = |bytes: u64| (bytes >> 20) as i64;
    let account = crate::hostmem::now();
    let mut out = Vec::new();
    if let Some(card) = crate::cardmem::figures() {
        out.extend([("card in use", mb(card.used)), ("card budget", mb(card.system))]);
        out.push(("card in no pool", mb(card.used) - mb(account.total(Place::Card))));
    }
    out.extend(account.largest(Place::Card).into_iter().map(|(pool, bytes)| (pool.name(), mb(bytes))));
    out.push(("free in heaps", mb(account.free[Place::Card as usize])));
    out.push(("the PC's by the pools", mb(account.total(Place::Pc))));
    let allocators = crate::allocators::kept();
    let [made, loaded, ..] = crate::pipeline::host_counts();
    out.extend([("command allocators", allocators.alive as i64), ("pipelines", (made + loaded) as i64)]);
    out
}

/// Once a second, with the frame line's figures of it: how long it was, frames a second, ms a frame waiting for the card
/// and draws a frame.
pub(crate) fn second(secs: f64, fps: f64, wait: f64, draws: f64) {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_LONG_SESSION")) {
        return;
    }
    static SESSION: Mutex<Option<Session>> = Mutex::new(None);
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(said) = session.get_or_insert_default().second(secs, fps, wait, draws, figures) {
        tracing::info!("{}", crate::hostmem::continued(&said.line));
        if let Some(fall) = said.fall {
            tracing::warn!("{}", crate::hostmem::continued(&fall));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minute of seconds alike; what its end says. The figures are asked once, at that end.
    fn minute(session: &mut Session, fps: f64, wait: f64, draws: f64, figures: &[Figure]) -> Said {
        for _ in 0..59 {
            assert_eq!(session.second(1.0, fps, wait, draws, || panic!("asked before the minute's end")), None);
        }
        session.second(1.0, fps, wait, draws, || figures.to_vec()).expect("a minute's end")
    }

    #[test]
    fn a_fall_is_said_once_with_what_came_with_it() {
        let mut s = Session::default();
        assert_eq!(minute(&mut s, 60.0, 3.0, 4000.0, &[("card in use", 5000), ("copies", 900)]).fall, None);
        // Slower, by a scene: no fall.
        let said = minute(&mut s, 45.0, 6.0, 5000.0, &[("card in use", 5400), ("copies", 910)]);
        assert_eq!(said.fall, None);
        assert!(said.line.contains("minute 2, 60 s in the world at 45.0 fps, 6.0 ms"), "{}", said.line);
        assert!(said.line.contains("the best minute: 60.0 fps, 3.0 ms"), "{}", said.line);
        let fall = minute(&mut s, 5.0, 190.0, 4000.0, &[("card in use", 7000), ("copies", 2300)]).fall.expect("a fall");
        assert!(fall.contains("since minute 2, the last near the best: card in use +1600 (now 7000), copies +1390 (now 2300)"), "{fall}");
        assert!(fall.contains("63 times the best minute's 3.0 ms: 5.0 fps, not 60.0"), "{fall}");
        // It stays: not said again. It ends and comes back: said again.
        assert_eq!(minute(&mut s, 5.0, 200.0, 4000.0, &[]).fall, None);
        assert_eq!(minute(&mut s, 58.0, 4.0, 4000.0, &[("card in use", 5100)]).fall, None);
        let again = minute(&mut s, 6.0, 150.0, 4000.0, &[("card in use", 7100)]).fall.expect("another fall");
        assert!(again.contains("since minute 5"), "{again}");
    }

    #[test]
    fn a_menu_and_a_short_stay_in_the_world_are_not_compared() {
        let mut s = Session::default();
        minute(&mut s, 60.0, 3.0, 4000.0, &[]);
        let menu = minute(&mut s, 5.0, 190.0, 40.0, &[]);
        assert!(menu.line.contains("not in the world") && menu.fall.is_none(), "{}", menu.line);
        for n in 0..59 {
            let draws = if n < 10 { 4000.0 } else { 40.0 };
            assert!(s.second(1.0, 5.0, 190.0, draws, Vec::new).is_none());
        }
        assert_eq!(s.second(1.0, 5.0, 190.0, 40.0, Vec::new).expect("a line").fall, None, "10 s of the world");
    }

    #[test]
    fn the_best_minute_waits_least_and_then_runs_fastest() {
        let of = |fps, wait| Minute { fps, wait, seconds: 60 };
        assert!(of(30.0, 8.0).better_than(&of(60.0, 9.0)));
        assert!(of(60.0, 2.0).better_than(&of(50.0, 0.5)), "both no wait to speak of");
        assert!(!of(50.0, 0.5).better_than(&of(60.0, 2.0)));
        let mut m = Minute::default();
        for (fps, wait) in [(30.0, 10.0), (60.0, 20.0), (90.0, 0.0)] {
            m.add(fps, wait);
        }
        assert!((m.fps - 60.0).abs() < 1e-9 && (m.wait - 10.0).abs() < 1e-9 && m.seconds == 3);
    }

    #[test]
    fn small_changes_are_left_out_and_a_pool_that_went_is_said() {
        let then = [("a", 100), ("b", 500), ("c", 40)];
        assert_eq!(changes(&then, &[("a", 110), ("b", 300), ("d", 60)]), "b -200 (now 300), d +60 (now 60), c -40 (now 0)");
        assert_eq!(changes(&then, &then), "nothing by 16 or more");
    }
}
