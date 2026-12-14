//! The CPU time of the calls that make long frames while the title streams
//! (driving, aiming) or zooms: where the switches
//! `LEONIDA_TEXHEAP_NARROW_SEARCH`, `LEONIDA_TEXHEAP_INFO_CACHE`,
//! `LEONIDA_ASYNC_RESIDENT`, `LEONIDA_MIPS_READ_POOL` (the streaming kinds)
//! and `LEONIDA_STREAM_HISTORY`, `LEONIDA_SHADOW_SLABS`,
//! `LEONIDA_DESCRIPTOR_READ_PARK` (the zoom kinds) act. Each kind sums its
//! calls' time, counts them and keeps the longest, measured with each switch
//! on and off, and the 5 s report ([`line`]) says each family as one line,
//! `streaming stalls` and `zoom stalls`, and starts again: an A/B of one exe
//! reads the same lines in both arms.
//!
//! **Cost with every switch off.** The paths are the same, but not to the
//! instruction: a timed call takes two `Instant::now` (a
//! `QueryPerformanceCounter` each, tens of nanoseconds) and three relaxed
//! atomic adds, a counted event one. The calls timed run a few hundred
//! times a second at most (textures and host copy buffers made, mip reads,
//! residency waits), once a frame at most (heap passes, which already took
//! their start time), or only after a wait (a descriptor read takes the
//! time only when it had to read again for a write under way; a read that
//! met no write does nothing more than before). A family's line is said
//! only when one of its calls was timed.

use std::ops::Range;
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
    /// A heap pass over every buffer slot of a heap (`crate::draw`'s pass
    /// over the buffer views shaders pick by index): its first, or one
    /// after the logs of releases or copy changes lost entries.
    WholePass,
    /// A heap pass over only the slots something named since the last one.
    NamedPass,
    /// The buffer of a host copy of a buffer object, a title buffer or a
    /// loose window made (`crate::shadow`; placed or committed).
    CopyBuffer,
    /// A descriptor record read that waited for a write under way in its
    /// stripe (`crate::descriptor::read_record`).
    RecordWait,
}

const KINDS: usize = 9;
const NAMES: [&str; KINDS] = [
    "placed textures (allocator)",
    "read-only committed textures",
    "views waiting for residency",
    "submissions waiting for residency",
    "mip read buffers",
    "whole heap passes",
    "named heap passes",
    "host copy buffers made",
    "descriptor reads waiting for a writer",
];

/// The kinds of the `streaming stalls` line.
const STREAMING: Range<usize> = Kind::Place as usize..Kind::WholePass as usize;
/// The kinds of the `zoom stalls` line.
const ZOOM: Range<usize> = Kind::WholePass as usize..KINDS;

/// Per kind: nanoseconds, calls, the longest call's nanoseconds.
static SUMS: [[AtomicU64; 3]; KINDS] = [const { [const { AtomicU64::new(0) }; 3] }; KINDS];

/// What is counted, said beside the zoom kinds' times.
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
static COUNTS: [AtomicU64; COUNT_KINDS] = [const { AtomicU64::new(0) }; COUNT_KINDS];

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

/// One family's line, `label` first: per kind of `kinds` its milliseconds
/// over the window, calls and the longest call; then the switches and
/// their counts. `None` when none of its calls was timed.
fn text(label: &str, kinds: Range<usize>, seconds: f64, sums: &[(f64, u64, f64); KINDS], extra: &str) -> Option<String> {
    if sums[kinds.clone()].iter().all(|&(_, calls, _)| calls == 0) {
        return None;
    }
    let said: Vec<String> = sums[kinds.clone()]
        .iter()
        .zip(&NAMES[kinds])
        .map(|(&(ms, calls, worst), name)| format!("{name} {ms:.2} ms in {calls} calls, longest {worst:.2} ms"))
        .collect();
    Some(format!("{label}, CPU time over the last {seconds:.1} s: {}; {extra}", said.join("; ")))
}

/// Logs the lines for the window since the last one (the 5 s report), and
/// starts again: `streaming stalls`, then `zoom stalls`, each only when one
/// of its calls was timed.
pub(crate) fn line(seconds: f64) {
    let sums = take();
    let [lost, placed, committed, parked] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    let on = |b: bool| if b { "on" } else { "off" };
    if sums[STREAMING].iter().any(|&(_, calls, _)| calls != 0) {
        let (hits, asked) = crate::texheap::info_counts();
        let [enqueued, refused, view_waits, queue_waits] = crate::pagein::counts();
        let [reused, made] = crate::mips::read_pool_counts();
        let extra = format!(
            "switches: narrow search {}, info cache {} ({hits} answers kept, {asked} asked), async residency {} \
             ({enqueued} enqueued, {refused} refused, {view_waits} views waited, {queue_waits} queue waits), mip read \
             pool {} ({reused} blocks reused, {made} made)",
            on(crate::perf_flags::texheap_narrow_search()),
            on(crate::perf_flags::texheap_info_cache()),
            on(crate::perf_flags::async_resident()),
            on(crate::perf_flags::mips_read_pool()),
        );
        if let Some(text) = text("streaming stalls", STREAMING, seconds, &sums, &extra) {
            tracing::info!("{text}");
        }
    }
    // The slabs' own counts, taken every window; said with the switch on.
    let slab_counts = crate::ownedslab::counts_line();
    let slabs = if crate::perf_flags::shadow_slabs() {
        format!("; ranges placed again {}; {slab_counts}", on(crate::perf_flags::shadow_slab_reuse()))
    } else {
        String::new()
    };
    let extra = format!(
        "switches: stream history {} ({lost} whole passes for lost entries), shadow slabs {} ({placed} placed, \
         {committed} committed{slabs}), read park {} ({parked} readers parked)",
        on(crate::perf_flags::stream_history()),
        on(crate::perf_flags::shadow_slabs()),
        on(crate::perf_flags::descriptor_read_park()),
    );
    if let Some(text) = text("zoom stalls", ZOOM, seconds, &sums, &extra) {
        tracing::info!("{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window sums its calls, keeps the longest and starts again from 0;
    /// each family's line says only its own kinds, and nothing when none of
    /// them was timed.
    #[test]
    fn a_window_sums_its_calls_and_keeps_the_longest() {
        // (Other tests of the crate may time calls meanwhile: only the
        // view-wait and whole-pass kinds are used here, which none of them
        // reach. One test, so no other test takes these sums meanwhile.)
        let _ = take();
        for kind in [Kind::ViewWait, Kind::WholePass] {
            add(kind, Duration::from_micros(1500));
            add(kind, Duration::from_micros(500));
            add(kind, Duration::from_micros(4000));
        }
        let sums = take();
        for kind in [Kind::ViewWait, Kind::WholePass] {
            let (ms, calls, worst) = sums[kind as usize];
            assert_eq!(calls, 3);
            assert!((ms - 6.0).abs() < 1e-9, "{ms}");
            assert!((worst - 4.0).abs() < 1e-9, "{worst}");
        }
        let again = take();
        assert_eq!(again[Kind::ViewWait as usize].1, 0);
        assert_eq!(again[Kind::WholePass as usize].1, 0);
        let streaming = text("streaming stalls", STREAMING, 5.0, &sums, "x").unwrap();
        assert!(streaming.starts_with("streaming stalls, CPU time over the last 5.0 s: "), "{streaming}");
        assert!(streaming.contains("views waiting for residency 6.00 ms in 3 calls, longest 4.00 ms"), "{streaming}");
        assert!(!streaming.contains("heap passes"), "{streaming}");
        let zoom = text("zoom stalls", ZOOM, 5.0, &sums, "x").unwrap();
        assert!(zoom.contains("whole heap passes 6.00 ms in 3 calls, longest 4.00 ms"), "{zoom}");
        assert!(!zoom.contains("residency"), "{zoom}");
        let mut only_zoom = sums;
        only_zoom[Kind::ViewWait as usize] = (0.0, 0, 0.0);
        assert!(text("streaming stalls", STREAMING, 5.0, &only_zoom, "x").is_none());
    }
}
