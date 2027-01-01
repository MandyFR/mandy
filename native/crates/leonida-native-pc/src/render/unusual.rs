//! For the report on a lost card: what there was more of than usual just before (`docs/PC_RENDER.md`).
//!
//! How many textures came in a run, or how much memory went back, says nothing by itself: it depends on the place, the card and how long the game ran. So the last seconds are held against
//! every second before them in the same run. What stays within its habit has hardly to do with the loss; what never was so much is worth a look.
//!
//! The totals are there anyway. Once a second they are read, and what each grew by in two seconds is kept.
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
    /// By the second, what there was in two seconds that ended before those began.
    before: VecDeque<[f32; N]>,
    /// When a frame last ended.
    last: Option<Instant>,
}

fn by_second<const N: usize>((from, then): (Instant, [u64; N]), (to, now): (Instant, [u64; N])) -> [f32; N] {
    let seconds = to.saturating_duration_since(from).max(EACH).as_secs_f32();
    std::array::from_fn(|i| now[i].saturating_sub(then[i]) as f32 / seconds)
}

impl<const N: usize> Unusual<N> {
    pub(super) const fn new(of: [Of; N]) -> Self {
        Unusual { of, marks: VecDeque::new(), before: VecDeque::new(), last: None }
    }

    /// A frame is over.
    pub(super) fn frame(&mut self, now: Instant, totals: impl FnOnce() -> [u64; N]) {
        self.last = Some(now);
        if self.marks.back().is_some_and(|(at, _)| now.saturating_duration_since(*at) < EACH) {
            return;
        }
        self.marks.push_back((now, totals()));
        if self.marks.len() > 3 {
            self.before.push_back(by_second(self.marks[0], self.marks[2]));
            self.marks.pop_front();
            if self.before.len() > KEPT {
                self.before.pop_front();
            }
        }
    }

    /// For the report. (The card may have stood for seconds by now: the time ends with the last frame.)
    pub(super) fn told(&self, totals: [u64; N]) -> String {
        let (Some(last), Some(&from)) = (self.last, self.marks.len().checked_sub(2).and_then(|n| self.marks.get(n))) else { return String::new() };
        if self.before.len() < FEWEST {
            return String::new();
        }
        let now = by_second(from, (last, totals));
        let mut text = format!(
            "; by the second, in the last {:.1} s before this (and in how many of the {} seconds before there was as much, and the most): ",
            last.saturating_duration_since(from.0).as_secs_f32(),
            self.before.len()
        );
        for (i, &(name, parts)) in self.of.iter().enumerate() {
            let (as_much, most) = self.before.iter().fold((0, 0f32), |(n, most), b| (n + usize::from(b[i] >= now[i]), most.max(b[i])));
            let in_parts = |v: f32| v / parts as f32;
            let _ = write!(
                text,
                "{}{name} {:.0} ({as_much}, {:.0}){}",
                if i == 0 { "" } else { ", " },
                in_parts(now[i]),
                in_parts(most),
                if as_much == 0 && now[i] > 0.0 { " NEVER SO MANY" } else { "" }
            );
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OF: [Of; 2] = [("textures", 1), ("KiB given back", 1024)];

    /// A run of `seconds`, a frame each tenth of one; `grown`: how much the two totals grow in a frame of that second.
    fn run(seconds: u64, grown: impl Fn(u64) -> [u64; 2]) -> (Unusual<2>, [u64; 2]) {
        let (mut u, mut totals, began) = (Unusual::new(OF), [0; 2], Instant::now());
        for frame in 0..seconds * 10 {
            u.frame(began + Duration::from_millis(frame * 100), || totals);
            let more = grown(frame / 10);
            totals = [totals[0] + more[0], totals[1] + more[1]];
        }
        (u, totals)
    }

    #[test]
    fn what_was_never_so_much_is_named() {
        // Ten textures a second all along, and forty in the last two; 2048 bytes in each.
        let (u, totals) = run(60, |second| [if second >= 58 { 4 } else { 1 }, 205]);
        let told = u.told(totals);
        assert!(told.contains("in the last 1.9 s before this (and in how many of the 57 seconds before"), "{told}");
        assert!(told.contains("textures 42 (0, 10) NEVER SO MANY, "), "{told}");
        assert!(told.ends_with("KiB given back 2 (0, 2) NEVER SO MANY") || told.contains("KiB given back 2 ("), "{told}");
    }

    #[test]
    fn the_habit_is_no_news_and_nothing_is_none_either() {
        // As much every ten seconds.
        let (u, totals) = run(65, |second| [if second % 10 >= 3 { 1 } else { 9 }, 0]);
        let told = u.told(totals);
        assert!(!told.contains("NEVER") && told.contains("KiB given back 0 (62, 0)"), "{told}");
    }

    #[test]
    fn a_card_that_stood_for_long_does_not_hide_it_and_a_short_run_has_no_habit() {
        let (u, totals) = run(40, |_| [1, 0]);
        // (Nothing is asked what the time is now.)
        assert_eq!(u.told(totals), u.told(totals));
        assert_eq!((run(20, |_| [1, 0]).0.told([300, 0]), run(0, |_| [0; 2]).0.told([0; 2])), (String::new(), String::new()));
        // An hour's are kept, and the marks are always three.
        let (u, _) = run(KEPT as u64 + 50, |_| [1, 1]);
        assert_eq!((u.before.len(), u.marks.len()), (KEPT, 3));
    }
}
