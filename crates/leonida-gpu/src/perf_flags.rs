//! Environment-variable feature flags for GPU CPU-overhead optimizations.
//! Every optimization but those that say otherwise defaults to ON; set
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

/// Whether a flag's value turns on an optimization that is off by default:
/// `1` / `on`, trimmed as above.
fn flag_asked(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(str::trim)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("on"))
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

/// Whether the copies ahead of a submission are recorded by a thread of
/// ours (`LEONIDA_OPT_HEAP_COPY_THREAD`). Off by default until measured.
pub(crate) fn opt_heap_copy_thread() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = flag_asked(std::env::var_os("LEONIDA_OPT_HEAP_COPY_THREAD").as_deref());
        tracing::info!(on, "perf: the heap's copies on a thread of ours (LEONIDA_OPT_HEAP_COPY_THREAD)");
        on
    })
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

/// Whether to install the detour of the title's spinning fence wait on
/// supported builds (`LEONIDA_OPT_FENCE_WAIT`).
pub fn opt_fence_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_FENCE_WAIT", "title fence wait on WaitOnAddress")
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

#[cfg(test)]
mod tests {
    use super::{flag_asked, flag_on};
    use std::ffi::OsStr;

    #[test]
    fn unset_or_other_values_leave_the_optimization_on() {
        assert!(flag_on(None));
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("on"))));
        assert!(flag_on(Some(OsStr::new(""))));
    }

    #[test]
    fn an_optimization_off_by_default_is_asked_for() {
        for v in ["1", "on", "ON", " 1 "] {
            assert!(flag_asked(Some(OsStr::new(v))), "{v:?} should turn the flag on");
        }
        assert!(!flag_asked(None));
        for v in ["", "0", "off", "yes please"] {
            assert!(!flag_asked(Some(OsStr::new(v))), "{v:?} should leave the flag off");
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
