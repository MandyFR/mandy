//! Environment-variable feature flags for GPU CPU-overhead optimizations.
//! Every optimization defaults to ON unless its function says otherwise; set
//! `<FLAG>=0` or `<FLAG>=off` to disable it for A/B testing without rebuilding.

use std::sync::OnceLock;

#[inline]
pub(crate) fn env_bool(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = flag_on(std::env::var_os(var).as_deref());
        tracing::info!(on, "perf: {label} ({var})");
        on
    })
}

/// Whether a flag's value leaves its optimization on: unset, or anything but
/// `0` / `off`. The value is trimmed first: `set LEONIDA_OPT_COPY_BATCH=0 ` in a
/// `.cmd` keeps the space, and the switch must still turn the path off.
fn flag_on(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(str::trim)
        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("off"))
}

/// As [`env_bool`], for an optimization that is off until asked for.
fn env_asked(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = flag_asked(std::env::var_os(var).as_deref());
        tracing::info!(on, "perf: {label} ({var})");
        on
    })
}

/// Whether a flag's value turns on an optimization that is off by default:
/// `1`, `on`, `true` or `yes`, spaces around it left out.
fn flag_asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.and_then(|v| v.to_str()).map(str::trim).is_some_and(|v| {
        ["1", "on", "true", "yes"].iter().any(|on| v.eq_ignore_ascii_case(on))
    })
}

#[inline]
pub(crate) fn fast_heap_tables() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_FAST_HEAP_TABLES", "fast heap table cache")
}

#[inline]
pub(crate) fn opt_copy_batch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_COPY_BATCH", "copy-upload batching & coalescing")
}

#[inline]
pub(crate) fn opt_view_mirror() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_VIEW_MIRROR", "descriptor view mirror fast path")
}

#[inline]
pub(crate) fn opt_list_reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_LIST_REUSE", "command-list reset/recycle fast path")
}

#[inline]
pub(crate) fn opt_release_held() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(
        &ON,
        "LEONIDA_OPT_RELEASE_HELD",
        "non-blocking release_held + bounded COM reaper",
    )
}

/// Whether a mip drain retires its upload buffers once each in one batch and
/// gathers the slots its handles show under one registry lock.
#[inline]
pub(crate) fn opt_mips_batch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_MIPS_BATCH", "deduplicated mip upload retirement and batched slot lookup")
}

/// Whether the pass over the buffer views shaders pick by index keeps its
/// slots and its per-copy spans from pass to pass, skipping unchanged slots.
#[inline]
pub(crate) fn opt_heap_spans() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_HEAP_SPANS", "cached heap buffer view spans")
}

/// Whether the global barriers of one `Barrier` call are deduplicated and the
/// subsumed ones dropped before they reach the host list.
#[inline]
pub(crate) fn opt_barrier_coalesce() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_BARRIER_COALESCE", "deduplicated and subsumed global barriers")
}

/// Whether to install the detour of the title's spinning fence wait on
/// supported builds (`LEONIDA_OPT_FENCE_WAIT`).
pub fn opt_fence_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_FENCE_WAIT", "title fence wait on WaitOnAddress")
}

/// Whether the title's streaming thread waits where it would spin for memory
/// its pool's budget refuses (`LEONIDA_OPT_PAGER_PARK`; off by default: no
/// gain measured).
pub fn opt_pager_park() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_OPT_PAGER_PARK", "title streaming thread waits for refused memory")
}

/// Whether a reset of a recycled title list skips the draw state's second
/// clear when nothing touched the state since it was recycled.
#[inline]
pub(crate) fn opt_recycled_clean() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_RECYCLED_CLEAN", "skip the second clear of an untouched recycled draw state")
}

#[inline]
pub(crate) fn opt_skip_untouched_lists() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(
        &ON,
        "LEONIDA_OPT_SKIP_UNTOUCHED_LISTS",
        "skip submitting untouched title command lists",
    )
}

/// Whether the ray-tracing counts buffer lies in the card's memory where nothing on the CPU
/// reads it (`crate::rt`).
#[inline]
pub(crate) fn opt_rt_counters_card() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_RT_COUNTERS_CARD", "ray-tracing counters in the card's memory")
}

/// `LEONIDA_COPY_EARLY_HEAP`: the fed heap's copies queued before a
/// submission's preparing begins go to the copy queue there, ahead of the
/// rest of its copies, instead of with them near its end: the same copies in
/// the same order on the copy queue, which then has the preparing's time to
/// run them. Off until asked for (`1`).
pub(crate) fn copy_early_heap() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_COPY_EARLY_HEAP", "the fed heap's copies sent at the start of a submission's preparing")
}

/// `LEONIDA_COPY_WAIT_CPU_MS`: before a host queue is told to wait on the
/// card for the copy queue's copies (`Host::behind_copies`), the submitting
/// thread waits for them itself up to this many milliseconds, when the queue
/// has its earlier work still to run; copies done by then need no wait on
/// the card. 0 (the default) or unset: off. At most 8.
pub(crate) fn copy_wait_cpu_ms() -> u32 {
    static MS: OnceLock<u32> = OnceLock::new();
    *MS.get_or_init(|| {
        let ms = ms_asked(std::env::var_os("LEONIDA_COPY_WAIT_CPU_MS").as_deref(), 8);
        tracing::info!(ms, "perf: wait on the CPU for the copy queue's copies before a wait on the card (LEONIDA_COPY_WAIT_CPU_MS)");
        ms
    })
}

/// A whole number of milliseconds from a switch's value, spaces around it
/// left out, at most `max`; 0 for anything else (off).
fn ms_asked(value: Option<&std::ffi::OsStr>, max: u32) -> u32 {
    value
        .and_then(|v| v.to_str())
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map_or(0, |ms| ms.min(max))
}

#[cfg(test)]
mod tests {
    use super::{flag_asked, flag_on, ms_asked};

    #[test]
    fn a_millisecond_switch_is_off_unless_given_a_number_and_is_capped() {
        use std::ffi::OsStr;
        assert_eq!(ms_asked(None, 8), 0);
        assert_eq!(ms_asked(Some(OsStr::new("")), 8), 0);
        assert_eq!(ms_asked(Some(OsStr::new("on")), 8), 0);
        assert_eq!(ms_asked(Some(OsStr::new("-1")), 8), 0);
        assert_eq!(ms_asked(Some(OsStr::new("0")), 8), 0);
        assert_eq!(ms_asked(Some(OsStr::new(" 2 ")), 8), 2);
        assert_eq!(ms_asked(Some(OsStr::new("50")), 8), 8);
    }
    use std::ffi::OsStr;

    #[test]
    fn unset_or_other_values_leave_the_optimization_on() {
        assert!(flag_on(None));
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("on"))));
        assert!(flag_on(Some(OsStr::new(""))));
    }

    #[test]
    fn an_optimization_off_by_default_comes_on_only_when_asked_for() {
        for v in ["1", "on", "ON", "true", "yes", " 1 ", "on\r\n"] {
            assert!(flag_asked(Some(OsStr::new(v))), "{v:?} should turn it on");
        }
        assert!(!flag_asked(None));
        for v in ["", "0", "off", "no", "2"] {
            assert!(!flag_asked(Some(OsStr::new(v))), "{v:?} should leave it off");
        }
    }

    #[test]
    fn zero_or_off_turn_it_off_even_with_spaces() {
        for v in ["0", "off", "OFF", "Off", "0 ", " 0", "off ", "\t0\r\n"] {
            assert!(
                !flag_on(Some(OsStr::new(v))),
                "{v:?} should turn the flag off"
            );
        }
    }
}
