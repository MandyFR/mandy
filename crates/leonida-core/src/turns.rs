//! What a switch that goes on and off by turns gives, found from the frames of one run.
//!
//! Two runs over the same road differ by a frame a second and more. Here a switch is off for [`WINDOW`] frames, on for
//! twice as many, then off again, and each window with it is compared with the one without beside it. Both engines have
//! switches that go so (`leonida_gpu::turns`, and the native one's `engine/turns.rs`).

use std::sync::OnceLock;

/// The frames of a window.
pub const WINDOW: u64 = 64;
/// Those of a window that do not count, at its start.
const SETTLE: u64 = 10;
/// A frame longer than this (ns) is a stall of its own and counts for neither.
const STALL: u64 = 250_000_000;
/// The pairs of windows between two lines.
pub const SAID_EVERY: usize = 8;

/// How many things are compared.
pub const KINDS: usize = 3;

/// Whether window `w` has the switch on.
fn on_in(w: u64) -> bool {
    matches!(w % 4, 1 | 2)
}

/// The windows' sums, and the differences found.
#[derive(Default)]
pub struct Compared {
    began: Option<u64>,
    frames: u64,
    /// The phases' time and the jobs' of the frame going on.
    pub inside: u64,
    window: ([u64; KINDS], u64),
    /// The first window of the pair: whether the switch was on in it, its means.
    first: Option<(bool, [f64; KINDS])>,
    pub pairs: Vec<[(f64, f64); KINDS]>,
}

impl Compared {
    /// A frame begins at `at` (ns), after one whose jobs took `jobs`: whether the switch is on in it, and whether a pair of
    /// windows ended.
    pub fn frame(&mut self, at: u64, jobs: u64) -> (bool, bool) {
        if let Some(began) = self.began.replace(at) {
            let (ended, took) = ((self.frames - 1) % WINDOW, at.saturating_sub(began));
            if ended >= SETTLE && took < STALL {
                for (sum, ns) in self.window.0.iter_mut().zip([took, self.inside, jobs]) {
                    *sum += ns;
                }
                self.window.1 += 1;
            }
        }
        self.inside = 0;
        let mut paired = false;
        if self.frames != 0 && self.frames.is_multiple_of(WINDOW) {
            let w = self.frames / WINDOW - 1;
            let (sums, n) = std::mem::take(&mut self.window);
            let means = (n >= WINDOW / 2).then(|| sums.map(|sum| sum as f64 / n as f64 / 1e6));
            match (w % 2, means) {
                (0, means) => self.first = means.map(|m| (on_in(w), m)),
                (_, Some(second)) => {
                    if let Some((was_on, first)) = self.first.take() {
                        let (without, with) = if was_on { (second, first) } else { (first, second) };
                        self.pairs.push(std::array::from_fn(|k| (without[k], with[k])));
                        paired = true;
                    }
                }
                _ => self.first = None,
            }
        }
        let now = on_in(self.frames / WINDOW);
        self.frames += 1;
        (now, paired)
    }

    /// Of the pairs so far, for kind `k`: the mean without the switch, the mean of the differences, and how far off that
    /// may be (its standard error).
    fn answer(&self, k: usize) -> (f64, f64, f64) {
        let n = self.pairs.len().max(1) as f64;
        let without = self.pairs.iter().map(|p| p[k].0).sum::<f64>() / n;
        let mean = self.pairs.iter().map(|p| p[k].1 - p[k].0).sum::<f64>() / n;
        let spread = self.pairs.iter().map(|p| (p[k].1 - p[k].0 - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
        (without, mean, (spread / n).sqrt())
    }

    /// The pairs so far in words, each kind by its name of `names`.
    pub fn said(&self, names: [&str; KINDS]) -> String {
        let one = |k: usize| {
            let (without, mean, off) = self.answer(k);
            format!("{} {without:.2} ms without, {mean:+.2} with (give or take {off:.2})", names[k])
        };
        std::array::from_fn::<_, KINDS, _>(one).join("; ")
    }
}

/// Nanoseconds since this was first asked.
pub fn now() -> u64 {
    static FROM: OnceLock<std::time::Instant> = OnceLock::new();
    FROM.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames that grow longer all along, 2 ms shorter with the switch, their phases 1 ms: found as they are.
    #[test]
    fn what_a_switch_gives_is_found_in_a_scene_that_grows_heavier() {
        let mut c = Compared::default();
        let (mut at, mut pairs) = (0u64, 0);
        for n in 0..WINDOW * 40 + 1 {
            let (on, paired) = c.frame(at, 100_000_000);
            assert_eq!(on, on_in(n / WINDOW));
            pairs += usize::from(paired);
            c.inside = 20_000_000 + n * 1_000 - u64::from(on) * 1_000_000;
            at += if n % 97 == 50 { 600_000_000 } else { 30_000_000 + n * 2_000 - u64::from(on) * 2_000_000 };
        }
        assert_eq!((pairs, c.pairs.len()), (20, 20));
        let (without, mean, off) = c.answer(0);
        assert!((mean + 2.0).abs() < 0.02 && off < 0.1 && without > 30.0, "{without} {mean} {off}");
        let (_, mean, off) = c.answer(1);
        assert!((mean + 1.0).abs() < 0.02 && off < 0.05, "{mean} {off}");
        let (without, mean, _) = c.answer(2);
        assert_eq!((without.round(), mean), (100.0, 0.0));
    }

    #[test]
    fn a_window_of_stalls_makes_no_pair() {
        let mut c = Compared::default();
        for n in 0..WINDOW * 9 {
            c.frame(n * (STALL + 1), 0);
        }
        assert!(c.pairs.is_empty());
    }
}
