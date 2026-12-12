//! The CPU time of the calls that make long frames while the title streams
//! (driving, aiming): where the switches `LEONIDA_TEXHEAP_NARROW_SEARCH`,
//! `LEONIDA_TEXHEAP_INFO_CACHE`, `LEONIDA_ASYNC_RESIDENT` and
//! `LEONIDA_MIPS_READ_POOL` act. Each kind sums its calls' time, counts them
//! and keeps the longest, measured with each switch on and off, and the
//! 5 s report says them as one line ([`line`]) and starts again: an A/B of
//! one exe reads the same line in both arms.
//!
//! Two `Instant::now` per call, on calls that run a few hundred times a
//! second at most.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What is timed.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// A placed texture made in a heap of D3D12 Memory Allocator's
    /// (`crate::texheap::texture`: the device's allocation info, the
    /// allocator's search, `CreatePlacedResource`).
    Place = 0,
    /// A read-only committed title texture made (`CreateCommittedResource3`,
    /// and the hand-off to the paging queue with `LEONIDA_ASYNC_RESIDENT`).
    Commit,
    /// A view of such a texture waiting on this thread for its residency
    /// (`crate::pagein::settle`).
    ViewWait,
    /// A submission's queue waits put for textures still paged in
    /// (`crate::pagein::gate`, under the queue's lock).
    Gate,
    /// A mip read's transient buffer made (`crate::mips::read_into`, its
    /// handles' lock included).
    MipRead,
}

const KINDS: usize = 5;
const NAMES: [&str; KINDS] = [
    "placed textures (allocator)",
    "read-only committed textures",
    "views waiting for residency",
    "submissions waiting for residency",
    "mip read buffers",
];

/// Per kind: nanoseconds, calls, the longest call's nanoseconds.
static SUMS: [[AtomicU64; 3]; KINDS] = [const { [const { AtomicU64::new(0) }; 3] }; KINDS];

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
/// longest call; then the switches and what each one's path counted.
fn text(seconds: f64, sums: &[(f64, u64, f64); KINDS], extra: &str) -> String {
    let kinds: Vec<String> = sums
        .iter()
        .zip(NAMES)
        .map(|(&(ms, calls, worst), name)| format!("{name} {ms:.2} ms in {calls} calls, longest {worst:.2} ms"))
        .collect();
    format!("streaming stalls, CPU time over the last {seconds:.1} s: {}; {extra}", kinds.join("; "))
}

/// Logs the line for the window since the last one (the 5 s report), and
/// starts again. Nothing when no call was timed.
pub(crate) fn line(seconds: f64) {
    let sums = take();
    if sums.iter().all(|&(_, calls, _)| calls == 0) {
        return;
    }
    let (hits, asked) = crate::texheap::info_counts();
    let [enqueued, refused, view_waits, queue_waits] = crate::pagein::counts();
    let [reused, made] = crate::mips::read_pool_counts();
    let on = |b: bool| if b { "on" } else { "off" };
    let extra = format!(
        "switches: narrow search {}, info cache {} ({hits} answers kept, {asked} asked), async residency {} \
         ({enqueued} enqueued, {refused} refused, {view_waits} views waited, {queue_waits} queue waits), mip read pool \
         {} ({reused} blocks reused, {made} made)",
        on(crate::perf_flags::texheap_narrow_search()),
        on(crate::perf_flags::texheap_info_cache()),
        on(crate::perf_flags::async_resident()),
        on(crate::perf_flags::mips_read_pool()),
    );
    tracing::info!("{}", text(seconds, &sums, &extra));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window sums its calls, keeps the longest and starts again from 0.
    #[test]
    fn a_window_sums_its_calls_and_keeps_the_longest() {
        // (Other tests of the crate may time calls meanwhile: only the
        // view-wait kind is used here, which none of them reach.)
        let _ = take();
        add(Kind::ViewWait, Duration::from_micros(1500));
        add(Kind::ViewWait, Duration::from_micros(500));
        add(Kind::ViewWait, Duration::from_micros(4000));
        let sums = take();
        let (ms, calls, worst) = sums[Kind::ViewWait as usize];
        assert_eq!(calls, 3);
        assert!((ms - 6.0).abs() < 1e-9, "{ms}");
        assert!((worst - 4.0).abs() < 1e-9, "{worst}");
        assert_eq!(take()[Kind::ViewWait as usize].1, 0);
        let line = text(5.0, &sums, "x");
        assert!(line.contains("views waiting for residency 6.00 ms in 3 calls, longest 4.00 ms"), "{line}");
    }
}
