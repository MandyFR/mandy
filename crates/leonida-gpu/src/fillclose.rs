//! Fills of table constant views done at the list's close, on the thread
//! that records it, instead of by the submitting thread at submission.
//! A fill the close does not take stays a step of the submission.
//!
//! A table's constant view reads its bytes from the list's scratch memory,
//! filled from title memory (`draw.rs` `table_constants`). A fill whose
//! source lies in the transient pool, the one reservation labelled GPU
//! execute-read (`crate::regions::in_execute_read`), is done when the
//! title closes the list (`HostList::close`, at the title's Close or at a
//! cut): the GPU never writes that memory, so no title copy, shader or
//! flight changes it and no step of a submission orders against it; its
//! pages are reused only once the GPU passed the submission that released
//! them; the title's upload functions write a range before they bind it;
//! and what the title hands its callers to write is written by the
//! recording context before it closes the list (the premise; the check
//! below counts it).

#[cfg(feature = "diagnostics")]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Since the last report: fills done at a close and their bytes, their
/// microseconds summed over threads, the closes that did any; fills left
/// to the submission with the source outside the transient pool, and the
/// bytes of those left; fills held for a
/// close that the submission did (no close came); the check's fills
/// compared, different and their bytes that differ.
#[cfg(feature = "diagnostics")]
static COUNTS: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

#[cfg(feature = "diagnostics")]
mod at {
    pub(super) const DONE: usize = 0;
    pub(super) const DONE_BYTES: usize = 1;
    pub(super) const DONE_US: usize = 2;
    pub(super) const CLOSES: usize = 3;
    pub(super) const LEFT_ELSEWHERE: usize = 4;
    pub(super) const LEFT: usize = 5;
    pub(super) const LEFT_BYTES: usize = 6;
    pub(super) const UNCLOSED: usize = 7;
    pub(super) const COMPARED: usize = 8;
    pub(super) const DIFFERENT: usize = 9;
    pub(super) const DIFFERENT_BYTES: usize = 10;
}

#[cfg(feature = "diagnostics")]
fn add(i: usize, n: u64) {
    COUNTS[i].fetch_add(n, Relaxed);
}

/// `LEONIDA_FILL_PREFETCH=1` (off by default, read once): while the held
/// fills run ([`AtClose::run`]), the source of the fill [`PREFETCH_AHEAD`]
/// places further on is asked into the processor's cache
/// (`crate::safecopy::prefetch`), so its bytes are on their way while the
/// fills before it copy. The same bytes are copied to the same places, in
/// the same order: only when they reach the cache changes.
fn prefetch_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_FILL_PREFETCH");
        tracing::info!(on, "fills of table constant views at the close: sources asked ahead (LEONIDA_FILL_PREFETCH)");
        on
    })
}

/// How many fills ahead a source is asked for: enough to cover a load from
/// memory (some hundred nanoseconds) behind copies of a few hundred bytes,
/// few enough that the lines are still there when their copy comes.
const PREFETCH_AHEAD: usize = 6;

/// Since the last [`timed`] line, in every build: the runs of held fills,
/// the fills, their nanoseconds summed over threads, and the fills whose
/// source was asked ahead (with [`prefetch_on`]).
static TIMES: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];
/// Milliseconds since [`clock`]'s start at which the next line is due.
static NEXT_LINE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(LINE_EVERY_MS);
/// The least time between two lines.
const LINE_EVERY_MS: u64 = 60_000;

fn clock() -> std::time::Instant {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *START.get_or_init(std::time::Instant::now)
}

/// Counts a run of `fills` held fills that took `took` (`asked`: with their
/// sources asked ahead), and says the counts at INFO once a minute at most,
/// on or off, so that both sides of an A/B read the same line.
fn timed(fills: usize, asked: bool, took: std::time::Duration) {
    use std::sync::atomic::Ordering::Relaxed;
    let ns = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
    TIMES[0].fetch_add(1, Relaxed);
    TIMES[1].fetch_add(fills as u64, Relaxed);
    TIMES[2].fetch_add(ns, Relaxed);
    if asked {
        TIMES[3].fetch_add(fills as u64, Relaxed);
    }
    let now = u64::try_from(clock().elapsed().as_millis()).unwrap_or(u64::MAX);
    let due = NEXT_LINE_MS.load(Relaxed);
    if now < due || NEXT_LINE_MS.compare_exchange(due, now + LINE_EVERY_MS, Relaxed, Relaxed).is_err() {
        return;
    }
    let [runs, fills, ns, ahead] = [0, 1, 2, 3].map(|i| TIMES[i].swap(0, Relaxed));
    if fills == 0 {
        return;
    }
    let (us_per_fill, ns_per_fill) = per_fill(ns, fills);
    tracing::info!(
        prefetch = prefetch_on(),
        runs,
        fills,
        asked_ahead = ahead,
        ms = ns / 1_000_000,
        ns_per_fill,
        "fills of table constant views at the close since the last line: the time summed over the recording \
         threads, {us_per_fill:.3} us a fill (LEONIDA_FILL_PREFETCH)"
    );
}

/// The time of a fill, in microseconds and whole nanoseconds, from the
/// nanoseconds of `fills` fills (0 for none).
fn per_fill(ns: u64, fills: u64) -> (f64, u64) {
    if fills == 0 { (0.0, 0) } else { (ns as f64 / fills as f64 / 1e3, ns / fills) }
}

/// A list's fills held for its close: (destination in its scratch memory,
/// source in title memory, bytes); with the check, the bytes each copied
/// and where they are kept.
#[derive(Default)]
pub(crate) struct AtClose {
    fills: Vec<(usize, usize, usize)>,
    #[cfg(feature = "diagnostics")]
    kept: Vec<u8>,
    /// (source, bytes, offset in `kept`).
    #[cfg(feature = "diagnostics")]
    copied: Vec<(usize, usize, usize)>,
}

impl AtClose {
    /// Whether a fill of `len` bytes from `src` (made by `from`) is held for
    /// the close, then held; else it stays a step of the submission.
    pub(crate) fn hold(&mut self, dst: usize, src: usize, len: usize, from: crate::host::StepFrom) -> bool {
        if from != crate::host::StepFrom::FillTable {
            return false;
        }
        if !crate::regions::in_execute_read(src, len) {
            #[cfg(feature = "diagnostics")]
            {
                add(at::LEFT_ELSEWHERE, 1);
                add(at::LEFT, 1);
                add(at::LEFT_BYTES, len as u64);
            }
            return false;
        }
        self.fills.push((dst, src, len));
        true
    }

    /// The held fills, done now on this thread: at the list's close, or
    /// (`closed` false) by the submission for a list that came to it
    /// without one.
    pub(crate) fn run(&mut self, closed: bool) {
        if self.fills.is_empty() {
            return;
        }
        self.run_ahead(closed, if prefetch_on() { PREFETCH_AHEAD } else { 0 });
    }

    /// [`Self::run`], each source asked `ahead` fills before its copy (0:
    /// none asked).
    fn run_ahead(&mut self, closed: bool, ahead: usize) {
        let _zone = leonida_tracy::zone!("list: fills of table constant views at the close");
        let started = std::time::Instant::now();
        for &(_, src, len) in self.fills.iter().take(ahead) {
            crate::safecopy::prefetch(src as *const u8, len);
        }
        for (i, &(dst, src, len)) in self.fills.iter().enumerate() {
            if ahead != 0
                && let Some(&(_, next, next_len)) = self.fills.get(i + ahead)
            {
                crate::safecopy::prefetch(next as *const u8, next_len);
            }
            // Its source in place where views the runtime mapped show it
            // (`crate::safecopy::read`), as the step at submission reads it.
            let read = crate::safecopy::step();
            // With the check, the bytes are kept for [`Self::check`].
            #[cfg(feature = "diagnostics")]
            {
                let offset = self.kept.len();
                self.kept.resize(offset + len, 0);
                crate::host::copy_mapped(self.kept[offset..].as_mut_ptr(), src as *const u8, len, false);
                // SAFETY: `dst` is `len` bytes of the list's scratch memory,
                // which it holds until its reset; `kept` is ours.
                unsafe { std::ptr::copy_nonoverlapping(self.kept[offset..].as_ptr(), dst as *mut u8, len) };
                self.copied.push((src, len, offset));
            }
            #[cfg(not(feature = "diagnostics"))]
            crate::host::copy_mapped(dst as *mut u8, src as *const u8, len, false);
            #[cfg(feature = "diagnostics")]
            crate::safecopy::count_step(crate::host::StepFrom::FillTable, read.how(), len);
            drop(read);
            #[cfg(feature = "diagnostics")]
            add(if closed { at::DONE_BYTES } else { at::LEFT_BYTES }, len as u64);
        }
        #[cfg(feature = "diagnostics")]
        {
            let n = self.fills.len() as u64;
            if closed {
                add(at::DONE, n);
                add(at::CLOSES, 1);
                add(at::DONE_US, started.elapsed().as_micros() as u64);
            } else {
                add(at::UNCLOSED, n);
                add(at::LEFT, n);
            }
        }
        #[cfg(not(feature = "diagnostics"))]
        let _ = closed;
        timed(self.fills.len(), ahead != 0, started.elapsed());
        self.fills.clear();
    }

    /// Diagnostics builds, at the list's submission: each fill's bytes, kept
    /// at the close, against its source now, which the fill at submission
    /// would copy.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn check(&mut self) {
        if self.copied.is_empty() {
            return;
        }
        static SAID: AtomicU64 = AtomicU64::new(0);
        let mut now: Vec<u8> = Vec::new();
        for &(src, len, offset) in &self.copied {
            now.clear();
            now.resize(len, 0);
            // Read as the fill at submission reads it.
            let read = crate::safecopy::step();
            crate::host::copy_mapped(now.as_mut_ptr(), src as *const u8, len, false);
            drop(read);
            add(at::COMPARED, 1);
            let then = &self.kept[offset..offset + len];
            if then != now.as_slice() {
                let differ = then.iter().zip(&now).filter(|(a, b)| a != b).count();
                let first = then.iter().zip(&now).position(|(a, b)| a != b).unwrap_or(0);
                add(at::DIFFERENT, 1);
                add(at::DIFFERENT_BYTES, differ as u64);
                if SAID.fetch_add(1, Relaxed) < 16 {
                    tracing::warn!(
                        "fills of table constant views: one filled at its list's close differs from its source at \
                         submission: {src:#x}+{len:#x}, {differ} bytes, the first at +{first:#x} ({}) (the first 16)",
                        crate::regions::describe(crate::regions::base_of(src))
                    );
                }
            }
        }
        self.kept.clear();
        self.copied.clear();
    }

    /// Whether no fill is held.
    pub(crate) fn is_empty(&self) -> bool {
        self.fills.is_empty()
    }

    /// At the list's reset.
    pub(crate) fn reuse(&mut self) {
        use crate::host::Reuse;
        self.fills.reuse();
        #[cfg(feature = "diagnostics")]
        {
            self.kept.reuse();
            self.copied.reuse();
        }
    }
}

/// Diagnostics: the report's line, per frame.
#[cfg(feature = "diagnostics")]
pub(crate) fn line(frames: f64) {
    let c: Vec<f64> = COUNTS.iter().map(|c| c.swap(0, Relaxed) as f64).collect();
    let f = |i: usize| c[i] / frames;
    if f(at::DONE) + f(at::LEFT) == 0.0 {
        return;
    }
    let check = format!(
        "; check: {:.0} compared with their source at submission, {:.1} different ({:.0} bytes)",
        f(at::COMPARED),
        f(at::DIFFERENT),
        f(at::DIFFERENT_BYTES)
    );
    tracing::debug!(
        "  fills of table constant views per frame: {:.0} done at their list's close ({:.2} MB, {:.2} ms summed over the \
         recording threads, at {:.0} closes); {:.0} left to the submission ({:.2} MB): {:.0} with the source \
         outside the transient pool, {:.0} held for a close that did not come{check}",
        f(at::DONE),
        f(at::DONE_BYTES) / 1e6,
        f(at::DONE_US) / 1e3,
        f(at::CLOSES),
        f(at::LEFT),
        f(at::LEFT_BYTES) / 1e6,
        f(at::LEFT_ELSEWHERE),
        f(at::UNCLOSED),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fills of `lens` bytes from one source buffer into one destination,
    /// run `ahead` fills ahead; the destination afterwards.
    fn filled(lens: &[usize], ahead: usize) -> (Vec<u8>, Vec<u8>) {
        let total: usize = lens.iter().sum();
        let src: Vec<u8> = (0..total).map(|i| (i * 7 + 3) as u8).collect();
        let mut dst = vec![0u8; total];
        let mut at = AtClose::default();
        let mut offset = 0;
        for &len in lens {
            at.fills.push((dst.as_mut_ptr() as usize + offset, src.as_ptr() as usize + offset, len));
            offset += len;
        }
        at.run_ahead(true, ahead);
        assert!(at.is_empty(), "the fills are done and let go");
        (src, dst)
    }

    #[test]
    fn asking_ahead_copies_the_same_bytes_to_the_same_places() {
        let many: Vec<usize> = (0..40).map(|i| [256, 64, 1024, 4096 + 16, 1, 300][i % 6]).collect();
        for lens in [&[256usize][..], &[256, 512, 64][..], &many[..]] {
            for ahead in [0, 1, PREFETCH_AHEAD, 64] {
                let (src, dst) = filled(lens, ahead);
                assert_eq!(src, dst, "{} fills, {ahead} ahead", lens.len());
            }
        }
    }

    #[test]
    fn a_fill_is_timed_by_its_whole_nanoseconds() {
        assert_eq!(per_fill(0, 0), (0.0, 0), "no fills: nothing divided");
        assert_eq!(per_fill(3_000, 2), (1.5, 1_500));
        assert_eq!(per_fill(1, 3).1, 0);
    }

    #[test]
    fn the_switch_is_off_unless_asked() {
        // (the process's environment does not set it for the tests)
        if std::env::var_os("LEONIDA_FILL_PREFETCH").is_none() {
            assert!(!prefetch_on());
        }
    }
}
