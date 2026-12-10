//! Environment-variable feature flags for GPU CPU-overhead optimizations.
//! Every optimization defaults to ON; set `<FLAG>=0`, `off`, `false` or `no`
//! to disable it for A/B testing without rebuilding.

use std::sync::OnceLock;

#[inline]
pub(crate) fn env_bool(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = flag_on(std::env::var_os(var).as_deref());
        tracing::info!(on, "perf: {label} ({var})");
        on
    })
}

/// The values that turn a flag off.
const OFF_WORDS: [&str; 4] = ["0", "off", "false", "no"];

/// Whether a flag's value leaves its optimization on: unset, or anything but
/// `0` / `off` / `false` / `no` (any case), the off words of
/// `leonida_core::switch`. The value is trimmed first: `set LEONIDA_OPT_COPY_BATCH=0 ` in a
/// `.cmd` keeps the space, and the switch must still turn the path off.
fn flag_on(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(str::trim)
        .is_none_or(|v| !OFF_WORDS.iter().any(|w| v.eq_ignore_ascii_case(w)))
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

/// Whether the heap buffer pass claims its frame before taking its lock, so
/// that a same-frame sibling recorder returns at once instead of waiting.
#[inline]
pub(crate) fn opt_heap_claim() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_HEAP_CLAIM", "heap buffer pass frame claimed before its lock")
}

/// Whether a card-copy sweep (`shadow::card_dirty`) trusts the lock-free
/// dirty and sent hints to skip clean cards, or the whole sweep when none is
/// set.
#[inline]
pub(crate) fn opt_card_dirty_fast() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_CARD_DIRTY_FAST", "lock-free card_dirty fast path")
}

/// Whether a reset command allocator goes back to the thread that made it
/// instead of a pool every thread shares.
#[inline]
pub(crate) fn opt_allocator_affinity() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "LEONIDA_OPT_ALLOCATOR_AFFINITY", "reset command allocators kept by their thread")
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
    use super::flag_on;
    use std::ffi::OsStr;

    #[test]
    fn unset_or_other_values_leave_the_optimization_on() {
        assert!(flag_on(None));
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("on"))));
        assert!(flag_on(Some(OsStr::new(""))));
        assert!(flag_on(Some(OsStr::new("true"))));
        assert!(flag_on(Some(OsStr::new("yes"))));
        assert!(flag_on(Some(OsStr::new("nope"))));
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
