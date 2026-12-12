//! The CPU time of the walks, creations and waits behind the long frames
//! of a zoom (aiming): where the switches `LEONIDA_STREAM_HISTORY`,
//! `LEONIDA_SHADOW_SLABS` and `LEONIDA_DESCRIPTOR_READ_PARK` act. Each kind
//! sums its calls' time, counts them and keeps the longest, with each
//! switch on and off, and the 5 s report says them as one line ([`line`])
//! and starts again: an A/B of one exe reads the same line in both arms.
//!
//! Two `Instant::now` per timed call: heap passes (once a frame at most),
//! host copy buffers made (a few hundred a second at most), and descriptor
//! reads only when they had to read again for a write under way.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What is timed.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// A heap pass over every buffer slot of a heap (`crate::draw`'s pass
    /// over the buffer views shaders pick by index): its first, or one
    /// after the logs of releases or copy changes lost entries.
    WholePass = 0,
    /// A heap pass over only the slots something named since the last one.
    NamedPass,
    /// The buffer of a host copy of a buffer object, a title buffer or a
    /// loose window made (`crate::shadow`; placed or committed).
    CopyBuffer,
    /// A descriptor record read that waited for a write under way in its
    /// stripe (`crate::descriptor::read_record`).
    RecordWait,
}

const KINDS: usize = 4;
const NAMES: [&str; KINDS] = [
    "whole heap passes",
    "named heap passes",
    "host copy buffers made",
    "descriptor reads waiting for a writer",
];

/// Per kind: nanoseconds, calls, the longest call's nanoseconds.
static SUMS: [[AtomicU64; 3]; KINDS] = [const { [const { AtomicU64::new(0) }; 3] }; KINDS];

/// Event counts said beside the times ([`Count`]).
static COUNTS: [AtomicU64; COUNT_KINDS] = [const { AtomicU64::new(0) }; COUNT_KINDS];

/// What is counted.
#[derive(Clone, Copy)]
pub(crate) enum Count {
    /// A heap pass, not a heap's first, that looked at every slot because
    /// a log no longer had what it asked for.
    HistoryLost = 0,
    /// Host copy buffers placed in a shared heap (`crate::ownedslab`).
    Placed,
    /// Host copy buffers committed on their own.
    Committed,
    /// Descriptor readers that slept on their stripe's word.
    Parked,
}

const COUNT_KINDS: usize = 4;

/// Adds one call of `kind` that took `took`.
pub(crate) fn add(kind: Kind, took: Duration) {
    let ns = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
    let s = &SUMS[kind as usize];
    s[0].fetch_add(ns, Relaxed);
    s[1].fetch_add(1, Relaxed);
    s[2].fetch_max(ns, Relaxed);
}

/// Times `f` as one call of `kind`.
pub(crate) fn timed<R>(kind: Kind, f: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let r = f();
    add(kind, start.elapsed());
    r
}

/// Counts one `what`.
pub(crate) fn count(what: Count) {
    COUNTS[what as usize].fetch_add(1, Relaxed);
}

/// The sums since the last take, per kind (ms, calls, longest ms), taken
/// back to 0.
fn take() -> [(f64, u64, f64); KINDS] {
    std::array::from_fn(|k| {
        let s = &SUMS[k];
        let ns = s[0].swap(0, Relaxed);
        let calls = s[1].swap(0, Relaxed);
        let worst = s[2].swap(0, Relaxed);
        (ns as f64 / 1e6, calls, worst as f64 / 1e6)
    })
}

/// The line: per kind its milliseconds over the window, calls and the
/// longest call; then the switches and the counts.
fn text(seconds: f64, sums: &[(f64, u64, f64); KINDS], extra: &str) -> String {
    let kinds: Vec<String> = sums
        .iter()
        .zip(NAMES)
        .map(|(&(ms, calls, worst), name)| format!("{name} {ms:.2} ms in {calls} calls, longest {worst:.2} ms"))
        .collect();
    format!("zoom stalls, CPU time over the last {seconds:.1} s: {}; {extra}", kinds.join("; "))
}

/// Logs the line for the window since the last one (the 5 s report), and
/// starts again. Nothing when no call was timed.
pub(crate) fn line(seconds: f64) {
    let sums = take();
    let [lost, placed, committed, parked] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    if sums.iter().all(|&(_, calls, _)| calls == 0) {
        return;
    }
    let on = |b: bool| if b { "on" } else { "off" };
    let extra = format!(
        "switches: stream history {} ({lost} whole passes for lost entries), shadow slabs {} ({placed} placed, \
         {committed} committed), read park {} ({parked} readers parked)",
        on(crate::perf_flags::stream_history()),
        on(crate::perf_flags::shadow_slabs()),
        on(crate::perf_flags::descriptor_read_park()),
    );
    tracing::info!("{}", text(seconds, &sums, &extra));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window sums its calls, keeps the longest and starts again from 0.
    #[test]
    fn a_window_sums_its_calls_and_keeps_the_longest() {
        // (Only the whole-pass kind is used here, which no other test of
        // the crate reaches.)
        let _ = take();
        add(Kind::WholePass, Duration::from_micros(1500));
        add(Kind::WholePass, Duration::from_micros(500));
        add(Kind::WholePass, Duration::from_micros(4000));
        let sums = take();
        let (ms, calls, worst) = sums[Kind::WholePass as usize];
        assert_eq!(calls, 3);
        assert!((ms - 6.0).abs() < 1e-9, "{ms}");
        assert!((worst - 4.0).abs() < 1e-9, "{worst}");
        assert_eq!(take()[Kind::WholePass as usize].1, 0);
        let line = text(5.0, &sums, "x");
        assert!(line.contains("whole heap passes 6.00 ms in 3 calls, longest 4.00 ms"), "{line}");
    }
}
