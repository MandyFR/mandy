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

/// As [`env_default_on`], for an optimization whose default depends on the
/// PC: `default` where the variable is unset or empty.
fn env_default(cell: &OnceLock<bool>, var: &str, label: &str, default: impl FnOnce() -> bool) -> bool {
    *cell.get_or_init(|| said_or(var, label, default))
}

/// [`env_default`] without a cell: for a switch asked once.
fn said_or(var: &str, label: &str, default: impl FnOnce() -> bool) -> bool {
    let (said, set) = default_on(var);
    let on = if set { said } else { default() };
    tracing::info!(on, source = source(set), "perf: {label} ({var})");
    on
}

/// As [`env_bool`], for an optimization measured useful and on by default
/// that `0`, `off`, `false` or `no` turns off. The line says whether its
/// state is the default or was set.
fn env_default_on(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let (on, set) = default_on(var);
        tracing::info!(on, source = source(set), "perf: {label} ({var})");
        on
    })
}

/// A switch that is on by default, read from the environment: whether it is
/// on, and whether the variable was set (not unset nor empty). Read again at
/// each call: a caller caches it.
pub(crate) fn default_on(var: &str) -> (bool, bool) {
    default_on_value(std::env::var_os(var).as_deref())
}

/// A switch that is off by default, read from the environment: whether
/// its variable asks for it (`1`, `on`, `true` or `yes`). Read again at
/// each call (the tests' look at a switch).
#[cfg(test)]
pub(crate) fn asked(var: &str) -> bool {
    flag_asked(std::env::var_os(var).as_deref())
}

/// What the log line says of a switch's state: `default` or `set`.
pub(crate) fn source(set: bool) -> &'static str {
    if set { "set" } else { "default" }
}

/// [`default_on`] of a value already read: unset or empty (spaces aside)
/// is the default, on; `0`, `off`, `false` or `no` turn it off; anything
/// else leaves it on.
fn default_on_value(value: Option<&std::ffi::OsStr>) -> (bool, bool) {
    let Some(raw) = value else { return (true, false) };
    let said = raw.to_string_lossy();
    let said = said.trim();
    if said.is_empty() {
        return (true, false);
    }
    (!["0", "off", "false", "no"].iter().any(|off| said.eq_ignore_ascii_case(off)), true)
}

/// Whether a flag's value turns on an optimization that is off by default:
/// `1`, `on`, `true` or `yes`, spaces around it left out.
fn flag_asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.and_then(|v| v.to_str()).map(str::trim).is_some_and(|v| {
        ["1", "on", "true", "yes"].iter().any(|on| v.eq_ignore_ascii_case(on))
    })
}

/// Whether the commit of an allocation in the title's write-combined heap is
/// made outside the live allocations' lock (`LEONIDA_WC_DEMAND_FAST`, on by
/// default, `0` turns it off).
#[inline]
pub(crate) fn wc_demand_fast() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(
        &ON,
        "LEONIDA_WC_DEMAND_FAST",
        "write-combined heap commit made outside the live lock",
    )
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

/// Whether the pieces' and the fed heap's copies queued before a submission
/// began go to the copy queue at its head, its fence signalled behind them,
/// instead of once the submission's lists are prepared
/// (`LEONIDA_COPY_EARLY`, `Host::copy_early`; off by default until measured
/// in game, `1` turns it on). Only with [`opt_copy_batch`]. Adapted from a
/// GPL-3.0 port (see docs/credits.md).
pub(crate) fn copy_early() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_COPY_EARLY", "copies queued before a submission sent at its head")
}

/// Whether the log of host copy changes is a ring read without a lock and a
/// view heap's dynamic slots are taken from an atomic bitmap, instead of a
/// mutex each (`LEONIDA_DESC_FAST`, `descriptor::desc_fast`; on by default, `0`
/// turns it off). Read once: the choice holds for the run. Ported from a
/// GPL-3.0 port (see docs/credits.md).
pub(crate) fn desc_fast() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_DESC_FAST", "descriptor change log and dynamic slots without a lock")
}

/// Whether the reads of title memory in place (`crate::safecopy`) use an AVX2
/// copy for every length in place of `rep movsb` (`LEONIDA_GUEST_READ_FAST`; on
/// by default, `0` turns it off). Read once. Ported from a GPL-3.0 port (see
/// docs/credits.md).
pub(crate) fn guest_read_fast() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_GUEST_READ_FAST", "title memory read in place by an AVX2 copy")
}

/// Whether the device's prebuild sizes of a ray tracing structure are kept by
/// the shape of its inputs and given again for the same shape without asking
/// the driver (`LEONIDA_RT_PREBUILD_MEMO`, `crate::rt` `opt`; on by default,
/// `0` turns it off). Adapted from a GPL-3.0 port (see docs/credits.md).
pub(crate) fn rt_prebuild_memo() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RT_PREBUILD_MEMO", "ray tracing prebuild sizes kept by the inputs' shape")
}

/// Whether ray tracing reads a call's build descriptions, a structure's 24-byte
/// inputs and a geometry's 56-byte description from title memory in one read
/// each instead of one read a field (`LEONIDA_RT_ONE_READ`, `crate::rt` `opt`;
/// on by default, `0` turns it off). Adapted from a GPL-3.0 port (see
/// docs/credits.md).
pub(crate) fn rt_one_read() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RT_ONE_READ", "ray tracing descriptions read in one read each")
}

/// Whether ray tracing's reads of title memory try the copy in place with
/// the vectored handler's backstop (`crate::safecopy::copy_in_place`; a guard
/// page fails the read with its guard put back) before the kernel
/// (`LEONIDA_RT_FAST_READ`, `crate::rt`; off by default until measured in
/// game, `1` turns it on). Adapted from a GPL-3.0 port (see
/// docs/credits.md).
pub(crate) fn rt_fast_read() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_RT_FAST_READ", "ray tracing reads of title memory in place first")
}

/// Whether an announcement of the fed graphics heap writes its bytes into
/// upload memory after it has let the feed's lock go, having reserved the
/// memory and queued the copy under it, so that the title's threads no
/// longer wait for each other's copies; each send to the copy queue then
/// waits for the writes reserved before it (`LEONIDA_FED_STAGE_UNLOCKED`,
/// `crate::heapfeed`; off by default until measured in game, `1` turns it
/// on). Only where the heap is fed by copies, and not with the heap check.
/// Adapted from a GPL-3.0-or-later port (see docs/credits.md).
pub(crate) fn fed_stage_unlocked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_FED_STAGE_UNLOCKED", "the fed heap's copies written into upload memory outside the feed's lock")
}

/// Whether, where the fed graphics heap is written in place, each host
/// submission waits ahead of its lists for the writes in place that began
/// before it, and for their store fence (`LEONIDA_FED_INPLACE_WAIT`,
/// `crate::heapfeed::before_lists`; off by default until measured in game,
/// `1` turns it on). Only with [`fed_inplace`] in force. Adapted from a
/// GPL-3.0-or-later port (see docs/credits.md).
pub(crate) fn fed_inplace_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_FED_INPLACE_WAIT", "host submissions wait for the fed heap's writes in place that began before them")
}

/// Whether, where the fed graphics heap is written in place, an
/// announcement writes its bytes with no lock of the feed's, each thread at
/// once, counted in flight so that a host submission and a change of the
/// card's own ranges wait for it (`LEONIDA_FED_INPLACE_UNLOCKED`,
/// `crate::heapfeed`; off by default until measured in game, `1` turns it
/// on). Only with [`fed_inplace`] in force and without the heap check; it
/// brings [`fed_inplace_wait`] with it. Adapted from a GPL-3.0-or-later
/// port (see docs/credits.md).
pub(crate) fn fed_inplace_unlocked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_FED_INPLACE_UNLOCKED", "the fed heap's writes in place made outside the feed's lock")
}

/// Whether, where the fed graphics heap is written in place, the ranges an
/// enqueue of the title's lists announces are written as one batch shared
/// between the enqueueing thread and helper threads, all landed and fenced
/// before the enqueue goes on (`LEONIDA_FED_INPLACE_HELPERS`,
/// `crate::heapfeed::written_all`; `LEONIDA_FED_INPLACE_HELPER_THREADS`
/// helpers, 2 unless set, 8 at most; on by default, `0` turns it off). Only
/// with [`fed_inplace`] in force and without the heap check; it brings
/// [`fed_inplace_unlocked`] and [`fed_inplace_wait`] with it. Adapted from a
/// GPL-3.0-or-later port (see docs/credits.md).
pub(crate) fn fed_inplace_helpers() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_FED_INPLACE_HELPERS", "the enqueue's in-place writes of the fed heap shared with helper threads")
}

/// Whether, where the fed graphics heap is written in place, its bytes go into
/// the card buffer by a copy of 32-byte moves, 128 bytes a turn, the
/// destination on a 32-byte line, instead of one string-move instruction
/// (`LEONIDA_FED_INPLACE_AVX2`, `crate::safecopy::copy_known_wide`; on by
/// default, `0` turns it off). Only with [`fed_inplace`] in force and a
/// processor with AVX2. Adapted from a GPL-3.0-or-later port (see
/// docs/credits.md).
pub(crate) fn fed_inplace_avx2() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_FED_INPLACE_AVX2", "the fed heap's writes in place by the wide AVX2 copy")
}

/// Whether the fed graphics heap's card buffer is made in card memory the CPU
/// maps and written in place at the title's announcements, with no upload
/// memory, no copy-queue copy and no wait for one (`LEONIDA_FED_INPLACE`,
/// `crate::heapfeed`, `Shadow::fed_copy`; on by default, `0` turns it off).
/// Where the host cannot (`crate::cardwrite::route`), the heap is fed by copies
/// as before. The idea is from two GPL-3.0-or-later ports (see
/// docs/credits.md); written anew here.
pub(crate) fn fed_inplace() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_FED_INPLACE", "the fed graphics heap written in place in card memory the CPU maps")
}

/// Whether the host copies of buffer objects and of taken buffers (no readback
/// object's) are made in card memory the CPU maps and written in place at the
/// title's events, with no upload memory and no copy-queue copy
/// (`LEONIDA_HOSTCOPY_INPLACE`, `crate::shadow`; on by default, `0` turns it
/// off); with [`hostcopy_inplace_async`] (off by default) the bus writer's
/// thread writes them instead, after the event and before the next
/// submission's lists. 1 GiB alive at most, and only with room on the card;
/// otherwise copies as before. The idea is from the same two ports as
/// [`fed_inplace`]'s (see docs/credits.md); written anew here.
pub(crate) fn hostcopy_inplace() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_HOSTCOPY_INPLACE", "buffer objects' and taken buffers' copies written in place in card memory the CPU maps")
}

/// Whether host copies written in place ([`hostcopy_inplace`]) are written
/// by the bus writer's thread (`LEONIDA_HOSTCOPY_INPLACE_ASYNC`,
/// `crate::buswrite`): a close or a first use pushes a job and goes on, the
/// writer reads the title's bytes when it gets to it, and each host
/// submission waits, before its lists go, for every job pushed before it.
/// Off by default, `1` turns it on: the title's threads spend less time on
/// closes (the writer's thread takes that work); measured 0.5 to 1.8 %
/// slower where the card limits the frame at the reference setting, faster
/// only on an RTX 3090 at a 1280x720 render (docs/environment-variables.md).
/// Nothing without [`hostcopy_inplace`]. Diagnostics builds write at
/// the title's events all the same (their check hashes the bytes there)
/// and do not read the switch (`crate::shadow`'s `host_copy_writer`).
pub(crate) fn hostcopy_inplace_async() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_HOSTCOPY_INPLACE_ASYNC", "host copies written in place by the bus writer's thread, not at the title's events")
}

/// Whether a host submission waits for the bus writer where its lists are
/// sent (`LEONIDA_BUSWRITE_WAIT_AT_SEND`, `crate::buswrite`), not before it
/// prepares them, and its own uploads are pushed to the writer; off by
/// default, nothing without [`hostcopy_inplace_async`]. [`buswrite_gpu_wait`]
/// waits there too: this switch, with that one at `0`, is its arm with the
/// waits on the CPU.
pub(crate) fn buswrite_wait_at_send() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_BUSWRITE_WAIT_AT_SEND", "host submissions wait for the bus writer where their lists are sent")
}

/// Whether host queues wait for the bus writer on a fence it signals
/// (`LEONIDA_BUSWRITE_GPU_WAIT`, `crate::buswrite`), where host submissions
/// would wait for it at their sends, instead of the submitting thread on
/// the CPU. On by default wherever the writer is, `0` turns it off;
/// nothing without [`hostcopy_inplace`] and [`hostcopy_inplace_async`],
/// never in diagnostics builds (`Host::create`).
pub(crate) fn buswrite_gpu_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_BUSWRITE_GPU_WAIT", "host queues wait for the bus writer on its fence")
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
/// supported builds (`LEONIDA_OPT_FENCE_WAIT`; off by default, `1` turns it
/// on: the settings measured for version 2.1.0 leave the title's own wait).
pub fn opt_fence_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_OPT_FENCE_WAIT", "title fence wait on WaitOnAddress")
}

/// Whether the title's streaming thread waits where it would spin for memory
/// its pool's budget refuses (`LEONIDA_OPT_PAGER_PARK`; on by default, `0`
/// turns it off).
pub fn opt_pager_park() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_OPT_PAGER_PARK", "title streaming thread waits for refused memory")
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

/// Whether D3D12 Memory Allocator's search of a heap of the placed textures'
/// pools walks only its free lists that can hold the texture
/// (`LEONIDA_TEXHEAP_NARROW_SEARCH`, `d3d12ma/D3D12MemAlloc.cpp`; on by
/// default, `0` turns it off). The same piece is found: only lists that cannot
/// hold it are left out.
pub(crate) fn texheap_narrow_search() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TEXHEAP_NARROW_SEARCH", "placed textures' heap search narrowed to the lists that fit")
}

/// Whether the device's answer to `GetResourceAllocationInfo` for a placed
/// texture's description is kept and given again, and the texture's bytes
/// taken from its placing instead of asked a second time
/// (`LEONIDA_TEXHEAP_INFO_CACHE`, `d3d12ma/shim.cpp`; on by default, `0`
/// turns it off).
pub(crate) fn texheap_info_cache() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TEXHEAP_INFO_CACHE", "placed textures' allocation info kept by description")
}

/// Whether a read-only committed title texture is made not resident and
/// handed to the paging queue, the host queues waiting for it on the card
/// (`LEONIDA_ASYNC_RESIDENT`, `crate::pagein`; on by default, `0` turns it
/// off).
pub(crate) fn async_resident() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_ASYNC_RESIDENT", "read-only title textures made resident by the paging queue")
}

/// Whether the mip reads' transient buffers are blocks of power-of-two classes
/// kept for later reads, not zeroed, made before the handles' lock
/// (`LEONIDA_MIPS_READ_POOL`, `crate::mips`; on by default, `0` turns it off).
/// The bytes no storage request brought are zeroed once all have landed.
pub fn mips_read_pool() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_READ_POOL", "mip read buffers kept and reused")
}

/// Whether a placed texture view whose making settled everything (a streamed
/// texture's, taken by address) is noted ready for the list's later reads
/// (`LEONIDA_PLACED_READY`, `crate::draw` `Steady::Kept`; on by default, `0`
/// turns it off: such an entry is walked again at every bind).
pub(crate) fn placed_ready() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_PLACED_READY", "streamed textures' table entries not walked again at every bind")
}

/// Whether a list answers a texture use it noted last, and a copy it already
/// holds, from its own short tables with no lock (`LEONIDA_LIST_LATELY`,
/// `crate::host` `HostList::uses` and `hold_copy`; on by default, `0` turns
/// it off: 8 places for the held copies, none for the uses).
pub(crate) fn list_lately() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_LIST_LATELY", "a list's last texture uses and held copies answered with no lock")
}

/// How a shortcut whose answer can be checked runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Short {
    Off,
    On,
    /// Taken, and the long way gone as well: a difference is said as an error.
    Check,
}

/// [`Short`] of a variable's value: `1`, `on`, `true`, `yes`; `check`; off
/// for anything else.
fn short_of(value: Option<&str>) -> Short {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes") => Short::On,
        Some("check") => Short::Check,
        _ => Short::Off,
    }
}

fn short(cell: &OnceLock<Short>, var: &str, label: &str) -> Short {
    *cell.get_or_init(|| {
        let mode = short_of(std::env::var(var).ok().as_deref());
        tracing::info!(?mode, "perf: {label} ({var})");
        mode
    })
}

/// Whether a list answers a pipeline it bound lately from its own short table
/// (`LEONIDA_PIPELINE_LATELY`, `crate::host` `HostList::binds_pipeline`; off).
pub(crate) fn pipeline_lately() -> Short {
    static ON: OnceLock<Short> = OnceLock::new();
    short(&ON, "LEONIDA_PIPELINE_LATELY", "a list's pipeline bound lately not noted again")
}

/// Whether a bind looks for the entries of a table its program takes as a
/// slot only where the program has any (`LEONIDA_SLOT_VIEWS_ASKED`,
/// `crate::draw` `slot_views`; off).
pub(crate) fn slot_views_asked() -> Short {
    static ON: OnceLock<Short> = OnceLock::new();
    short(&ON, "LEONIDA_SLOT_VIEWS_ASKED", "a table's entries taken as slots looked for only where a program has some")
}

/// A shortcut checked ([`Short::Check`]) answered as the long way, or not: the
/// first 16 differences of `var` are said, and how many were checked at each
/// doubling from 65,536 on.
pub(crate) fn checked(var: &str, counts: &[std::sync::atomic::AtomicU64; 2], same: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    let n = counts[0].fetch_add(1, Relaxed) + 1;
    let wrong = if same { counts[1].load(Relaxed) } else { counts[1].fetch_add(1, Relaxed) + 1 };
    if !same && wrong <= 16 {
        tracing::error!(n, "{var}=check: the shortcut answered otherwise than the long way");
    }
    if n >= 1 << 16 && n.is_power_of_two() {
        tracing::info!("{var}=check: {n} answers checked, {wrong} different");
    }
}

/// Whether the logs of ended views and of host copy changes keep 262,144
/// entries each instead of 16,384 and 4,096, read by direct index
/// (`LEONIDA_STREAM_HISTORY`, `crate::descriptor::history_window`; on by
/// default, `0` turns it off). A burst of releases that overflowed the short
/// logs made the next heap pass look at every slot of the heap.
pub(crate) fn stream_history() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_STREAM_HISTORY", "long logs of ended views and copy changes")
}

/// Whether the host copies of buffer objects and of title buffers up to
/// 1 MiB are placed in 16 MiB heaps shared by many instead of each being
/// committed on its own (`LEONIDA_SHADOW_SLABS`, `crate::ownedslab`; on by
/// default, `0` turns it off).
pub(crate) fn shadow_slabs() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SHADOW_SLABS", "small host copies placed in shared heaps")
}

/// Whether a copy on the card waits for the shader writes ahead of it with a
/// global barrier that names the writes and the copy
/// (`LEONIDA_COPY_SOURCE_BARRIER`, `crate::barriers::Wait::CopyBefore` and
/// `Wait::CardCopyBefore`; on by default, `0` turns it off: 2.0.5's waits).
/// Those order nothing on NVIDIA (a legacy UAV barrier, ALL / COMMON to
/// COPY / COMMON): on an RTX 3090 and an RTX 4070 Laptop nearly every such
/// copy read a counter before the atomic writes of the dispatch ahead.
pub(crate) fn copy_source_barrier() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_COPY_SOURCE_BARRIER", "copies on the card wait for shader writes to their source")
}

/// Whether the range of a small host copy in a shared heap is placed again
/// once its buffer is destroyed and the card done with it, instead of
/// never: the copies the CPU maps (zeroed on the CPU) and the buffer
/// objects' copies in the card's memory (their first upload sends the
/// whole range, tail zeroed); never the copies of memory the GPU owns
/// (`LEONIDA_SHADOW_SLAB_REUSE`, `crate::ownedslab`; on by default, `0`
/// turns it off). Only with [`shadow_slabs`].
pub(crate) fn shadow_slab_reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SHADOW_SLAB_REUSE", "ranges of small host copies placed again")
}

/// Whether the card's memory for placed buffers and chunks comes from heaps by
/// use, small ones on a small card, instead of one pool of 128 MiB heaps
/// (`LEONIDA_CARD_HEAP_KINDS`, `crate::heaps`; on by default, `0` turns it
/// off).
pub(crate) fn card_heap_kinds() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_CARD_HEAP_KINDS", "the card's heaps of placed buffers by use")
}

/// Whether the small host copies in the card's memory go to heaps of 4 MiB
/// (8 on a large card) whose freed ranges are cleared by the card and placed
/// again (`LEONIDA_COPY_SLAB_REUSE`, `crate::copyslab`; off by default).
pub(crate) fn copy_slab_reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_COPY_SLAB_REUSE", "small heaps of host copies, ranges cleared by the card and placed again")
}

/// Whether the lists' scratch chunks no list holds are bounded at 32 MiB on a
/// tight card (64 on others) and given back when cold
/// (`LEONIDA_BIND_SPARE_TRIM`, `crate::host::coldspare`; on by default, `0`
/// turns it off).
pub(crate) fn bind_spare_trim() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_BIND_SPARE_TRIM", "scratch chunks no list holds given back when cold")
}

/// Whether the prebuilt bottom levels are compacted into ranges of their
/// compacted size once the card has built them
/// (`LEONIDA_RT_COMPACT_PREBUILT`, `crate::rt`; `0` turns it off, `1` on).
/// On by default on NVIDIA cards only: it was measured on no other, and one
/// report elsewhere names a lost device on the Radeon RX 9000 series.
pub(crate) fn rt_compact_prebuilt() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default(
        &ON,
        "LEONIDA_RT_COMPACT_PREBUILT",
        "prebuilt ray-tracing structures compacted",
        leonida_shader::emit::host_nvidia,
    )
}

/// Whether the cached table of bottom levels goes once obsolete for a second or
/// two (`LEONIDA_RT_TRIM_TABLES`, `crate::rt`; on by default, `0` turns it
/// off).
pub(crate) fn rt_trim_tables() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RT_TRIM_TABLES", "obsolete tables of bottom levels let go")
}

/// Whether an idle chunk of a reserved buffer is unmapped after half a second
/// instead of two while the card is over its budget
/// (`LEONIDA_SPARSE_FAST_IDLE`, `crate::sparse`; on by default, `0` turns it
/// off).
pub(crate) fn sparse_fast_idle() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SPARSE_FAST_IDLE", "idle chunks unmapped sooner over the budget")
}

/// Whether the title's descriptor slots let go of the alias pool's resources of
/// a placement that is over, so that its heaps go (`LEONIDA_ALIAS_LET_GO`,
/// `crate::poolheap`; on by default, `0` turns it off: a heap stays until the
/// title writes over the last slot that shows one).
pub(crate) fn alias_let_go() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_ALIAS_LET_GO", "descriptor slots let go of the alias pool's past placements")
}

/// Whether two members of the shared alias pool overlap in its heap by no more
/// than the title bytes they have in common (`LEONIDA_ALIAS_OVERLAP_LIMIT`,
/// `crate::poolheap`; off unless asked for).
pub(crate) fn alias_overlap_limit() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_ALIAS_OVERLAP_LIMIT", "the alias pool's members overlap by their common title bytes at most")
}

/// Whether textures of different HDR formats that overlap in part in the shared
/// alias pool are kept apart (`LEONIDA_ALIAS_HDR_APART`, `crate::poolheap`; off
/// unless asked for).
pub(crate) fn alias_hdr_apart() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_ALIAS_HDR_APART", "the alias pool's HDR textures overlapping in part kept apart")
}

/// Whether a texture of the shared alias pool the title takes into use with
/// discard, for its shaders to read, is given zeros (`LEONIDA_DISCARD_ZERO`,
/// `crate::barriers`; off by default: 3 to 4 % of the frame rate on an RTX 4070
/// Laptop, with the HDR textures already kept apart by `LEONIDA_ALIAS_OWN`).
pub(crate) fn discard_zero() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_DISCARD_ZERO", "the alias pool's textures given zeros at the title's discards")
}

/// Whether the takings of submitted lists' host sides exclude each other
/// (`LEONIDA_LIST_TAKE_GUARD`, `crate::list`; on by default, `0` turns it off).
pub(crate) fn list_take_guard() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_LIST_TAKE_GUARD", "submitted lists' host sides taken by one queue at a time")
}

/// Whether the staging slots a thread took and never used go back once it ended
/// (`LEONIDA_STAGE_EXITED_THREADS`, `crate::descriptor::stage`; on by default,
/// `0` turns it off: they stay taken for the run).
pub(crate) fn stage_exited_threads() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_STAGE_EXITED_THREADS", "unused staging slots of ended threads given back")
}

/// Whether a submission takes off the pieces' waiting uploads only the bytes it
/// sends (`LEONIDA_PIECES_ROOM_SPLIT`, `crate::pieces`; on by default, `0`
/// turns it off).
pub(crate) fn pieces_room_split() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_PIECES_ROOM_SPLIT", "pieces' uploads being prepared stay counted across a submission")
}

/// Whether the pieces of whole pages of streamed memory given back leave the
/// index a page at once instead of one by one (`LEONIDA_PIECES_PAGE_RELEASE`,
/// `crate::pieces`; on by default, `0` turns it off).
pub(crate) fn pieces_page_release() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_PIECES_PAGE_RELEASE", "pieces of whole pages leave the index at once")
}

/// Whether descriptor record readers use 4,096 hashed stripes and sleep on
/// the stripe's word (`WaitOnAddress`) after 32 spins, instead of 64 stripes
/// and 2,048 spins then 1 ms sleeps (`LEONIDA_DESCRIPTOR_READ_PARK`,
/// `crate::descriptor::read_record`; on by default, `0` turns it off).
pub(crate) fn descriptor_read_park() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_DESCRIPTOR_READ_PARK", "descriptor readers on 4,096 stripes, parked on the writer")
}

/// Whether the title's streamed pool budget, lowered to a third of a small
/// card's budget, rises above that third while the title is refused loads
/// and the card has room under its target, up to the title's own
/// (`LEONIDA_STREAM_BUDGET_ELASTIC`, `crate::pager` `elastic_next`; `0`
/// keeps the budget fixed, `1` lets it rise). By default on, but not over
/// the three fifths of [`stream_budget_fifths`] (`fifths`: that is the
/// budget here): measured fixed there. Asked once, where that automatic
/// budget applies.
pub(crate) fn stream_budget_elastic(fifths: bool) -> bool {
    said_or("LEONIDA_STREAM_BUDGET_ELASTIC", "elastic streamed pool budget on a small card", || !fifths)
}

/// Whether ray-tracing builds and structure copies that title calls record one
/// after another, of one level and on different memory, run beside each other
/// on the card (`LEONIDA_RT_PARALLEL_BLAS`; on by default, `0` turns it off):
/// the wait behind a call is put off until a command needs it
/// (`crate::barriers::Recorder`). From another port (docs/credits.md).
pub(crate) fn rt_parallel_blas() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RT_PARALLEL_BLAS", "ray-tracing builds of one level beside each other")
}

/// Whether the wait behind a buffer copy on the card is put off, and, where
/// the next command is another such copy, made one with the wait ahead of it
/// (`LEONIDA_COPY_BATCH_BARRIERS`; off unless asked for). From another port
/// (docs/credits.md).
pub(crate) fn copy_batch_barriers() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_COPY_BATCH_BARRIERS", "one wait between buffer copies in a row")
}

/// Whether the calls on the title's host lists are noted and made by threads
/// of ours while the title records on (`LEONIDA_DEFERRED_RECORD`,
/// `crate::deferrec`; off unless asked for). From another port
/// (docs/credits.md).
pub(crate) fn deferred_record() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_DEFERRED_RECORD", "the title's host lists recorded on threads of ours")
}

/// With [`deferred_record`], whether a list is noted again behind a
/// ray-tracing build or an upscaler
/// (`LEONIDA_DEFERRED_RESUME`; off unless asked for: the rest of that list is
/// then recorded where it is).
pub(crate) fn deferred_resume() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_DEFERRED_RESUME", "a host list noted again behind a build or an upscaler")
}

/// Whether a dispatch behind a barrier that ends a dispatch's writes waits
/// for them alone, the draws' wait put off to the next command that is no
/// dispatch (`LEONIDA_DISPATCH_SCOPES`; off unless asked for; acts on the
/// barriers `LEONIDA_DEEP_BARRIERS` puts off). From another port
/// (docs/credits.md).
pub(crate) fn dispatch_scopes() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_DISPATCH_SCOPES", "dispatches wait for dispatches, the draws' wait put off")
}

/// Whether the indirect dispatches that can pass the most groups of one
/// dimension run in as many parts as the picture's size can fill, in place
/// of four always (`LEONIDA_SMART_SPLIT`; on by default, `0` turns it off;
/// `crate::indirect` `parts_of`). From another port (docs/credits.md).
pub(crate) fn smart_split() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SMART_SPLIT", "large indirect dispatches in as many parts as the picture needs")
}

/// How far the waits of the title's barriers and of the layer's buffer
/// copies are narrowed (`LEONIDA_DEEP_BARRIERS`; off unless asked for). `1`:
/// what the DirectX specification shows to order the same work
/// (`crate::barriers`, "Narrower waits"). `2`: a texture barrier from one
/// read to another in one layout is left out too, whatever stages read. From
/// another port (docs/credits.md).
pub(crate) fn deep_barriers() -> u8 {
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let level = deep_level(std::env::var_os("LEONIDA_DEEP_BARRIERS").as_deref());
        tracing::info!(level, "perf: narrower waits of the title's barriers (LEONIDA_DEEP_BARRIERS)");
        level
    })
}

/// The level a value of `LEONIDA_DEEP_BARRIERS` asks for.
fn deep_level(value: Option<&std::ffi::OsStr>) -> u8 {
    match value.and_then(|v| v.to_str()).map(str::trim) {
        Some("2") => 2,
        _ => u8::from(flag_asked(value)),
    }
}

/// Whether top levels are built for a fast build in place of a fast trace
/// (`LEONIDA_RT_FAST_BUILD_TLAS`; off unless asked for): they are built anew
/// every frame. From another port (docs/credits.md).
pub(crate) fn rt_fast_build_tlas() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_RT_FAST_BUILD_TLAS", "top levels built for a fast build")
}

/// Whether bottom levels that take no updates are built for a fast trace
/// whatever the title asks (`LEONIDA_RT_PREFER_STATIC_TRACE`; off unless asked
/// for): they are built once and traced every frame. From another port
/// (docs/credits.md).
pub(crate) fn rt_prefer_static_trace() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_RT_PREFER_STATIC_TRACE", "bottom levels without updates built for a fast trace")
}

/// Whether a build is checked again when it is recorded against the bytes the
/// call placed it in, in a committed block of the title's structure memory as
/// in a reserved one (`crate::rt` `build_write_size`; on by default, `0` checks
/// only in a reserved block, as before 2.0.5). Adapted from skuza-oss/vodka
/// 0585b40 (GPL-3.0-or-later).
pub(crate) fn rt_write_recheck() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RT_WRITE_RECHECK", "ray tracing builds checked against their range when recorded")
}

/// Whether a heap of placed buffers refused for want of memory is tried
/// again a second later (`crate::heaps` `Growth`; on by default, `0` commits
/// that kind's buffers until the end of the game after the first refusal, as
/// before 2.0.5). Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
pub(crate) fn heap_retry() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_HEAP_RETRY", "heaps of placed buffers tried again after a refusal for want of memory")
}

/// Whether a change of a texture's mip levels that would not hold every piece
/// of its levels is dropped when the texture shown holds every piece of its
/// own, which stays shown (`crate::mips` `keeps_shown`; on by default, `0`
/// shows the incomplete one, as before 2.0.5). Adapted from skuza-oss/vodka
/// 0585b40 (GPL-3.0-or-later).
pub(crate) fn mips_keep_complete() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_KEEP_COMPLETE", "an incomplete change of mip levels never replaces a complete texture")
}

/// Whether a submission that finds the mip store's lock held passes its turn
/// to trim the store rather than wait for it (`crate::mips`
/// `trim_store_for_submission`; on by default, `0` waits, as before 2.0.5).
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
pub(crate) fn mips_trim_try() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_TRIM_TRY", "the submission does not wait for the mip store's lock to trim it")
}

/// Whether a mip handle that shows another texture leaves the count of
/// changes the kept answers for *memory* go by as it is
/// (`crate::descriptor::stage::memory_seq`; on by default, `0` turns it off).
pub(crate) fn mips_seq_apart() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_SEQ_APART", "a mip handle that shows another texture leaves the kept buffer copies alone")
}

/// Whether `Host::mips_send` records its copies in waves (`crate::mipwaves`; on
/// by default, `0` turns it off): one barrier call ahead of all the copies that
/// need none between them, not one at each copy.
pub(crate) fn mips_send_waves() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_SEND_WAVES", "the mip handles' copies recorded in waves, one barrier call each")
}

/// Whether the mip handles a submission's sends show are told to the texture
/// registry and to the handles' table together (`Host::mips_send`; on by
/// default, `0` turns it off), one lock of each for all of them.
pub(crate) fn mips_shows_together() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_SHOWS_TOGETHER", "the mip handles a submission shows told under one lock each, not handle by handle")
}

/// The most memory a card has for [`stream_budget_fifths`] to be its
/// default, 8.5 GiB: measured on 8 GB cards only.
const FIFTHS_DEFAULT_MOST: u64 = 8704 << 20;

/// Whether the title's automatic streamed pool budget on a card of 7 to
/// under 10 GiB (`physical` bytes of its own) is three fifths of the card's,
/// at most 4,000 MiB (the budgets of its categories with it), not a third
/// (`crate::pager` `auto_stream_budget`; `0` turns it off, `1` on; by
/// default on up to [`FIFTHS_DEFAULT_MOST`]). Asked where that budget is
/// set.
pub(crate) fn stream_budget_fifths(physical: u64) -> bool {
    said_or(
        "LEONIDA_STREAM_BUDGET_FIFTHS",
        "the automatic streamed pool budget of an 8 GB card is three fifths of it, not a third",
        || physical <= FIFTHS_DEFAULT_MOST,
    )
}

/// Whether the pass over the view heap's buffer views, without the looks
/// ahead of `LEONIDA_VIEW_PASS_AHEAD`, asks its list for the host copies those
/// views read all under one lock of the list, as the asks made ahead are taken
/// (`crate::host::HeapAsks`, `HostList::take_heap_asks`), not one
/// `Shadow::refresh` per copy (`LEONIDA_HEAP_ASKS_ONCE`; off by default until
/// measured, `1` turns it on).
///
/// Not in diagnostics builds, as `LEONIDA_VIEW_PASS_AHEAD` is not: their checks
/// need each copy's own ask (the fed heap's check of its reads, the held
/// copies' counts and regions). Asked there, it stays off and says so once.
pub(crate) fn heap_asks_once() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let (on, refused) = heap_asks_once_of(std::env::var_os("LEONIDA_HEAP_ASKS_ONCE").as_deref(), cfg!(feature = "diagnostics"));
        if refused {
            tracing::warn!("LEONIDA_HEAP_ASKS_ONCE: not in a diagnostics build, whose checks need each copy's own ask");
        }
        tracing::info!(on, "perf: the heap buffer views pass asks its list for all its copies under one lock (LEONIDA_HEAP_ASKS_ONCE)");
        on
    })
}

/// [`heap_asks_once`] of the variable's `value`, in a diagnostics build or
/// not: whether it is on, and whether it was asked for and refused (said once
/// in the log).
fn heap_asks_once_of(value: Option<&std::ffi::OsStr>, diagnostics: bool) -> (bool, bool) {
    let asked = flag_asked(value);
    let on = heap_asks_once_in(asked, diagnostics);
    (on, asked && !on)
}

/// [`heap_asks_once`] of a switch `asked` for, in a diagnostics build or not.
fn heap_asks_once_in(asked: bool, diagnostics: bool) -> bool {
    asked && !diagnostics
}

/// Whether the pass over the view heap's buffer views finds the slots a change
/// of host copies names by the index of the watched ranges (`crate::viewahead`
/// `Watched`; on by default, `0` turns it off), without the looks ahead
/// `LEONIDA_VIEW_PASS_AHEAD` has with it, not by a look at each range.
pub(crate) fn view_pass_index() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_VIEW_PASS_INDEX", "the heap buffer views pass finds the slots a change names by an index")
}

/// Whether a list keeps the view it made of the fed heap's bytes for a program
/// that takes a table entry as a slot alone, for its next binds of the same
/// record (`crate::draw` `State::view_entry`; on by default, `0` turns it off),
/// not a new view at each.
#[inline]
pub(crate) fn list_byte_views() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_LIST_BYTE_VIEWS", "a list's views of the fed heap's bytes are used again by its later binds")
}

/// Whether a table's list is built from its records read once and together
/// (`crate::descriptor::read_records_table_batch`; on by default, `0` turns it
/// off), not each up to three times one by one. Ported from a GPL-3.0 port (see
/// docs/credits.md).
#[inline]
pub(crate) fn table_read_batch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TABLE_READ_BATCH", "a table's records read once and together for its list")
}

/// Whether a list keeps the staged slots its tables' records named, by record
/// (`crate::draw::stagedmemo`; on by default, `0` turns it off), not looked up
/// at every entry. Ported from a GPL-3.0 port (see docs/credits.md).
#[inline]
pub(crate) fn staged_memo() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_STAGED_MEMO", "staged slots kept by record for the list")
}

/// Whether a list uses the raw view it made of a table's constants again for
/// the same bytes of the same buffer (`crate::draw::rawviews`; on by default,
/// `0` turns it off). Ported from a GPL-3.0 port (see docs/credits.md).
#[inline]
pub(crate) fn table_raw_cache() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TABLE_RAW_CACHE", "a list's raw views of its tables' constants are used again")
}

/// Whether the buffer a list's raw views show is held once by the list, not by
/// each slot under its lock (`crate::draw::rawviews`; on by default, `0` turns
/// it off). Ported from a GPL-3.0 port (see docs/credits.md).
#[inline]
pub(crate) fn raw_view_hold() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RAW_VIEW_HOLD", "the buffers of a list's raw views are held once by the list")
}

/// Whether a bind that finds another thread making an entry's staged view makes
/// one of its own after a short look, not waiting for that thread
/// (`crate::descriptor::stage` `entry_turn`; on by default, `0` turns it off).
/// Ported from a GPL-3.0 port (see docs/credits.md).
#[inline]
pub(crate) fn entry_busy_direct() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_ENTRY_BUSY_DIRECT", "a staged view another thread is making is not waited for")
}

/// Whether a title list whose host list a submission took gets another only at
/// its next reset (`crate::list` `take_host`; on by default, `0` turns it off),
/// not on the submitting thread. Ported from a GPL-3.0 port (see
/// docs/credits.md).
#[inline]
pub(crate) fn list_spare_lazy() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_LIST_SPARE_LAZY", "a submitted list takes its next host list at its reset")
}

/// Whether the card's clock goes by the signals the host sends anyway
/// (`crate::host` `ClockMark`; on by default, `0` turns it off), not by one of
/// its own behind every send of lists. Ported from a GPL-3.0 port (see
/// docs/credits.md).
#[inline]
pub(crate) fn card_clock_shared() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_CARD_CLOCK_SHARED", "the card's clock goes by the host's own signals")
}

/// Whether the slots a drain makes again for the mip handles it sent copy a
/// view several of them show from one made once
/// (`crate::descriptor::host::remake`; on by default, `0` turns it off). Ported
/// from a GPL-3.0 port (see docs/credits.md).
#[inline]
pub(crate) fn remake_batch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_REMAKE_BATCH", "a view several slots made again show is made once and copied")
}

/// Whether the layer's own texture uploads ahead of a submission (texture
/// objects', the mip handles', the texture events') go to the graphics queue in
/// the same `ExecuteCommandLists` call as the title's lists (`crate::host`
/// `Ahead`; on by default, `0` turns it off), not in one of their own each. Not
/// in diagnostics builds, whose checks signal and time each send.
#[inline]
pub(crate) fn sends_with_lists() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    !cfg!(feature = "diagnostics")
        && env_default_on(&ON, "LEONIDA_SENDS_WITH_LISTS", "the layer's texture uploads go to the queue in one call with the title's lists")
}

/// Whether a closed write lock on a buffer object sends up the pages written
/// since the last one only (`crate::shadow::object_written`; on by default, `0`
/// turns it off), not the whole object. Not in diagnostics builds, whose check
/// hashes the whole object as it goes up.
#[inline]
pub(crate) fn bufobj_written_pages() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    !cfg!(feature = "diagnostics")
        && env_default_on(&ON, "LEONIDA_BUFOBJ_WRITTEN_PAGES", "a buffer object's written pages go up at a lock's close, not all of it")
}

/// Whether a console sampler's secondary level bias is added to its first, as
/// the console does (`LEONIDA_SECONDARY_MIP_BIAS`, `crate::sampler`; off by
/// default, as before 2.1.0 and as its first commit announced; `1` adds it).
/// 2.1.0 had it on by default and showed speckled lit surfaces: off until an
/// in-game A/B clears it.
pub(crate) fn secondary_mip_bias() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_SECONDARY_MIP_BIAS", "the console samplers' secondary mip bias is added")
}

/// Whether the compaction's textures are chosen and their new places made on a
/// thread of the layer's own (`crate::mips` `compaction`; on by default, `0`
/// turns it off), not on the submitting thread under the submission lock.
pub(crate) fn tex_compact_thread() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TEX_COMPACT_THREAD", "the streamed textures' compaction finds its moves' places on a thread of its own")
}

/// Whether the `n`th time (from 1) a stability fix acts is worth a line in the
/// log: the first eight, then each power of two, so that a fix acting every
/// frame says so without filling the log.
pub(crate) fn worth_saying(n: u64) -> bool {
    n <= 8 || n.is_power_of_two()
}

#[cfg(test)]
mod tests {
    use super::{deep_level, default_on_value, flag_asked, flag_on, source};
    use std::ffi::OsStr;

    #[test]
    fn the_stage_switch_is_off_unless_asked_for() {
        if std::env::var_os("LEONIDA_FED_STAGE_UNLOCKED").is_none() {
            assert!(!super::fed_stage_unlocked(), "LEONIDA_FED_STAGE_UNLOCKED is off by default");
        }
    }

    #[test]
    fn the_fed_heaps_wait_is_off_unless_asked_for() {
        if std::env::var_os("LEONIDA_FED_INPLACE_WAIT").is_none() {
            assert!(!super::fed_inplace_wait(), "LEONIDA_FED_INPLACE_WAIT is off by default");
        }
    }

    #[test]
    fn the_fed_heaps_unlocked_writes_are_off_unless_asked_for() {
        if std::env::var_os("LEONIDA_FED_INPLACE_UNLOCKED").is_none() {
            assert!(!super::fed_inplace_unlocked(), "LEONIDA_FED_INPLACE_UNLOCKED is off by default");
        }
    }

    /// (The values the other port's switch test holds, against ours.)
    #[test]
    fn flag_parsing_defaults_off_and_accepts_case_insensitive_opt_in() {
        assert!(!flag_asked(None));
        for on in ["1", "true", "on", "yes", "TRUE", "ON", "YES"] {
            assert!(flag_asked(Some(OsStr::new(on))), "value={on:?}");
        }
        for off in ["0", "false", "off", "no", "FALSE", "OFF", "NO", "", "bogus"] {
            assert!(!flag_asked(Some(OsStr::new(off))), "value={off:?}");
        }
    }

    #[test]
    fn a_fix_that_acts_often_is_said_less_and_less() {
        let said: Vec<u64> = (1..=300).filter(|&n| super::worth_saying(n)).collect();
        assert_eq!(said, [1, 2, 3, 4, 5, 6, 7, 8, 16, 32, 64, 128, 256]);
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

    /// `LEONIDA_HEAP_ASKS_ONCE` is refused in diagnostics builds, whose checks
    /// need each copy's own ask, as `LEONIDA_VIEW_PASS_AHEAD` is.
    #[test]
    fn the_heap_asks_at_once_are_refused_in_diagnostics_builds() {
        assert!(super::heap_asks_once_in(true, false), "asked, a plain build");
        assert!(!super::heap_asks_once_in(true, true), "asked, a diagnostics build");
        assert!(!super::heap_asks_once_in(false, false) && !super::heap_asks_once_in(false, true));
        if cfg!(feature = "diagnostics") {
            assert!(!super::heap_asks_once(), "never on in a diagnostics build");
        }
    }

    /// The getter's whole decision, from the variable's value and the build:
    /// asked in a diagnostics build, it stays off and says so; elsewhere it
    /// follows the value and says nothing. Runs in every build, so a getter
    /// that skips the diagnostics refusal fails here, not only in a
    /// diagnostics build with the variable set.
    #[test]
    fn the_heap_asks_switch_of_its_value_stays_off_and_warns_in_diagnostics_builds() {
        let of = |value: Option<&str>, diagnostics| super::heap_asks_once_of(value.map(OsStr::new), diagnostics);
        assert_eq!(of(Some("1"), false), (true, false), "asked, a plain build");
        assert_eq!(of(Some(" on "), false), (true, false), "asked with spaces, a plain build");
        assert_eq!(of(Some("1"), true), (false, true), "asked, a diagnostics build: off, and said");
        assert_eq!(of(Some(" on "), true), (false, true), "asked with spaces, a diagnostics build");
        for diagnostics in [false, true] {
            for value in [None, Some(""), Some("0"), Some("off")] {
                assert_eq!(of(value, diagnostics), (false, false), "{value:?}, diagnostics {diagnostics}: off, nothing said");
            }
        }
    }

    #[test]
    fn narrower_barriers_have_two_levels_and_are_off_unless_asked_for() {
        for (value, level) in [(None, 0), (Some("0"), 0), (Some("off"), 0), (Some("1"), 1), (Some(" on "), 1), (Some("2 "), 2), (Some("3"), 0)] {
            assert_eq!(deep_level(value.map(OsStr::new)), level, "{value:?}");
        }
    }

    #[test]
    fn an_optimization_on_by_default_is_on_unless_turned_off() {
        assert_eq!(default_on_value(None), (true, false), "unset: on, the default");
        for v in ["", " ", "\r\n"] {
            assert_eq!(default_on_value(Some(OsStr::new(v))), (true, false), "{v:?} is the default");
        }
        for v in ["1", "on", "true", "yes", "2"] {
            assert_eq!(default_on_value(Some(OsStr::new(v))), (true, true), "{v:?} leaves it on, set");
        }
        for v in ["0", "off", "OFF", "false", "No", " 0 ", "off\r\n"] {
            assert_eq!(default_on_value(Some(OsStr::new(v))), (false, true), "{v:?} turns it off");
        }
        assert_eq!(source(false), "default");
        assert_eq!(source(true), "set");
    }

    /// The switches measured useful are on when their variable is not set,
    /// and off with `0` (read from the environment, so only when the test
    /// process left them unset or set to `0`).
    #[test]
    fn the_measured_switches_follow_their_variable() {
        let flags: [(&str, fn() -> bool); 50] = [
            ("LEONIDA_TEXHEAP_NARROW_SEARCH", super::texheap_narrow_search),
            ("LEONIDA_TEXHEAP_INFO_CACHE", super::texheap_info_cache),
            ("LEONIDA_ASYNC_RESIDENT", super::async_resident),
            ("LEONIDA_STREAM_HISTORY", super::stream_history),
            ("LEONIDA_PLACED_READY", super::placed_ready),
            ("LEONIDA_SHADOW_SLABS", super::shadow_slabs),
            ("LEONIDA_SHADOW_SLAB_REUSE", super::shadow_slab_reuse),
            ("LEONIDA_COPY_SOURCE_BARRIER", super::copy_source_barrier),
            ("LEONIDA_DESCRIPTOR_READ_PARK", super::descriptor_read_park),
            ("LEONIDA_RT_WRITE_RECHECK", super::rt_write_recheck),
            ("LEONIDA_HEAP_RETRY", super::heap_retry),
            ("LEONIDA_MIPS_KEEP_COMPLETE", super::mips_keep_complete),
            ("LEONIDA_MIPS_TRIM_TRY", super::mips_trim_try),
            ("LEONIDA_WC_DEMAND_FAST", super::wc_demand_fast),
            ("LEONIDA_DESC_FAST", super::desc_fast),
            ("LEONIDA_GUEST_READ_FAST", super::guest_read_fast),
            ("LEONIDA_RT_PREBUILD_MEMO", super::rt_prebuild_memo),
            ("LEONIDA_RT_ONE_READ", super::rt_one_read),
            ("LEONIDA_FED_INPLACE_HELPERS", super::fed_inplace_helpers),
            ("LEONIDA_FED_INPLACE_AVX2", super::fed_inplace_avx2),
            ("LEONIDA_FED_INPLACE", super::fed_inplace),
            ("LEONIDA_HOSTCOPY_INPLACE", super::hostcopy_inplace),
            ("LEONIDA_BUSWRITE_GPU_WAIT", super::buswrite_gpu_wait),
            ("LEONIDA_OPT_PAGER_PARK", super::opt_pager_park),
            ("LEONIDA_MIPS_READ_POOL", super::mips_read_pool),
            ("LEONIDA_CARD_HEAP_KINDS", super::card_heap_kinds),
            ("LEONIDA_BIND_SPARE_TRIM", super::bind_spare_trim),
            ("LEONIDA_RT_TRIM_TABLES", super::rt_trim_tables),
            ("LEONIDA_SPARSE_FAST_IDLE", super::sparse_fast_idle),
            ("LEONIDA_ALIAS_LET_GO", super::alias_let_go),
            ("LEONIDA_LIST_TAKE_GUARD", super::list_take_guard),
            ("LEONIDA_STAGE_EXITED_THREADS", super::stage_exited_threads),
            ("LEONIDA_PIECES_ROOM_SPLIT", super::pieces_room_split),
            ("LEONIDA_PIECES_PAGE_RELEASE", super::pieces_page_release),
            ("LEONIDA_RT_PARALLEL_BLAS", super::rt_parallel_blas),
            ("LEONIDA_SMART_SPLIT", super::smart_split),
            ("LEONIDA_MIPS_SEQ_APART", super::mips_seq_apart),
            ("LEONIDA_MIPS_SEND_WAVES", super::mips_send_waves),
            ("LEONIDA_MIPS_SHOWS_TOGETHER", super::mips_shows_together),
            ("LEONIDA_VIEW_PASS_INDEX", super::view_pass_index),
            ("LEONIDA_LIST_BYTE_VIEWS", super::list_byte_views),
            ("LEONIDA_TABLE_READ_BATCH", super::table_read_batch),
            ("LEONIDA_STAGED_MEMO", super::staged_memo),
            ("LEONIDA_TABLE_RAW_CACHE", super::table_raw_cache),
            ("LEONIDA_RAW_VIEW_HOLD", super::raw_view_hold),
            ("LEONIDA_ENTRY_BUSY_DIRECT", super::entry_busy_direct),
            ("LEONIDA_LIST_SPARE_LAZY", super::list_spare_lazy),
            ("LEONIDA_CARD_CLOCK_SHARED", super::card_clock_shared),
            ("LEONIDA_REMAKE_BATCH", super::remake_batch),
            ("LEONIDA_TEX_COMPACT_THREAD", super::tex_compact_thread),
        ];
        for (var, flag) in flags {
            let (on, _) = super::default_on(var);
            assert_eq!(flag(), on, "{var}");
            if std::env::var_os(var).is_none() {
                assert!(flag(), "{var} is on by default");
            }
        }
    }

    /// The switches the measured settings leave off (read from the
    /// environment, as above).
    #[test]
    fn the_switches_left_out_of_the_measured_settings_are_off() {
        let flags: [(&str, fn() -> bool); 8] = [
            ("LEONIDA_OPT_FENCE_WAIT", super::opt_fence_wait),
            ("LEONIDA_HEAP_ASKS_ONCE", super::heap_asks_once),
            ("LEONIDA_SECONDARY_MIP_BIAS", super::secondary_mip_bias),
            ("LEONIDA_COPY_SLAB_REUSE", super::copy_slab_reuse),
            ("LEONIDA_COPY_BATCH_BARRIERS", super::copy_batch_barriers),
            ("LEONIDA_COPY_EARLY", super::copy_early),
            ("LEONIDA_BUSWRITE_WAIT_AT_SEND", super::buswrite_wait_at_send),
            ("LEONIDA_HOSTCOPY_INPLACE_ASYNC", super::hostcopy_inplace_async),
        ];
        for (var, flag) in flags {
            if std::env::var_os(var).is_none() {
                assert!(!flag(), "{var} is off by default");
            }
        }
        if std::env::var_os("LEONIDA_DEEP_BARRIERS").is_none() {
            assert_eq!(super::deep_barriers(), 0);
        }
    }

    /// Not in diagnostics builds, whose checks need each send and each whole
    /// object.
    #[test]
    fn the_sends_and_pages_switches_are_on_but_in_diagnostics_builds() {
        let flags: [(&str, fn() -> bool); 2] = [
            ("LEONIDA_SENDS_WITH_LISTS", super::sends_with_lists),
            ("LEONIDA_BUFOBJ_WRITTEN_PAGES", super::bufobj_written_pages),
        ];
        for (var, flag) in flags {
            if std::env::var_os(var).is_none() {
                assert_eq!(flag(), !cfg!(feature = "diagnostics"), "{var}");
            }
        }
    }

    /// The automatic streamed budget: three fifths, fixed, on an 8 GB card;
    /// as before on the others.
    #[test]
    fn the_streamed_budgets_defaults_go_by_the_card() {
        if std::env::var_os("LEONIDA_STREAM_BUDGET_FIFTHS").is_none() {
            assert!(super::stream_budget_fifths(7948 << 20), "an RTX 4070 Laptop");
            assert!(super::stream_budget_fifths(8 << 30));
            assert!(!super::stream_budget_fifths(10053 << 20), "a 10 GB card");
        }
        if std::env::var_os("LEONIDA_STREAM_BUDGET_ELASTIC").is_none() {
            assert!(!super::stream_budget_elastic(true));
            assert!(super::stream_budget_elastic(false));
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

    #[test]
    fn a_checked_switch_reads() {
        use super::{Short, short_of};
        assert_eq!(short_of(None), Short::Off);
        assert_eq!(short_of(Some("0")), Short::Off);
        assert_eq!(short_of(Some(" on ")), Short::On);
        assert_eq!(short_of(Some("1")), Short::On);
        assert_eq!(short_of(Some("Check")), Short::Check);
    }
}
