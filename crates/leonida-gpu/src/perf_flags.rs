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

/// Whether the test process's environment asks for the switch `var` that
/// is off by default: what its function must answer. For the tests that
/// pin a path without the switch, which run with it too when it is set.
#[cfg(test)]
pub(crate) fn asked_in_env(var: &str) -> bool {
    flag_asked(std::env::var_os(var).as_deref())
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

/// Whether D3D12 Memory Allocator's search of a heap of the placed
/// textures' pools walks only its free lists that can hold the texture
/// (`LEONIDA_TEXHEAP_NARROW_SEARCH`, `d3d12ma/D3D12MemAlloc.cpp`; off by
/// default). The same piece is found: only lists that cannot hold it are
/// left out.
pub(crate) fn texheap_narrow_search() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_TEXHEAP_NARROW_SEARCH", "placed textures' heap search narrowed to the lists that fit")
}

/// Whether the device's answer to `GetResourceAllocationInfo` for a placed
/// texture's description is kept and given again, and the texture's bytes
/// taken from its placing instead of asked a second time
/// (`LEONIDA_TEXHEAP_INFO_CACHE`, `d3d12ma/shim.cpp`; off by default).
pub(crate) fn texheap_info_cache() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_TEXHEAP_INFO_CACHE", "placed textures' allocation info kept by description")
}

/// Whether a read-only committed title texture is made not resident and
/// handed to the paging queue, the host queues waiting for it on the card
/// (`LEONIDA_ASYNC_RESIDENT`, `crate::pagein`; off by default).
pub(crate) fn async_resident() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_ASYNC_RESIDENT", "read-only title textures made resident by the paging queue")
}

/// Whether the mip reads' transient buffers are blocks of power-of-two
/// classes kept for later reads, not zeroed, made before the handles' lock
/// (`LEONIDA_MIPS_READ_POOL`, `crate::mips`; off by default). The bytes no
/// storage request brought are zeroed once all have landed.
pub fn mips_read_pool() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_MIPS_READ_POOL", "mip read buffers kept and reused")
}

/// Whether the logs of ended views and of host copy changes keep 262,144
/// entries each instead of 16,384 and 4,096, read by direct index
/// (`LEONIDA_STREAM_HISTORY`, `crate::descriptor::history_window`; off by
/// default). A burst of releases that overflowed the short logs made the
/// next heap pass look at every slot of the heap.
pub(crate) fn stream_history() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_STREAM_HISTORY", "long logs of ended views and copy changes")
}

/// Whether the host copies of buffer objects and of title buffers up to
/// 1 MiB are placed in 16 MiB heaps shared by many instead of each being
/// committed on its own (`LEONIDA_SHADOW_SLABS`, `crate::ownedslab`; off by
/// default).
pub(crate) fn shadow_slabs() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_SHADOW_SLABS", "small host copies placed in shared heaps")
}

/// Whether descriptor record readers use 4,096 hashed stripes and sleep on
/// the stripe's word (`WaitOnAddress`) after 32 spins, instead of 64 stripes
/// and 2,048 spins then 1 ms sleeps (`LEONIDA_DESCRIPTOR_READ_PARK`,
/// `crate::descriptor::read_record`; off by default).
pub(crate) fn descriptor_read_park() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_DESCRIPTOR_READ_PARK", "descriptor readers on 4,096 stripes, parked on the writer")
}

#[cfg(test)]
mod tests {
    use super::{flag_asked, flag_on};
    use std::ffi::OsStr;

    /// The seven stutter switches of `docs/environment-variables.md` ("The
    /// stutter switches: promote or remove"), with their variables.
    const STUTTER_SWITCHES: [(&str, fn() -> bool); 7] = [
        (
            "LEONIDA_TEXHEAP_NARROW_SEARCH",
            super::texheap_narrow_search,
        ),
        ("LEONIDA_TEXHEAP_INFO_CACHE", super::texheap_info_cache),
        ("LEONIDA_ASYNC_RESIDENT", super::async_resident),
        ("LEONIDA_MIPS_READ_POOL", super::mips_read_pool),
        ("LEONIDA_STREAM_HISTORY", super::stream_history),
        ("LEONIDA_SHADOW_SLABS", super::shadow_slabs),
        ("LEONIDA_DESCRIPTOR_READ_PARK", super::descriptor_read_park),
    ];

    /// In this process, each stutter switch answers what its variable asks:
    /// with none set (as in CI) every one is off, so the other tests run
    /// the paths without them. A switch always on fails here; one read from
    /// another variable is caught by the next test.
    #[test]
    fn the_stutter_switches_answer_what_their_variables_ask() {
        for (var, on) in STUTTER_SWITCHES {
            assert_eq!(on(), super::asked_in_env(var), "{var}");
        }
    }

    /// Each stutter switch is read from its own variable and from no other:
    /// a process of this test binary with that variable alone set to `1`
    /// (the six others removed) sees that switch on and the six others off,
    /// and one with none set sees all seven off. A process each, since a
    /// switch is read once per process ([`stutter_switch_states`]).
    #[test]
    fn each_stutter_switch_is_read_from_its_own_variable_only() {
        let states = |only: Option<&str>| -> String {
            let exe = std::env::current_exe().expect("the test binary");
            let mut child = std::process::Command::new(exe);
            child.args([
                "--exact",
                "perf_flags::tests::stutter_switch_states",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ]);
            for (var, _) in STUTTER_SWITCHES {
                child.env_remove(var);
            }
            if let Some(var) = only {
                child.env(var, "1");
            }
            let out = child.output().expect("the test binary runs");
            let said = String::from_utf8_lossy(&out.stderr);
            said.lines()
                .find_map(|l| l.split_once("stutter switches: "))
                .map(|(_, s)| s.chars().take_while(|c| matches!(c, '0' | '1')).collect())
                .unwrap_or_else(|| panic!("no states from the child process ({only:?}): {said}"))
        };
        assert_eq!(states(None), "0000000", "none set");
        for (i, (var, _)) in STUTTER_SWITCHES.into_iter().enumerate() {
            let want: String = (0..STUTTER_SWITCHES.len())
                .map(|j| if j == i { '1' } else { '0' })
                .collect();
            assert_eq!(states(Some(var)), want, "{var} alone set");
        }
    }

    /// Says on stderr the stutter switches as this process reads them, `1`
    /// for on, in the order of [`STUTTER_SWITCHES`]: the child process of
    /// [`each_stutter_switch_is_read_from_its_own_variable_only`].
    #[test]
    #[ignore = "run in a process of its own by each_stutter_switch_is_read_from_its_own_variable_only"]
    fn stutter_switch_states() {
        let states: String = STUTTER_SWITCHES
            .iter()
            .map(|(_, on)| if on() { '1' } else { '0' })
            .collect();
        eprintln!("stutter switches: {states}");
    }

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
