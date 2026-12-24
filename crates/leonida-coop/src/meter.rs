//! What a session comes to, in one line of the log every ten seconds. Written for Leonida.
//!
//! Two players who say « we did not see the same thing » have nothing to show for it afterwards: this is what each of
//! their logs says of it. How long a word takes, how far behind the others are shown and how far from the last place they
//! gave, what was made and taken away of the host's streets and why, and what is left of a guest's own. No name, no
//! address and nothing of the invite: a player is a number, in the order they came.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(10);
/// The same car or passer-by made again this soon after it went is one that blinked.
const AGAIN: Duration = Duration::from_secs(5);
/// The most looks at a player kept for one line: ten seconds at 100 a second.
const LOOKS: usize = 1_000;
const GONE_KEPT: usize = 256;

/// Why something of the host's streets is taken away here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The host said nothing of it any more.
    NoWord,
    /// A nearer one took its place.
    NoRoom,
    /// All of them at once: the host is out of reach, has nobody around, or shares no more.
    All,
    /// The title took it.
    Taken,
    /// It is this player's now, or another's.
    Player,
    /// This engine had it go, to make it anew: it was a wreck, or dead, here alone.
    Anew,
}
const WHYS: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Kind {
    made: u32,
    again: u32,
    gone: [u32; WHYS],
}

#[derive(Debug, Default)]
struct Player {
    id: u32,
    heard: u32,
    last: Option<Instant>,
    gap: Duration,
    ahead_ms: u32,
    delay_ms: u32,
    away_m: f32,
    off_m: Vec<f32>,
    jumps: u32,
    /// How far they were drawn from where they were, how long behind and how far beside their way ([`crate::coop::Truth`]).
    truths: Vec<f32>,
    behind_ms: Vec<f32>,
    beside_m: Vec<f32>,
    jolts: u32,
}

/// What one look at a player finds.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub id: u32,
    /// How far they are from this player, in metres: places come more seldom from afar.
    pub away_m: f32,
    /// How far behind they are shown on purpose, and how much of where they are is foreseen, in milliseconds.
    pub delay_ms: u32,
    pub ahead_ms: u32,
    /// From where they are drawn to the last place they gave, in metres.
    pub off_m: f32,
}

/// What the session's state says at the moment of the line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub rtt_ms: Option<u32>,
    pub jitter_ms: Option<u32>,
    /// Places the others sent since they came, and those that never arrived.
    pub expected: u32,
    pub lost: u32,
    /// How often the session's lock was waited for since the last call, and in vain (`lock.rs`).
    pub waits: (u32, u32),
}

/// What a host tells the guests of its streets, lately.
#[derive(Clone, Copy, Debug)]
struct Sent {
    took_us: f32,
    bytes: f32,
    load: f32,
    things: usize,
}

#[derive(Debug, Default)]
pub struct Meter {
    since: Option<Instant>,
    lost_before: (u32, u32),
    cars: Kind,
    people: Kind,
    alive: [usize; 2],
    left_over: u32,
    waits: (u32, u32),
    asked_away: u32,
    hidden: usize,
    sent: Option<Sent>,
    brought: Option<(f32, f32)>,
    gone: VecDeque<(bool, u32, Instant)>,
    /// In the order they came: a player keeps their number for the whole session.
    players: Vec<Player>,
    /// The host's cars, and its aircraft.
    streets: [Street; 2],
}

/// How far the host's vehicles were drawn from where they truly were by then ([`crate::coop::Truth`]).
#[derive(Debug, Default)]
struct Street {
    off_m: Vec<f32>,
    beside_m: Vec<f32>,
    late_ms: Vec<f32>,
    jolts: u32,
    /// The same of those that go, near the player and farther off, and how often these were found out of the title's physics.
    near_m: Vec<f32>,
    near_jolts: u32,
    far_m: Vec<f32>,
    far_out: u32,
}

/// Which of them one is: an aircraft, within 60 m of the player, with a body in the title's physics.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StreetCar {
    pub flies: bool,
    pub near: bool,
    pub in_the_physics: bool,
}
/// The most of them kept for one line.
const STREET_LOOKS: usize = 20_000;

impl Meter {
    pub const fn new() -> Meter {
        const KIND: Kind = Kind { made: 0, again: 0, gone: [0; WHYS] };
        Meter {
            since: None,
            lost_before: (0, 0),
            cars: KIND,
            people: KIND,
            alive: [0; 2],
            left_over: 0,
            waits: (0, 0),
            asked_away: 0,
            hidden: 0,
            sent: None,
            brought: None,
            gone: VecDeque::new(),
            players: Vec::new(),
            streets: [const {
                Street {
                    off_m: Vec::new(),
                    beside_m: Vec::new(),
                    late_ms: Vec::new(),
                    jolts: 0,
                    near_m: Vec::new(),
                    near_jolts: 0,
                    far_m: Vec::new(),
                    far_out: 0,
                }
            }; 2],
        }
    }

    fn kind(&mut self, car: bool) -> &mut Kind {
        if car { &mut self.cars } else { &mut self.people }
    }

    fn made(&mut self, car: bool, id: u32, now: Instant) {
        self.gone.retain(|g| now.saturating_duration_since(g.2) < AGAIN);
        let again = self.gone.iter().any(|g| (g.0, g.1) == (car, id));
        let kind = self.kind(car);
        kind.made += 1;
        kind.again += u32::from(again);
    }

    fn went(&mut self, car: bool, id: u32, why: Why, now: Instant) {
        self.kind(car).gone[why as usize] += 1;
        if self.gone.len() >= GONE_KEPT {
            self.gone.pop_front();
        }
        self.gone.push_back((car, id, now));
    }

    fn player(&mut self, id: u32) -> &mut Player {
        let i = self.players.iter().position(|p| p.id == id).unwrap_or_else(|| {
            self.players.push(Player { id, ..Player::default() });
            self.players.len() - 1
        });
        &mut self.players[i]
    }

    fn heard(&mut self, id: u32, now: Instant) {
        let p = self.player(id);
        if let Some(last) = p.last {
            p.gap = p.gap.max(now.saturating_duration_since(last));
        }
        (p.last, p.heard) = (Some(now), p.heard + 1);
    }

    fn look(&mut self, look: Look) {
        let p = self.player(look.id);
        (p.delay_ms, p.away_m) = (look.delay_ms, look.away_m);
        p.ahead_ms = p.ahead_ms.max(look.ahead_ms);
        if look.off_m.is_finite() && p.off_m.len() < LOOKS {
            p.off_m.push(look.off_m);
        }
    }

    fn truth(&mut self, id: u32, (truths, jolts): (Vec<crate::coop::Truth>, u32)) {
        let p = self.player(id);
        p.jolts += jolts;
        if p.truths.len() < LOOKS {
            p.truths.extend(truths.iter().map(|t| t.off_m));
            p.behind_ms.extend(truths.iter().filter_map(|t| t.behind).map(|b| b.0));
            p.beside_m.extend(truths.iter().filter_map(|t| t.behind).map(|b| b.1));
        }
    }

    fn street(&mut self, which: StreetCar, truths: &[crate::coop::Truth], jolts: u32, late_ms: f32) {
        let s = &mut self.streets[usize::from(which.flies)];
        s.jolts += jolts;
        s.near_jolts += if which.near { jolts } else { 0 };
        if s.off_m.len() < STREET_LOOKS {
            let goes = truths.iter().filter(|t| t.behind.is_some()).map(|t| t.off_m);
            if which.near {
                s.near_m.extend(goes);
            } else {
                let before = s.far_m.len();
                s.far_m.extend(goes);
                s.far_out += if which.in_the_physics { 0 } else { (s.far_m.len() - before) as u32 };
            }
            s.off_m.extend(truths.iter().map(|t| t.off_m));
            s.beside_m.extend(truths.iter().filter_map(|t| t.behind).map(|b| b.1));
            s.late_ms.extend(truths.iter().map(|_| late_ms));
        }
    }

    /// The line, once ten seconds are over. The first call only starts them.
    fn line(&mut self, says: Now, now: Instant) -> Option<String> {
        self.waits = (self.waits.0 + says.waits.0, self.waits.1 + says.waits.1);
        let since = *self.since.get_or_insert(now);
        let took = now.saturating_duration_since(since);
        if took < EVERY {
            return None;
        }
        self.since = Some(now);
        let s = took.as_secs_f32();
        let mut out = String::new();
        let ms = |v: Option<u32>| v.map_or_else(|| "?".to_owned(), |v| v.to_string());
        let (expected, lost) =
            (says.expected.saturating_sub(self.lost_before.0), says.lost.saturating_sub(self.lost_before.1));
        self.lost_before = (says.expected, says.lost);
        let _ = write!(
            out,
            "there and back {} ms (varies by {}), {:.1}% of the places lost",
            ms(says.rtt_ms),
            ms(says.jitter_ms),
            100.0 * lost as f32 / expected.max(1) as f32,
        );
        for (i, p) in self.players.iter_mut().enumerate() {
            if p.heard == 0 && p.off_m.is_empty() {
                continue;
            }
            p.off_m.sort_by(f32::total_cmp);
            let (median, most) =
                (p.off_m.get(p.off_m.len() / 2).copied().unwrap_or(0.0), p.off_m.last().copied().unwrap_or(0.0));
            let _ = write!(
                out,
                "; player {}: {:.0} m away, {:.0} places a second, {} ms at most without one, shown {} ms late, {} ms \
                 foreseen at most, drawn {median:.1} m from the last place ({most:.1} at most), {} jumps",
                i + 1,
                p.away_m,
                p.heard as f32 / s,
                p.gap.as_millis(),
                p.delay_ms,
                p.ahead_ms,
                p.jumps,
            );
            if !p.truths.is_empty() {
                let of = |all: &mut Vec<f32>, part: usize| {
                    all.sort_by(f32::total_cmp);
                    all.get((all.len() * part / 100).min(all.len().saturating_sub(1))).copied().unwrap_or(0.0)
                };
                let _ = write!(
                    out,
                    ", in truth {:.2} m from where they were then ({:.2} one time in twenty, {:.2} at most), {:.0} ms behind \
                     and {:.2} m beside their way, {} jolts",
                    of(&mut p.truths, 50),
                    of(&mut p.truths, 95),
                    of(&mut p.truths, 100),
                    of(&mut p.behind_ms, 50),
                    of(&mut p.beside_m, 95),
                    p.jolts,
                );
            }
            *p = Player { id: p.id, last: p.last, delay_ms: p.delay_ms, away_m: p.away_m, ..Player::default() };
        }
        let kinds = [("cars", self.cars, self.alive[0]), ("people", self.people, self.alive[1])];
        for (name, k, alive) in kinds {
            let [no_word, no_room, all, taken, player, anew] = k.gone;
            let _ = write!(
                out,
                "; the host's {name}: {alive} here, {} made, {} of them within 5 s of going, {} gone (no word {no_word}, \
                 no room {no_room}, all at once {all}, the title's {taken}, a player's {player}, a wreck or dead here alone {anew})",
                k.made,
                k.again,
                no_word + no_room + all + taken + player + anew,
            );
        }
        for (name, s) in ["cars", "aircraft"].into_iter().zip(std::mem::take(&mut self.streets)) {
            let mut s = s;
            if s.off_m.is_empty() {
                continue;
            }
            let of = |all: &mut Vec<f32>, part: usize| {
                all.sort_by(f32::total_cmp);
                all.get((all.len() * part / 100).min(all.len().saturating_sub(1))).copied().unwrap_or(0.0)
            };
            let _ = write!(
                out,
                "; the host's {name} in truth {:.2} m from where they were by then on their way ({:.2} one time in twenty, {:.2} at \
                 most), {:.2} m beside it, shown {:.0} ms late, {} jolts, by {} words",
                of(&mut s.off_m, 50),
                of(&mut s.off_m, 95),
                of(&mut s.off_m, 100),
                of(&mut s.beside_m, 95),
                of(&mut s.late_ms, 50),
                s.jolts,
                s.off_m.len(),
            );
            if s.near_m.len() + s.far_m.len() > 0 {
                let _ = write!(
                    out,
                    " (of those that go, within 60 m {:.2} m, {:.2} one time in twenty, and {} jolts, by {} words; farther off {:.2} m, \
                     {:.2} one time in twenty, by {}, {} of them out of the title's physics)",
                    of(&mut s.near_m, 50),
                    of(&mut s.near_m, 95),
                    s.near_jolts,
                    s.near_m.len(),
                    of(&mut s.far_m, 50),
                    of(&mut s.far_m, 95),
                    s.far_m.len(),
                    s.far_out,
                );
            }
        }
        let _ = write!(
            out,
            "; {} cars without a driver; this game's own streets: {} asked away, {} kept out of sight; the session waited for \
             {} times, {} in vain",
            self.left_over, self.asked_away, self.hidden, self.waits.0, self.waits.1,
        );
        if let Some(s) = self.sent.take() {
            let _ = write!(
                out,
                "; told to the guests: {} things, {:.1} kB a second, {:.2} ms each time, what is far {:.0}% as often as ever",
                s.things,
                s.bytes / 1_000.0,
                s.took_us / 1_000.0,
                s.load * 100.0,
            );
        }
        if let Some((took_us, part)) = self.brought.take() {
            let _ = write!(
                out,
                "; the host's things take {:.2} ms an update here, {:.0}% of the room is said",
                took_us / 1_000.0,
                part * 100.0,
            );
        }
        self.waits = (0, 0);
        (self.cars, self.people) = (Kind::default(), Kind::default());
        self.asked_away = 0;
        Some(out)
    }
}

static METER: Mutex<Meter> = Mutex::new(Meter::new());

fn meter() -> MutexGuard<'static, Meter> {
    METER.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of the host's cars (or passers-by), by the host's number of it, stands here now.
pub fn made(car: bool, id: u32) {
    meter().made(car, id, Instant::now());
}

/// One of them is taken away.
pub fn went(car: bool, id: u32, why: Why) {
    meter().went(car, id, why, Instant::now());
}

/// How many of the host's cars and passers-by stand here.
pub fn alive(cars: usize, people: usize) {
    meter().alive = [cars, people];
}

/// So many of the host's cars that go have no driver here now.
pub fn no_driver(cars: usize) {
    meter().left_over = cars as u32;
}

/// The title is asked to take away `asked` of a guest's own streets; `hidden` are kept out of sight.
pub fn own_streets(asked: usize, hidden: usize) {
    let mut m = meter();
    m.asked_away += asked as u32;
    m.hidden = hidden;
}

/// What a host tells the guests of its streets: how long it takes, how much it is a second, which part of the most is
/// sent, and how many things.
pub fn sent(took_us: f32, bytes: f32, load: f32, things: usize) {
    meter().sent = Some(Sent { took_us, bytes, load, things });
}

/// What a guest's game takes to bring the host's things along, an update, and which part of its room it says.
pub fn brought(took_us: f32, part: f32) {
    meter().brought = Some((took_us, part));
}

/// A place of player `id` came.
pub fn heard(id: u32) {
    meter().heard(id, Instant::now());
}

pub fn look(look: Look) {
    meter().look(look);
}

/// Where player `id` truly was, against where they were drawn, and how often their body was jolted.
pub(crate) fn truth(id: u32, found: (Vec<crate::coop::Truth>, u32)) {
    meter().truth(id, found);
}

/// What was found of the host's cars or its aircraft since the last line, taken: metres off, metres beside, and how late.
#[cfg(test)]
pub(crate) fn street_for_tests(flies: bool) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let s = std::mem::take(&mut meter().streets[usize::from(flies)]);
    (s.off_m, s.beside_m, s.late_ms)
}

/// Where one of the host's vehicles truly was, against where it was drawn, and how often its body was jolted.
pub(crate) fn street(which: StreetCar, truths: &[crate::coop::Truth], jolts: u32, late_ms: f32) {
    meter().street(which, truths, jolts, late_ms);
}

/// Player `id` was put where they are at once, not brought there.
pub fn jump(id: u32) {
    meter().player(id).jumps += 1;
}

/// Says the line when it is time.
pub fn say(says: Now) {
    let line = meter().line(says, Instant::now());
    if let Some(line) = line {
        tracing::info!(target: "leonida_coop::meter", "online, the last 10 s: {line}");
    }
}

/// A session begins or is over: the next one starts anew.
pub fn forget() {
    *meter() = Meter::new();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_every_ten_seconds_says_what_happened_in_them() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut m = Meter::new();
        assert_eq!(m.line(Now::default(), t0), None);
        // A car that goes and is there again three seconds later, and one after seven.
        m.made(true, 7, at(0));
        m.went(true, 7, Why::NoWord, at(1_000));
        m.made(true, 7, at(4_000));
        m.went(true, 8, Why::NoRoom, at(1_000));
        m.made(true, 8, at(8_000));
        // A passer-by has the numbers of cars, and is not one.
        m.made(false, 7, at(1_500));
        for (i, ms) in [0, 40, 80, 400].into_iter().enumerate() {
            m.heard(0xC0FFEE, at(ms));
            let off_m = [0.5, 9.0, 1.0, 0.0][i];
            m.look(Look { id: 0xC0FFEE, away_m: 310.0 + i as f32, delay_ms: 120, ahead_ms: 10 * i as u32, off_m });
        }
        m.alive = [14, 9];
        let says = Now { rtt_ms: Some(42), jitter_ms: None, expected: 200, lost: 3, waits: (2, 1) };
        assert_eq!(m.line(says, at(9_999)), None);
        let line = m.line(says, at(10_000)).expect("the line");
        for part in [
            "there and back 42 ms (varies by ?), 1.5% of the places lost",
            "player 1: 313 m away, 0 places a second, 320 ms at most without one, shown 120 ms late, 30 ms foreseen",
            "drawn 1.0 m from the last place (9.0 at most), 0 jumps",
            "the host's cars: 14 here, 3 made, 1 of them within 5 s of going, 2 gone (no word 1, no room 1,",
            "the host's people: 9 here, 1 made, 0 of them",
            "waited for 4 times, 2 in vain",
        ] {
            assert!(line.contains(part), "{part:?} is not in {line:?}");
        }
        // Whoever reads the log learns no number of a player's or of a thing.
        assert!(!line.contains("c0ffee") && !line.contains(&0xC0FFEE_u32.to_string()), "{line}");
        // The next line counts anew.
        let line = m.line(says, at(20_000)).expect("the next");
        assert!(line.contains("0.0% of the places lost") && line.contains("cars: 14 here, 0 made"), "{line}");
        assert!(!line.contains("player 1"), "nothing was heard of them: {line}");
    }
}
