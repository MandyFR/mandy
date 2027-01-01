//! For the report on a lost card: what there was more of than usual just before (`docs/PC_RENDER.md`).
//!
//! How many textures came in a run, or how much memory went back, says nothing by itself: it depends on the place, the card and how long the game ran. So the last seconds are held against
//! every second before them in the same run. What stays within its habit has hardly to do with the loss; what never was so much is worth a look.
//!
//! The totals are there anyway. They are read as a frame ends, and once a second what each grew by in two seconds is kept.
use std::collections::VecDeque;
use std::fmt::Write;
use std::time::{Duration, Instant};

const EACH: Duration = Duration::from_secs(1);
/// So many of them are kept: an hour's.
const KEPT: usize = 3600;
/// With fewer there is no habit yet.
const FEWEST: usize = 20;

/// What is counted: its name, and in how many parts the report gives it.
pub(super) type Of = (&'static str, u64);

pub(super) struct Unusual<const N: usize> {
    of: [Of; N],
    /// The totals about once a second. The last seconds began with the last but one of them.
    marks: VecDeque<(Instant, [u64; N])>,
    /// How much there was in each two seconds that ended before those began.
    before: VecDeque<[u64; N]>,
    /// The totals as a frame last ended, and when.
    last: Option<(Instant, [u64; N])>,
}

fn grown<const N: usize>(then: &[u64; N], now: &[u64; N]) -> [u64; N] {
    std::array::from_fn(|i| now[i].saturating_sub(then[i]))
}

/// So many parts of it, with a decimal where there are few.
fn in_parts(amount: u64, parts: u64) -> String {
    match amount as f64 / parts as f64 {
        whole if parts == 1 || whole >= 10.0 => format!("{whole:.0}"),
        few => format!("{few:.1}"),
    }
}

impl<const N: usize> Unusual<N> {
    pub(super) const fn new(of: [Of; N]) -> Self {
        Unusual { of, marks: VecDeque::new(), before: VecDeque::new(), last: None }
    }

    /// A frame is over.
    pub(super) fn frame(&mut self, now: Instant, totals: [u64; N]) {
        self.last = Some((now, totals));
        if self.marks.back().is_some_and(|(at, _)| now.saturating_duration_since(*at) < EACH) {
            return;
        }
        self.marks.push_back((now, totals));
        if self.marks.len() > 3 {
            self.before.push_back(grown(&self.marks[0].1, &self.marks[2].1));
            self.marks.pop_front();
            if self.before.len() > KEPT {
                self.before.pop_front();
            }
        }
    }

    /// For the report, with the totals as they are now. What came after the last frame is told apart: the card may have stood for seconds, and nobody knows how long that took.
    ///
    /// Amounts, not rates: the last seconds are one or two, and those before always two, so a burst as large as others before it is not taken for more. One a little larger can go
    /// unnoticed if they are short.
    pub(super) fn told(&self, totals: [u64; N]) -> String {
        let (Some((last, at_last)), Some((from, then))) = (self.last, self.marks.len().checked_sub(2).and_then(|n| self.marks.get(n))) else { return String::new() };
        if self.before.len() < FEWEST {
            return String::new();
        }
        let now = grown(then, &at_last);
        let mut text = format!(
            "; in the last {:.1} s before the last frame ended (and in how many of the {} times two seconds before there was as much, and the most): ",
            last.saturating_duration_since(*from).as_secs_f32(),
            self.before.len()
        );
        for (i, &(name, parts)) in self.of.iter().enumerate() {
            let (as_much, most) = self.before.iter().fold((0, 0), |(n, most), b| (n + usize::from(b[i] >= now[i]), most.max(b[i])));
            let _ = write!(
                text,
                "{}{name} {} ({as_much}, {}){}",
                if i == 0 { "" } else { ", " },
                in_parts(now[i], parts),
                in_parts(most, parts),
                if now[i] > most { " NEVER SO MANY" } else { "" }
            );
        }
        let since = grown(&at_last, &totals);
        let since: Vec<_> = self.of.iter().zip(since).filter(|(_, n)| *n != 0).map(|((name, parts), n)| format!("{name} {}", in_parts(n, *parts))).collect();
        if !since.is_empty() {
            let _ = write!(text, "; and since that frame: {}", since.join(", "));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OF: [Of; 2] = [("textures", 1), ("KiB given back", 1024)];

    /// A run of `tenths` of a second, a frame in each; `grown`: how much the two totals grow in that frame.
    fn run(tenths: u64, grown: impl Fn(u64) -> [u64; 2]) -> (Unusual<2>, [u64; 2]) {
        let (mut u, mut totals, began) = (Unusual::new(OF), [0; 2], Instant::now());
        for frame in 0..tenths {
            let more = grown(frame);
            totals = [totals[0] + more[0], totals[1] + more[1]];
            u.frame(began + Duration::from_millis(frame * 100), totals);
        }
        (u, totals)
    }

    #[test]
    fn what_was_never_so_much_is_named() {
        // Ten textures a second all along, and forty in the last seconds; 2050 bytes in each.
        let (u, totals) = run(600, |frame| [if frame > 580 { 4 } else { 1 }, 205]);
        assert_eq!(
            u.told(totals),
            "; in the last 1.9 s before the last frame ended (and in how many of the 57 times two seconds before there was as much, and the most): textures 76 (0, 20) NEVER SO MANY, \
             KiB given back 3.8 (57, 4.0)"
        );
    }

    /// Wherever in a second the run ends: what comes all along, and a burst like those before it, is no news.
    #[test]
    fn the_habit_is_no_news_and_nothing_is_none_either() {
        for end in 600..640 {
            let (u, totals) = run(end, |frame| [if frame % 100 == 50 || frame + 1 == end { 100 } else { 0 }, 205]);
            assert!(!u.told(totals).contains("NEVER"), "{end}: {}", u.told(totals));
            let (u, totals) = run(end, |frame| [if frame % 100 == 50 { 100 } else if frame + 1 == end { 300 } else { 0 }, 0]);
            let told = u.told(totals);
            assert!(told.contains(") NEVER SO MANY, KiB given back 0.0 (") && told.matches("NEVER").count() == 1, "{end}: {told}");
        }
    }

    /// What came behind the last frame counts for nothing in it, and is told apart.
    #[test]
    fn what_came_since_the_last_frame_is_told_apart() {
        let (u, [textures, bytes]) = run(400, |_| [1, 0]);
        let (then, now) = (u.told([textures, bytes]), u.told([textures + 500, bytes + 512]));
        assert!(!then.contains("since that frame") && !now.contains("NEVER"), "{now}");
        assert_eq!(now, format!("{then}; and since that frame: textures 500, KiB given back 0.5"));
        let (u, totals) = run(400, |_| [1, 100]);
        assert!(u.told([totals[0], totals[1] + 2048]).ends_with("; and since that frame: KiB given back 2.0"));
    }

    #[test]
    fn a_short_run_has_no_habit_and_an_hour_is_kept() {
        assert_eq!((run(200, |_| [1, 0]).0.told([300, 0]), run(0, |_| [0; 2]).0.told([0; 2])), (String::new(), String::new()));
        let (u, _) = run(KEPT as u64 * 10 + 500, |_| [1, 1]);
        assert_eq!((u.before.len(), u.marks.len()), (KEPT, 3));
    }
}
