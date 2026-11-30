//! The adapter's memory segments as the graphics kernel counts them
//! (`D3DKMTQueryStatistics`): the size and use of the system-memory
//! (aperture) segments, which DXGI's budgets leave out.
//!
//! On an RX 6700 XT in a 32 GB PC one of them is 2 GB, and it holds the
//! driver's command buffers (1 MB and more for each command list), upload
//! heaps and CPU-cached custom heaps. Sending submissions ahead, the host
//! made lists faster than flights gave them back during the first world
//! load; the segment ran full, the video memory manager could not make a
//! new command list resident, and the device was removed (0x887A0007, with
//! nothing in the air; VIctory-6700XT `FINDINGS-6700XT.md`, klbf-lab #127
//! on an RX 6900 XT; here on an RX 6800 XT, with some 1,270 host lists
//! alive at the loss, relay 2, 2026-11-29). [`tight`] says
//! when to let the flights land first. After kyokyotosh/VIctory-6700XT
//! 018d372 and e3c0703 (GPL-3.0), via PastiiJay/klbf-lab #127.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT,
    D3DKMT_QUERYSTATISTICS_RESULT, D3DKMT_QUERYSTATISTICS_SEGMENT, D3DKMT_QUERYSTATISTICS_TYPE, D3DKMTQueryStatistics,
};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Dxgi::IDXGIAdapter3;

/// A segment: its id, whether it is an aperture (system memory the card
/// maps), its limit and the bytes resident in it (all processes').
#[derive(Clone, Copy, Debug)]
pub(crate) struct Segment {
    pub(crate) id: u32,
    pub(crate) aperture: bool,
    pub(crate) limit: u64,
    pub(crate) resident: u64,
}

fn query(luid: LUID, kind: D3DKMT_QUERYSTATISTICS_TYPE, segment: u32) -> Option<D3DKMT_QUERYSTATISTICS_RESULT> {
    let mut q = D3DKMT_QUERYSTATISTICS { Type: kind, AdapterLuid: luid, ..Default::default() };
    q.Anonymous.QuerySegment = D3DKMT_QUERYSTATISTICS_QUERY_SEGMENT { SegmentId: segment };
    // SAFETY: a plain query that fills `q`.
    unsafe { D3DKMTQueryStatistics(&q) }.is_ok().then_some(q.QueryResult)
}

fn luid(adapter: &IDXGIAdapter3) -> Option<LUID> {
    // SAFETY: a plain query.
    unsafe { adapter.GetDesc1() }.ok().map(|d| d.AdapterLuid)
}

/// The adapter's segments.
pub(crate) fn segments(adapter: &IDXGIAdapter3) -> Vec<Segment> {
    let Some(luid) = luid(adapter) else {
        return Vec::new();
    };
    let Some(info) = query(luid, D3DKMT_QUERYSTATISTICS_ADAPTER, 0) else {
        return Vec::new();
    };
    // SAFETY: the member an adapter query fills.
    let count = unsafe { info.AdapterInformation.NbSegments };
    (0..count)
        .filter_map(|id| {
            let result = query(luid, D3DKMT_QUERYSTATISTICS_SEGMENT, id)?;
            // SAFETY: the member a segment query fills.
            let s = unsafe { result.SegmentInformation };
            Some(Segment { id, aperture: s.Aperture != 0, limit: s.CommitLimit, resident: s.BytesResident })
        })
        .collect()
}

/// Says the segments once, at the start.
pub(crate) fn log(adapter: &IDXGIAdapter3) {
    for s in segments(adapter) {
        tracing::info!(
            id = s.id,
            aperture = s.aperture,
            limit_mb = s.limit >> 20,
            resident_mb = s.resident >> 20,
            "the card's memory segment as the graphics kernel counts it"
        );
    }
}

/// The share of an aperture segment's limit from which it counts as full
/// (`LEONIDA_SEGMENT_TIGHT`, in percent; 80 by default, 0: never).
static TIGHT_PERCENT: LazyLock<u64> =
    LazyLock::new(|| std::env::var("LEONIDA_SEGMENT_TIGHT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(80));

/// How often the segments are looked at, at most.
const LOOK_MS: u64 = 100;

/// Whether a segment holding `resident` bytes of `limit` counts as full:
/// above `percent` of it, and, once it did, until below `percent` less 10
/// points (near the limit the video memory manager pages, and the card
/// waited a second a frame). `percent` 0 and a `limit` of 0 (a segment the
/// kernel gave no size) are never full.
pub(crate) fn is_tight(resident: u64, limit: u64, percent: u64, was_tight: bool) -> bool {
    if percent == 0 || limit == 0 {
        return false;
    }
    let percent = if was_tight { percent.saturating_sub(10) } else { percent };
    u128::from(resident) * 100 > u128::from(limit) * u128::from(percent)
}

/// Whether an aperture segment holds more than [`TIGHT_PERCENT`] of its
/// limit ([`is_tight`]), as of the last look (one every [`LOOK_MS`], by
/// whichever thread asks first). Said in the log when it starts and stops.
pub(crate) fn tight(adapter: &IDXGIAdapter3) -> bool {
    static TIGHT: AtomicBool = AtomicBool::new(false);
    static LOOKED: AtomicU64 = AtomicU64::new(0);
    static LOOKING: Mutex<()> = Mutex::new(());
    let percent = *TIGHT_PERCENT;
    if percent == 0 {
        return false;
    }
    let now = super::now_ms();
    if now >= LOOKED.load(Ordering::Relaxed) + LOOK_MS
        && let Ok(_looking) = LOOKING.try_lock()
    {
        LOOKED.store(now, Ordering::Relaxed);
        let fullest = segments(adapter)
            .into_iter()
            .filter(|s| s.aperture && s.limit > 0)
            .max_by_key(|s| s.resident * 1000 / s.limit);
        let was = TIGHT.load(Ordering::Relaxed);
        let tight = fullest.is_some_and(|s| is_tight(s.resident, s.limit, percent, was));
        if TIGHT.swap(tight, Ordering::Relaxed) != tight
            && let Some(s) = fullest
        {
            tracing::info!(
                tight,
                segment = s.id,
                resident_mb = s.resident >> 20,
                limit_mb = s.limit >> 20,
                "an aperture segment of the card's memory {} {}% of its limit: flights sent ahead {}",
                if tight { "passed" } else { "fell below" },
                if tight { percent } else { percent.saturating_sub(10) },
                if tight { "land as they are sent and idle host lists go" } else { "go on as before" }
            );
        }
    }
    TIGHT.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::is_tight;

    const GB: u64 = 1 << 30;

    #[test]
    fn below_the_percent_is_not_tight() {
        assert!(!is_tight(GB, 2 * GB, 80, false));
        assert!(!is_tight(0, 2 * GB, 80, false));
    }

    #[test]
    fn above_the_percent_is_tight() {
        assert!(is_tight(GB * 17 / 10, 2 * GB, 80, false));
        assert!(is_tight(2 * GB, 2 * GB, 80, true));
        // Exactly at the percent is not above it.
        assert!(!is_tight(80, 100, 80, false));
        assert!(is_tight(81, 100, 80, false));
    }

    /// Between 70 and 80 percent a segment stays full once it was, and does
    /// not become full from below.
    #[test]
    fn it_stays_tight_ten_points_below_the_percent() {
        for resident in [71, 75, 80] {
            assert!(is_tight(resident, 100, 80, true), "{resident}");
            assert!(!is_tight(resident, 100, 80, false) || resident > 80, "{resident}");
        }
        assert!(!is_tight(70, 100, 80, true));
        assert!(!is_tight(50, 100, 80, true));
    }

    #[test]
    fn percent_zero_is_never() {
        assert!(!is_tight(2 * GB, 2 * GB, 0, false));
        assert!(!is_tight(2 * GB, 2 * GB, 0, true));
    }

    #[test]
    fn a_limit_of_zero_is_never() {
        assert!(!is_tight(GB, 0, 80, false));
        assert!(!is_tight(GB, 0, 80, true));
        assert!(!is_tight(0, 0, 80, true));
    }

    #[test]
    fn a_percent_under_ten_does_not_wrap_when_it_was_tight() {
        assert!(is_tight(1, 100, 5, true));
        assert!(!is_tight(0, 100, 5, true));
    }

    #[test]
    fn huge_sizes_do_not_overflow() {
        assert!(is_tight(u64::MAX, u64::MAX / 2, 80, false));
        assert!(!is_tight(u64::MAX / 4, u64::MAX, 80, false));
    }
}
