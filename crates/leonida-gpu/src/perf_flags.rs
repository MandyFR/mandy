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

/// Whether a title texture's host copy, once made, is lent without its lock
/// and without counting its `Arc`s (`LEONIDA_TEX_PUBLISHED`,
/// `crate::published`; on by default, `0` turns it off: the lock and the
/// counts of every ask as before, for measuring). Adapted from a GPL-3.0
/// port (see docs/credits.md).
#[inline]
pub(crate) fn tex_published() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TEX_PUBLISHED", "textures' host copies lent without a lock")
}

/// Whether the title slots of a view heap that hold buffer views, and those
/// written since the pass over them, are kept as a bit a slot with no lock
/// instead of a sorted and a hashed set behind one each (`LEONIDA_SLOT_BITS`,
/// `crate::descriptor::host` `slotset`; on by default, `0` turns it off).
/// Read as a heap is made. The idea is from a GPL-3.0 port (see
/// docs/credits.md).
pub(crate) fn slot_bits() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SLOT_BITS", "a view heap's buffer slots, and those written, a bit each with no lock")
}

/// Whether a frame heaps' flip that tells the card's own ranges as they were
/// goes on at once (`LEONIDA_FED_SAME_CARDS`, `crate::heapfeed`; on by default,
/// `0` has it wait for every write of the heap in flight at every frame, as
/// before, for measuring).
pub(crate) fn fed_same_cards() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_FED_SAME_CARDS", "a flip of the frame heaps with the card's ranges as they were waits for no write")
}

/// Whether what the frame heaps' flip finds still to go up is written by a
/// thread of the layer's (`LEONIDA_FED_FLIP_BESIDE`, `crate::heapfeed`; off
/// unless asked for).
pub(crate) fn fed_flip_beside() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_FED_FLIP_BESIDE", "the frame heaps' last bytes written by a thread beside the title's flip")
}

/// Whether a slot the pass over the heap's buffer views makes is not named
/// for the next pass by that making (`LEONIDA_VIEW_PASS_ONCE`,
/// `crate::descriptor::host::By::Pass`; on by default, `0` has every slot
/// written looked at by two passes, as before).
pub(crate) fn view_pass_once() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_VIEW_PASS_ONCE", "a slot the buffer views' pass makes is not looked at again by the next")
}

/// How many answers to "which host copy answers for this title memory" a
/// thread keeps (`LEONIDA_KEPT_ANSWERS`, `crate::shadow` `kept`): 16 by
/// default, of the fed heap and of any other title buffer, each until a
/// change told meets it (`crate::answers`), and a draw state's own memo goes
/// by the changes in the same way. `4`: as before, four of the fed heap
/// alone, all let go whenever the table of title buffers is opened for a
/// change. Up to 64. The idea is from a GPL-3.0 port (see docs/credits.md).
#[inline]
pub(crate) fn kept_answers() -> usize {
    static MOST: OnceLock<usize> = OnceLock::new();
    *MOST.get_or_init(|| {
        let raw = std::env::var("LEONIDA_KEPT_ANSWERS").ok();
        let most = kept_answers_of(raw.as_deref());
        tracing::info!(most, "perf: host copies found by address a thread remembers (LEONIDA_KEPT_ANSWERS; 4: as before)");
        most
    })
}

/// [`kept_answers`] for the variable's text.
fn kept_answers_of(raw: Option<&str>) -> usize {
    raw.and_then(|v| v.trim().parse::<usize>().ok()).map_or(16, |most| most.clamp(4, 64))
}

/// Whether the answers kept are only those from before
/// [`kept_answers`]: `LEONIDA_KEPT_ANSWERS=4` or less.
#[inline]
pub(crate) fn kept_as_before() -> bool {
    kept_answers() <= 4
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

/// Whether a ray tracing build is checked against the earlier ones of its
/// batch only where it starts before the furthest end of theirs
/// (`LEONIDA_RT_RANGE_ENDS`, `crate::rt`; on by default, `0` turns it off).
/// Adapted from a GPL-3.0-or-later port (native/NOTICE.md).
pub(crate) fn rt_range_ends() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RT_RANGE_ENDS", "ray tracing builds past the earlier ones' ends not checked against each")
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

/// Whether, where the fed graphics heap is fed by copies under the feed's
/// lock, its short ranges are gathered in the PC's memory and go up as one
/// copy for each run of them that touch or overlap in the card buffer
/// (`LEONIDA_FED_GATHER`, `crate::heapfeed`; off by default until measured
/// in game, `1` turns it on). Not with `LEONIDA_FED_STAGE_UNLOCKED`, in
/// place or with the heap check. Adapted from a GPL-3.0-or-later port (see
/// docs/credits.md).
pub(crate) fn fed_gather() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_FED_GATHER", "the fed heap's short ranges gathered and sent up as one copy a run")
}

/// Whether, where the fed graphics heap is fed by copies under the feed's
/// lock, the title's one long write-back a frame goes up by what changed in
/// it (`LEONIDA_FED_CHANGED`, `crate::fedchanged`; off by default until
/// measured in game, `1` turns it on). Not with
/// `LEONIDA_FED_STAGE_UNLOCKED`, `LEONIDA_FED_GATHER`, in place or with the
/// heap check.
pub(crate) fn fed_changed() -> FedChanged {
    static HOW: OnceLock<FedChanged> = OnceLock::new();
    *HOW.get_or_init(|| {
        const VAR: &str = "LEONIDA_FED_CHANGED";
        let how = fed_changed_of(std::env::var_os(VAR).as_deref());
        tracing::info!(?how, "perf: the fed heap's long write-back sent up by what changed in it ({VAR})");
        how
    })
}

/// How the fed heap's long write-back goes up ([`fed_changed`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FedChanged {
    Off,
    /// Whole, as when off, and timed: what [`FedChanged::On`] is held
    /// against.
    Look,
    On,
}

fn fed_changed_of(value: Option<&std::ffi::OsStr>) -> FedChanged {
    match value.and_then(|v| v.to_str()) {
        Some(v) if v.trim().eq_ignore_ascii_case("look") => FedChanged::Look,
        _ if flag_asked(value) => FedChanged::On,
        _ => FedChanged::Off,
    }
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

/// Whether, where the fed graphics heap is written in place with no lock of
/// the feed's, each thread that counts what was written (the announcing
/// thread, and the enqueueing thread for its batch's pieces; the helper
/// threads count nothing) counts the ranges and bytes of the frame line and
/// of the copy queue's minute line in a stripe of counters of its own, with
/// plain loads and stores, instead of with locked adds on counters every
/// announcing thread shares
/// (`LEONIDA_FED_LIGHT_COUNTERS`, `crate::heapfeed` `Light`; off by default
/// until measured in game, `1` turns it on). The counts read the same either
/// way; the writes in flight, their store fence and the submissions' wait
/// are not changed. Only with [`fed_inplace_unlocked`] in force (which
/// [`fed_inplace_helpers`] brings).
pub(crate) fn fed_light_counters() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_FED_LIGHT_COUNTERS", "the fed heap's unlocked writers count in stripes of their own, with no locked add")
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
/// off); with [`hostcopy_inplace_async`] (on by default with a discrete card
/// over 8.5 GiB) the bus writer's thread writes them instead, after the event
/// and before the next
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
/// writer reads the title's bytes when it gets to it, and the card reads
/// a host submission's lists only once the writer got past every job pushed
/// before it: the host queues wait on its fence (`LEONIDA_BUSWRITE_GPU_WAIT`,
/// on by default), or the submission on the CPU.
/// Set, its value decides (`0`, `off`, `false` or `no` off, any other value
/// on); unset, on only for a discrete card of more than 8.5 GiB of its own
/// memory ([`writer_choice`]). There the title's threads spend less time on
/// closes (the writer's thread takes that work); on an RTX 3090 at the
/// reference setting, the same frame rate where the card limits the frame,
/// and fewer frames over 100 ms where the CPU does; on an RTX 5090 at that
/// setting no loss shown, a gain not settled; on an RTX 4070 Laptop 8 GB at
/// another setting about -2 % on two runs each, not settled
/// (docs/environment-variables.md). The 8.5 GiB line is the small-card heap
/// defaults', not a measured crossover. Nothing without [`hostcopy_inplace`].
/// Diagnostics builds write at the title's events all the same (their check
/// hashes the bytes there) and do not read the switch (`crate::shadow`'s
/// `host_copy_writer`).
///
/// Decided once for the run by the host's making: with its card where it
/// routes host copies to the writer ([`hostcopy_inplace_async_for`]),
/// settled off where it turns the host away ([`hostcopy_inplace_async_away`]:
/// no host copies in place there, neither the variable nor the card read),
/// both in `Host::create`. Should neither have run (not in a run), the first
/// ask here once the host is made decides with its card
/// (`crate::cardmem::host_card`). Before the host is made nothing is
/// decided: an ask then gets the switch as on a card not known (off unless
/// the variable turns it on), and the host decides later. Uploads in place
/// need the host's copies, so in a run only tests ask before it.
#[inline]
pub(crate) fn hostcopy_inplace_async() -> bool {
    writer_asked(&WRITER, || std::env::var_os(WRITER_VAR), || crate::host::host_if_initialized().is_some(), crate::cardmem::host_card)
}

/// [`hostcopy_inplace_async`] as the host's making asks it, with its card
/// (`card`, asked only where the variable is unset): the decision for the
/// run, said in one INFO line, where none was made before.
pub(crate) fn hostcopy_inplace_async_for(card: impl FnOnce() -> Option<crate::cardmem::CardMemory>) -> bool {
    writer_decided(&WRITER, || std::env::var_os(WRITER_VAR), card)
}

/// The bus writer's switch.
const WRITER_VAR: &str = "LEONIDA_HOSTCOPY_INPLACE_ASYNC";

/// The bus writer's switch once decided for the run
/// ([`hostcopy_inplace_async`]).
static WRITER: OnceLock<bool> = OnceLock::new();

/// [`hostcopy_inplace_async`] settled off by the host's making where it
/// does not write host copies in place (`why`, the bus writer's route,
/// `Host::create`), said in one INFO line, with neither the variable nor
/// the card read: a host that can never use the writer does not say it is
/// on.
pub(crate) fn hostcopy_inplace_async_away(why: WriterAway) {
    writer_away(&WRITER, why);
}

/// The decision made, if any (the tests' snapshot of it).
#[cfg(test)]
pub(crate) fn hostcopy_inplace_async_decided() -> Option<bool> {
    WRITER.get().copied()
}

/// Why a host does not write host copies in place, so never uses the bus
/// writer: the first of these its route found (`Host::create`'s
/// `bus_writer_route`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriterAway {
    /// `LEONIDA_HOSTCOPY_INPLACE` off.
    InPlaceOff,
    /// No `GPU_UPLOAD` heaps (no large BAR, or the NVAPI route).
    NoGpuUploadHeaps,
    /// Under Wine or Proton.
    Wine,
}

impl WriterAway {
    const fn name(self) -> &'static str {
        match self {
            Self::InPlaceOff => "host copies not written in place on this host: LEONIDA_HOSTCOPY_INPLACE off",
            Self::NoGpuUploadHeaps => "host copies not written in place on this host: no GPU_UPLOAD heaps",
            Self::Wine => "host copies not written in place on this host: under Wine",
        }
    }
}

/// The switch settled off on `cell` for a host turned away (`why`), said in
/// one INFO line with the decided one's fields, nothing read; a decision
/// made before stays.
pub(crate) fn writer_away(cell: &OnceLock<bool>, why: WriterAway) -> bool {
    *cell.get_or_init(|| {
        tracing::info!(
            on = false,
            source = "not read",
            reason = why.name(),
            card_mb = "not read",
            uma = "not read",
            "perf: host copies written in place by the bus writer's thread, not at the title's events \
             (LEONIDA_HOSTCOPY_INPLACE_ASYNC; unset, on for discrete cards over 8.5 GiB)"
        );
        false
    })
}

/// Why the bus writer's switch has its value (its start-up INFO line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriterWhy {
    /// `LEONIDA_HOSTCOPY_INPLACE_ASYNC` is set: its value decides.
    Set,
    /// Unset, a discrete card of more than
    /// [`crate::cardmem::SMALL_DEFAULTS_MAX_MB`] MiB of its own memory: on.
    LargeCard,
    /// Unset, a discrete card of that much or less (8 GB cards and
    /// smaller): off.
    SmallCard,
    /// Unset, a card that shares the PC's memory (UMA: an APU or integrated
    /// GPU): off.
    Uma,
    /// Unset, the card's memory or whether it is UMA not known: off.
    NotKnown,
}

impl WriterWhy {
    const fn name(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::LargeCard => "card over 8.5 GiB",
            Self::SmallCard => "card of 8.5 GiB or less",
            Self::Uma => "card sharing the PC's memory (UMA)",
            Self::NotKnown => "card not known",
        }
    }
}

/// The bus writer's switch as [`writer_choice`] decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WriterChoice {
    pub(crate) on: bool,
    pub(crate) why: WriterWhy,
    /// The card as it was asked: not read where the variable is set.
    pub(crate) card: crate::cardmem::CardSaid,
}

/// The bus writer's switch from its variable's raw value (`raw`, `None`:
/// unset) and the card, asked of `card` only where the variable leaves it
/// to the card. A value set wins either way, read as [`default_on_value`]
/// reads it (`0`, `off`, `false`, `no` off, any other value on); unset,
/// empty or blank, on only for a discrete card of more than
/// [`crate::cardmem::SMALL_DEFAULTS_MAX_MB`] MiB of its own memory, the line
/// the small-card heap defaults go by: off on smaller cards, on a card that
/// shares the PC's memory and where the card is not known.
pub(crate) fn writer_choice(
    raw: Option<&std::ffi::OsStr>,
    card: impl FnOnce() -> Option<crate::cardmem::CardMemory>,
) -> WriterChoice {
    use crate::cardmem::CardSaid;
    let (said, set) = default_on_value(raw);
    if set {
        return WriterChoice { on: said, why: WriterWhy::Set, card: CardSaid::NotRead };
    }
    let known = card();
    let why = match known {
        None => WriterWhy::NotKnown,
        Some(c) if c.uma => WriterWhy::Uma,
        Some(c) if c.mb > crate::cardmem::SMALL_DEFAULTS_MAX_MB => WriterWhy::LargeCard,
        Some(_) => WriterWhy::SmallCard,
    };
    WriterChoice { on: why == WriterWhy::LargeCard, why, card: known.map_or(CardSaid::NotKnown, CardSaid::Known) }
}

/// The switch decided on `cell` at its first ask, from the variable's raw
/// value (`raw`) and the card (`card`, asked only where the variable is
/// unset), and said in one INFO line; every later ask gets that decision,
/// nothing read again.
pub(crate) fn writer_decided(
    cell: &OnceLock<bool>,
    raw: impl FnOnce() -> Option<std::ffi::OsString>,
    card: impl FnOnce() -> Option<crate::cardmem::CardMemory>,
) -> bool {
    *cell.get_or_init(|| {
        use crate::cardmem::CardSaid;
        let c = writer_choice(raw().as_deref(), card);
        tracing::info!(
            on = c.on,
            source = source(c.why == WriterWhy::Set),
            reason = c.why.name(),
            card_mb = %match c.card {
                CardSaid::NotRead => "not read".to_owned(),
                CardSaid::NotKnown => "not known".to_owned(),
                CardSaid::Known(k) => k.mb.to_string(),
            },
            uma = %match c.card {
                CardSaid::Known(k) => if k.uma { "yes" } else { "no" },
                CardSaid::NotRead => "not read",
                CardSaid::NotKnown => "not known",
            },
            "perf: host copies written in place by the bus writer's thread, not at the title's events \
             (LEONIDA_HOSTCOPY_INPLACE_ASYNC; unset, on for discrete cards over 8.5 GiB)"
        );
        c.on
    })
}

/// [`hostcopy_inplace_async`] on `cell`: the decision made; or, once the
/// host is made (`host_made`), one made now with its card (`card`,
/// [`writer_decided`]); before, nothing decided: the switch as on a card
/// not known, the variable read again at the next ask.
pub(crate) fn writer_asked(
    cell: &OnceLock<bool>,
    raw: impl FnOnce() -> Option<std::ffi::OsString>,
    host_made: impl FnOnce() -> bool,
    card: impl FnOnce() -> Option<crate::cardmem::CardMemory>,
) -> bool {
    if let Some(&on) = cell.get() {
        return on;
    }
    if !host_made() {
        return writer_choice(raw().as_deref(), || None).on;
    }
    writer_decided(cell, raw, card)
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

/// Whether a host copy's refresh fills the write watch's answer into a list
/// the copy keeps (`crate::watch::writes_into`, `Shadow::lend_asking_list`)
/// instead of a new one at each asking (`LEONIDA_WATCH_LIST_REUSE`, on by
/// default: the answer is the same; `0` turns it off for A/B). Adapted from
/// a GPL-3.0 port (see docs/credits.md).
#[inline]
pub(crate) fn watch_list_reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_WATCH_LIST_REUSE", "write-watch answers into a list each copy keeps")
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

/// Whether the placed textures' heaps are kept in order of their free space, so that a
/// texture goes to the fullest that has room (`LEONIDA_TEXHEAP_SORTED`,
/// `d3d12ma/D3D12MemAlloc.cpp`; on by default, `0` turns it off). Where a texture lies
/// changes, not what it holds.
pub(crate) fn texheap_sorted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TEXHEAP_SORTED", "placed textures' heaps kept in order, the fullest first")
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

/// `LEONIDA_TURNS=LEONIDA_PIPELINE_LATELY`: this one and [`slot_views_asked`] go by turns, together.
static LATELY_BY_TURNS: crate::turns::Switch = crate::turns::Switch::off_by_default("LEONIDA_PIPELINE_LATELY");

/// Whether a list answers a pipeline it bound lately from its own short table
/// (`LEONIDA_PIPELINE_LATELY`, `crate::host` `HostList::binds_pipeline`; off).
pub(crate) fn pipeline_lately() -> Short {
    static ON: OnceLock<Short> = OnceLock::new();
    match LATELY_BY_TURNS.turning() {
        Some(on) => if on { Short::On } else { Short::Off },
        None => short(&ON, "LEONIDA_PIPELINE_LATELY", "a list's pipeline bound lately not noted again"),
    }
}

/// Whether a bind looks for the entries of a table its program takes as a
/// slot only where the program has any (`LEONIDA_SLOT_VIEWS_ASKED`,
/// `crate::draw` `slot_views`; off).
pub(crate) fn slot_views_asked() -> Short {
    static ON: OnceLock<Short> = OnceLock::new();
    match LATELY_BY_TURNS.turning() {
        Some(on) => if on { Short::On } else { Short::Off },
        None => short(&ON, "LEONIDA_SLOT_VIEWS_ASKED", "a table's entries taken as slots looked for only where a program has some"),
    }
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

/// Whether what shaders wrote is put into title memory around the buffers the
/// GPU owns there (`LEONIDA_MERGE_AROUND_TAKEN`, `crate::shadow`'s `Merging`; on
/// by default, `0`: read and written over them, as before).
pub(crate) fn merge_around_taken() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MERGE_AROUND_TAKEN", "shader writes put back around the buffers the GPU owns")
}

/// Whether a heap for small host copies is made with its set's lock let go
/// (`LEONIDA_SLAB_MAKE_APART`, `crate::ownedslab`; on by default, `0`: every
/// thread that places a copy of the set waits for it, as before).
pub(crate) fn slab_make_apart() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SLAB_MAKE_APART", "heaps for small host copies made with no other thread waiting")
}

/// Whether the next of those heaps is made on a thread of its own once the
/// last is nearly full (`LEONIDA_SLAB_HEAP_AHEAD`, `crate::ownedslab`; on by
/// default, `0`: by the thread that needs it). Only with [`slab_make_apart`].
pub(crate) fn slab_heap_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SLAB_HEAP_AHEAD", "the next heap for small host copies made ahead")
}

/// Whether the streaming allocator's pages stay committed between a release
/// and the next hand-out while the PC has the memory
/// (`LEONIDA_STREAM_KEEP_COMMIT`, `crate::pager`; on by default, `0` turns it
/// off).
pub(crate) fn stream_keep_commit() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_STREAM_KEEP_COMMIT", "streamed memory kept committed for the next hand-outs")
}

/// Whether the card's memory for placed buffers and chunks comes from heaps by
/// use, small ones on a small card, instead of one pool of 128 MiB heaps
/// (`LEONIDA_CARD_HEAP_KINDS`, `crate::heaps`; on by default, `0` turns it
/// off).
pub(crate) fn card_heap_kinds() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_CARD_HEAP_KINDS", "the card's heaps of placed buffers by use")
}

/// Whether the chunks of streamed geometry and of ray tracing have heaps nearer their
/// size, so that less of them stands empty (`LEONIDA_CARD_HEAPS_SNUG`, `crate::heaps`; off
/// by default). Only with [`card_heap_kinds`].
pub(crate) fn card_heaps_snug() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_CARD_HEAPS_SNUG", "heaps nearer the size of geometry's and ray tracing's chunks")
}

/// Whether a heap made for streamed geometry while the card's use is past its target holds
/// one chunk, and so goes back with it (`LEONIDA_GEOMETRY_HEAPS_PAST`, `crate::heaps`; off by
/// default until it is measured in the game).
pub(crate) fn geometry_heaps_past() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_GEOMETRY_HEAPS_PAST", "geometry's heaps of one chunk while the card is past its target")
}

/// Whether the small host copies in the card's memory go to heaps of 4 MiB
/// (8 on a large card) whose freed ranges are cleared by the card and placed
/// again (`LEONIDA_COPY_SLAB_REUSE`, `crate::copyslab`; off by default).
pub(crate) fn copy_slab_reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_COPY_SLAB_REUSE", "small heaps of host copies, ranges cleared by the card and placed again")
}

/// Whether the buffers of prebuilt ray-tracing structures are 2 MiB instead
/// of 4 on a small card, two to a heap of `crate::heaps::FIXED_HEAP`
/// (`LEONIDA_RT_SLAB_2M`, `crate::rt`'s slabs; off by default).
pub(crate) fn rt_slab_2m() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_asked(&ON, "LEONIDA_RT_SLAB_2M", "2 MiB buffers of prebuilt ray-tracing structures on a small card")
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
/// report elsewhere names a lost device on the Radeon RX 9000 series. Not by
/// default on an RTX 50 (Blackwell) either: the copies into the compacted
/// ranges were reported to lose the device there too; `1` still turns it on.
pub(crate) fn rt_compact_prebuilt() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default(&ON, "LEONIDA_RT_COMPACT_PREBUILT", "prebuilt ray-tracing structures compacted", || {
        compact_prebuilt_by_default(leonida_shader::emit::host_nvidia(), crate::mfg::arch() == crate::mfg::Arch::Blackwell)
    })
}

/// [`rt_compact_prebuilt`]'s default: an NVIDIA card older than the RTX 50.
const fn compact_prebuilt_by_default(nvidia: bool, blackwell: bool) -> bool {
    nvidia && !blackwell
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

/// Whether the title's descriptor slots let go of released targets with memory
/// of their own too, not only of the alias pool's (`LEONIDA_RESET_TARGET_VIEWS`,
/// `crate::poolheap`; on by default, needs `LEONIDA_ALIAS_LET_GO`).
pub(crate) fn reset_target_views() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RESET_TARGET_VIEWS", "descriptor slots let go of released targets with memory of their own")
}

/// Whether, at a change of the render size (the title places its alias pool
/// anew), the memory of the size before goes as soon as no list may name it
/// (`LEONIDA_RESIZE_LET_GO`; on by default): the staged views are swept whole
/// at every frame for a while (`crate::descriptor::stage`).
pub(crate) fn resize_let_go() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RESIZE_LET_GO", "the render size before goes from the card at once after a change")
}

/// Whether, at a change of the render size, the surfaces of the size before are
/// taken off the card before those of the next are made
/// (`LEONIDA_RESIZE_ROOM_FIRST`, `crate::roomfirst`; on by default).
pub(crate) fn resize_room_first() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RESIZE_ROOM_FIRST", "at a change of the render size, the surfaces before leave the card first")
}

/// Whether, at a change of the render size, the alias pool's next layout takes
/// the past one's heap where it fits in it (`LEONIDA_RESIZE_KEEP_POOL`,
/// `crate::roomfirst`; on by default).
pub(crate) fn resize_keep_pool() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RESIZE_KEEP_POOL", "at a change of the render size, the alias pool keeps its memory where it is enough")
}

/// What the heaps the pool keeps so are filled with before its next layout's
/// textures are made ([`zero_pool`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ZeroPool {
    /// Nothing: what the past layout left.
    Off,
    On,
    /// A loud colour, to see what is read before it is written.
    Look,
}

/// `LEONIDA_RESIZE_ZERO_POOL` (`crate::roomfirst`, its `zeros`; on by default):
/// an off word, or `look`.
pub(crate) fn zero_pool() -> ZeroPool {
    static HOW: OnceLock<ZeroPool> = OnceLock::new();
    *HOW.get_or_init(|| {
        const VAR: &str = "LEONIDA_RESIZE_ZERO_POOL";
        let how = zero_pool_of(std::env::var_os(VAR).as_deref());
        tracing::info!(?how, "perf: at a change of the render size, zeros in the memory the alias pool keeps ({VAR})");
        how
    })
}

fn zero_pool_of(value: Option<&std::ffi::OsStr>) -> ZeroPool {
    match value.and_then(|v| v.to_str()) {
        Some(v) if v.trim().eq_ignore_ascii_case("look") => ZeroPool::Look,
        _ if default_on_value(value).0 => ZeroPool::On,
        _ => ZeroPool::Off,
    }
}

/// Whether the title is asked to make its surfaces once more where some stayed
/// in the PC's memory after a change (`LEONIDA_RESIZE_AGAIN`,
/// `crate::roomfirst`; on by default).
pub(crate) fn resize_again() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RESIZE_AGAIN", "after a change of the render size, targets left in the PC's memory are made once more")
}

/// Whether a larger render size asked for in play with no room on the card has the
/// streamed textures give it first (`LEONIDA_RESIZE_ASK_ROOM`,
/// `crate::roomfirst::ask`; on by default).
pub(crate) fn resize_ask_room() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_RESIZE_ASK_ROOM", "a larger render size with no room on the card is asked of the streamed textures")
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

/// Which textures of the shared alias pool are given zeros where the title takes
/// them into use with discard ([`discard_zero`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DiscardZero {
    Off,
    /// Those discarded into a layout shaders read.
    All,
    /// Those the title reads before it writes them, and those not known.
    Need,
    /// As [`Self::Need`], and the others filled with a loud colour.
    Look,
}

/// `LEONIDA_DISCARD_ZERO` (`crate::barriers`; off by default: `1`, for all, was
/// 3 to 4 % of the frame rate on an RTX 4070 Laptop): `need`, `look` or an on word.
pub(crate) fn discard_zero() -> DiscardZero {
    static MODE: OnceLock<DiscardZero> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = discard_zero_of(std::env::var_os("LEONIDA_DISCARD_ZERO").as_deref());
        tracing::info!(?mode, "perf: the alias pool's textures given zeros at the title's discards (LEONIDA_DISCARD_ZERO)");
        mode
    })
}

fn discard_zero_of(value: Option<&std::ffi::OsStr>) -> DiscardZero {
    let is = |word: &str| value.and_then(|v| v.to_str()).is_some_and(|v| v.trim().eq_ignore_ascii_case(word));
    if flag_asked(value) {
        DiscardZero::All
    } else if is("need") {
        DiscardZero::Need
    } else if is("look") {
        DiscardZero::Look
    } else {
        DiscardZero::Off
    }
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

/// Whether the elastic budget rises past the card's target while the title waits
/// for loads that never get room (`LEONIDA_STREAM_BUDGET_WAITS`, `crate::pager`
/// `waits_next`; on by default, `0` turns it off).
pub(crate) fn stream_budget_waits() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_STREAM_BUDGET_WAITS", "room for loads the title waits for past the card's target")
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
/// dimension run whole where the card runs them so, and in as many parts as the
/// picture's size can fill where it does not, in place of four parts always
/// (`LEONIDA_SMART_SPLIT`; on by default, `0` turns it off;
/// `crate::indirect` `parts_of`). From another port (docs/credits.md).
pub(crate) fn smart_split() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SMART_SPLIT", "large indirect dispatches in as many parts as the picture needs")
}

/// Whether an indirect dispatch of more groups than Direct3D 12 allows runs
/// whole on a card that has shown it runs one so (`LEONIDA_WHOLE_DISPATCHES`; on
/// by default, `0` has it run in parts there too; `crate::indirect` `whole`).
pub(crate) fn whole_dispatches() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_WHOLE_DISPATCHES", "long indirect dispatches run whole where the card can")
}

/// Whether the record of an indirect dispatch is looked at now and then for more
/// groups than it runs, and the program named in the log
/// (`LEONIDA_DISPATCH_WATCH`; on by default, `0` turns it off;
/// `crate::indirect` `watch`).
pub(crate) fn dispatch_watch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_DISPATCH_WATCH", "indirect dispatches past the limit named in the log")
}

/// Whether the transitions of one barrier call of the title's go to the host
/// as one texture group, in place of one host barrier call each
/// (`LEONIDA_BARRIER_GROUPS`; on by default, `0` turns it off;
/// `crate::barriers::title_transitions`). From another port (docs/credits.md).
pub(crate) fn barrier_groups() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_BARRIER_GROUPS", "the transitions of one title barrier call in one host barrier call")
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

/// Whether a streamed texture is made where its read lands (`crate::mips`
/// `landed`; on by default, `0` leaves it to the submission that copies into
/// it, as before).
pub(crate) fn mips_texture_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_TEXTURE_AHEAD", "a streamed texture is made where its read lands, not at the submission")
}

/// Whether a streamed texture that lacks levels takes them all from a read
/// that holds the whole texture (`crate::mips` `read_levels`; on by default,
/// `0` takes only the levels the change brings, as before).
pub(crate) fn mips_repair() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_MIPS_REPAIR", "a texture that lacks mip levels takes them from a read of the whole texture")
}

/// Whether a view a list made at a slot of its own (no staged slot was free,
/// or another thread was making it) is made again where what it shows
/// changed since, a streamed texture's levels above all (`crate::draw`
/// `State::single_stands`; on by default, `0` keeps it to the list's end).
pub(crate) fn single_views_fresh() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_SINGLE_VIEWS_FRESH", "a list's own views are made again when their texture changed")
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

/// Whether what a thread keeps of its list's tables by record (the staged
/// slots, the lists of transient tables) lasts until a staged slot moves
/// (`crate::descriptor::stage::moved`), not until any host copy or streamed
/// texture changes (`crate::draw` `stagedmemo::told`; on by default, `0` turns
/// it off).
#[inline]
pub(crate) fn tables_kept_streaming() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TABLES_KEPT_STREAMING", "what a list keeps of its tables by record lasts through the title's streaming")
}

/// Whether a table's list that is built asks the processor for what the
/// entries ahead will be looked up in (`crate::draw` `StagedMemo::ahead`; on by
/// default, `0` turns it off).
#[inline]
pub(crate) fn stand_prefetch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_STAND_PREFETCH", "the staged views of a table's next entries are fetched ahead")
}

/// Whether the log's counts of what every recording thread does at each draw
/// are added to the totals 256 at a time (`crate::counts`; on by default, `0`
/// turns it off).
#[inline]
pub(crate) fn counts_together() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_COUNTS_TOGETHER", "the recording threads' counts go to the totals 256 at a time")
}

/// Whether a root slot keeps the last list of each table layout bound there,
/// for the next table of that layout to be built from (`crate::draw`
/// `SlotTable::turn_to`; on by default, `0` turns it off).
#[inline]
pub(crate) fn tables_by_layout() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TABLES_BY_LAYOUT", "a table's list is built from the last one of its layout at the root slot")
}

/// How many lists of other layouts a root slot keeps beside the one it has: [`LAYOUTS_KEPT`], or
/// what `LEONIDA_TABLES_BY_LAYOUT` says where it is a number above 1, [`LAYOUTS_MOST`] at most.
#[inline]
pub(crate) fn layouts_kept() -> usize {
    static KEPT: OnceLock<usize> = OnceLock::new();
    *KEPT.get_or_init(|| {
        let kept = layouts_of(std::env::var("LEONIDA_TABLES_BY_LAYOUT").ok().as_deref());
        if tables_by_layout() {
            tracing::info!(kept, "perf: lists of other layouts kept at a root slot (LEONIDA_TABLES_BY_LAYOUT)");
        }
        kept
    })
}

/// [`layouts_kept`] by default, and at most.
pub(crate) const LAYOUTS_KEPT: usize = 3;
pub(crate) const LAYOUTS_MOST: usize = 15;

fn layouts_of(value: Option<&str>) -> usize {
    value.and_then(|v| v.trim().parse().ok()).filter(|&n| n > 1).map_or(LAYOUTS_KEPT, |n: usize| n.min(LAYOUTS_MOST))
}

#[cfg(test)]
#[test]
fn the_layouts_kept_are_a_number_above_one() {
    for (value, kept) in [(None, 3), (Some("1"), 3), (Some("on"), 3), (Some(" 7 "), 7), (Some("2"), 2), (Some("99"), 15)] {
        assert_eq!(layouts_of(value), kept, "{value:?}");
    }
}

/// Whether the tables of a layout none of which was found again lately are
/// built without a look (`crate::draw::transient` `worth`; on by default, `0`
/// turns it off).
#[inline]
pub(crate) fn transient_learn() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_TRANSIENT_LEARN", "transient tables of layouts never found again are built without a look")
}

/// Whether a staged view's last use is written once in four frames, not in
/// each (`crate::descriptor::stage` `touch`; on by default, `0` turns it off).
#[inline]
pub(crate) fn stage_touch_seldom() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_STAGE_TOUCH_SELDOM", "a staged view's last use is written once in four frames")
}

/// Whether eight view slots in a row share a sequence counter
/// (`crate::descriptor` `COARSE_SHIFT`; with `LEONIDA_DESCRIPTOR_READ_PARK`; on
/// by default, `0` turns it off).
#[inline]
pub(crate) fn coarse_stripes() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_DESCRIPTOR_COARSE_STRIPES", "eight view slots in a row share a sequence counter")
}

/// Whether a geometry piece's system copy in the streaming arena is read where
/// it lies (`crate::pieces` `read_system`; on by default, `0` turns it off).
pub(crate) fn pieces_read_in_place() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_default_on(&ON, "LEONIDA_PIECES_READ_IN_PLACE", "geometry pieces' system copies are read where they lie")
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

/// Whether the bytes of a large buffer object are staged by a thread beside the
/// one that closed its write lock (`crate::shadow`, `crate::buswrite::STAGED`;
/// off by default). Not in diagnostics builds, whose check hashes the bytes at
/// the close.
#[inline]
pub(crate) fn closes_beside() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    !cfg!(feature = "diagnostics")
        && *ON.get_or_init(|| {
            let on = leonida_core::switch::on("LEONIDA_CLOSES_BESIDE");
            tracing::info!(on, "perf: a large buffer's bytes are staged beside the thread that closed its lock (LEONIDA_CLOSES_BESIDE)");
            on
        })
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
    use super::{WriterWhy, deep_level, default_on_value, flag_asked, flag_on, source, writer_asked, writer_choice, writer_decided};
    use crate::cardmem::{CardMemory, CardSaid};
    use std::ffi::{OsStr, OsString};
    use std::sync::OnceLock;

    /// Prebuilt compaction is on by default on NVIDIA cards but the RTX 50.
    #[test]
    fn prebuilt_compaction_defaults_off_on_blackwell_and_other_vendors() {
        assert!(super::compact_prebuilt_by_default(true, false));
        assert!(!super::compact_prebuilt_by_default(true, true));
        assert!(!super::compact_prebuilt_by_default(false, false));
        assert!(!super::compact_prebuilt_by_default(false, true));
    }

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

    /// Off unless asked for, read through the switch reader of the
    /// optimizations off by default (whose values `flag_asked` holds).
    #[test]
    fn the_fed_heaps_light_counters_are_off_unless_asked_for() {
        if std::env::var_os("LEONIDA_FED_LIGHT_COUNTERS").is_none() {
            assert!(!super::fed_light_counters(), "LEONIDA_FED_LIGHT_COUNTERS is off by default");
        }
        let source = include_str!("perf_flags.rs").replace("\r\n", "\n");
        let from = source.find("\npub(crate) fn fed_light_counters() -> bool {\n").expect("the switch");
        let switch = &source[from..from + source[from..].find("\n}\n").expect("its end")];
        assert!(switch.contains("env_asked(&ON, \"LEONIDA_FED_LIGHT_COUNTERS\","), "{switch}");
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

    #[test]
    fn the_long_write_back_goes_whole_unless_asked() {
        use super::{FedChanged, fed_changed_of};
        let of = |v: &str| fed_changed_of(Some(OsStr::new(v)));
        assert_eq!((fed_changed_of(None), of(""), of("0"), of("off")), (FedChanged::Off, FedChanged::Off, FedChanged::Off, FedChanged::Off));
        assert_eq!((of("1"), of(" on ")), (FedChanged::On, FedChanged::On));
        assert_eq!((of("look"), of(" Look\r\n")), (FedChanged::Look, FedChanged::Look));
    }

    #[test]
    fn the_memory_a_pool_keeps_is_given_zeros_unless_turned_off() {
        use super::{ZeroPool, zero_pool_of};
        let of = |v: &str| zero_pool_of(Some(OsStr::new(v)));
        assert_eq!((zero_pool_of(None), of(""), of("1")), (ZeroPool::On, ZeroPool::On, ZeroPool::On));
        assert_eq!((of("0"), of(" off ")), (ZeroPool::Off, ZeroPool::Off));
        assert_eq!((of("look"), of(" Look\r\n")), (ZeroPool::Look, ZeroPool::Look));
    }

    /// The switches measured useful are on when their variable is not set,
    /// and off with `0` (read from the environment, so only when the test
    /// process left them unset or set to `0`).
    #[test]
    fn the_measured_switches_follow_their_variable() {
        let flags: [(&str, fn() -> bool); 75] = [
            ("LEONIDA_STREAM_KEEP_COMMIT", super::stream_keep_commit),
            ("LEONIDA_FED_SAME_CARDS", super::fed_same_cards),
            ("LEONIDA_TEXHEAP_NARROW_SEARCH", super::texheap_narrow_search),
            ("LEONIDA_TEXHEAP_INFO_CACHE", super::texheap_info_cache),
            ("LEONIDA_ASYNC_RESIDENT", super::async_resident),
            ("LEONIDA_STREAM_HISTORY", super::stream_history),
            ("LEONIDA_PLACED_READY", super::placed_ready),
            ("LEONIDA_SHADOW_SLABS", super::shadow_slabs),
            ("LEONIDA_SHADOW_SLAB_REUSE", super::shadow_slab_reuse),
            ("LEONIDA_MERGE_AROUND_TAKEN", super::merge_around_taken),
            ("LEONIDA_SLAB_MAKE_APART", super::slab_make_apart),
            ("LEONIDA_SLAB_HEAP_AHEAD", super::slab_heap_ahead),
            ("LEONIDA_COPY_SOURCE_BARRIER", super::copy_source_barrier),
            ("LEONIDA_DESCRIPTOR_READ_PARK", super::descriptor_read_park),
            ("LEONIDA_RT_WRITE_RECHECK", super::rt_write_recheck),
            ("LEONIDA_HEAP_RETRY", super::heap_retry),
            ("LEONIDA_MIPS_KEEP_COMPLETE", super::mips_keep_complete),
            ("LEONIDA_MIPS_REPAIR", super::mips_repair),
            ("LEONIDA_MIPS_TEXTURE_AHEAD", super::mips_texture_ahead),
            ("LEONIDA_SINGLE_VIEWS_FRESH", super::single_views_fresh),
            ("LEONIDA_MIPS_TRIM_TRY", super::mips_trim_try),
            ("LEONIDA_WC_DEMAND_FAST", super::wc_demand_fast),
            ("LEONIDA_DESC_FAST", super::desc_fast),
            ("LEONIDA_GUEST_READ_FAST", super::guest_read_fast),
            ("LEONIDA_RT_PREBUILD_MEMO", super::rt_prebuild_memo),
            ("LEONIDA_RT_ONE_READ", super::rt_one_read),
            ("LEONIDA_RT_RANGE_ENDS", super::rt_range_ends),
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
            ("LEONIDA_RESIZE_LET_GO", super::resize_let_go),
            ("LEONIDA_RESET_TARGET_VIEWS", super::reset_target_views),
            ("LEONIDA_RESIZE_ROOM_FIRST", super::resize_room_first),
            ("LEONIDA_RESIZE_KEEP_POOL", super::resize_keep_pool),
            ("LEONIDA_RESIZE_AGAIN", super::resize_again),
            ("LEONIDA_RESIZE_ASK_ROOM", super::resize_ask_room),
            ("LEONIDA_LIST_TAKE_GUARD", super::list_take_guard),
            ("LEONIDA_STAGE_EXITED_THREADS", super::stage_exited_threads),
            ("LEONIDA_PIECES_ROOM_SPLIT", super::pieces_room_split),
            ("LEONIDA_PIECES_PAGE_RELEASE", super::pieces_page_release),
            ("LEONIDA_RT_PARALLEL_BLAS", super::rt_parallel_blas),
            ("LEONIDA_SMART_SPLIT", super::smart_split),
            ("LEONIDA_WHOLE_DISPATCHES", super::whole_dispatches),
            ("LEONIDA_DISPATCH_WATCH", super::dispatch_watch),
            ("LEONIDA_MIPS_SEQ_APART", super::mips_seq_apart),
            ("LEONIDA_MIPS_SEND_WAVES", super::mips_send_waves),
            ("LEONIDA_MIPS_SHOWS_TOGETHER", super::mips_shows_together),
            ("LEONIDA_VIEW_PASS_INDEX", super::view_pass_index),
            ("LEONIDA_LIST_BYTE_VIEWS", super::list_byte_views),
            ("LEONIDA_TABLE_READ_BATCH", super::table_read_batch),
            ("LEONIDA_STAGED_MEMO", super::staged_memo),
            ("LEONIDA_TABLES_KEPT_STREAMING", super::tables_kept_streaming),
            ("LEONIDA_STAND_PREFETCH", super::stand_prefetch),
            ("LEONIDA_STAGE_TOUCH_SELDOM", super::stage_touch_seldom),
            ("LEONIDA_TRANSIENT_LEARN", super::transient_learn),
            ("LEONIDA_TABLES_BY_LAYOUT", super::tables_by_layout),
            ("LEONIDA_COUNTS_TOGETHER", super::counts_together),
            ("LEONIDA_DESCRIPTOR_COARSE_STRIPES", super::coarse_stripes),
            ("LEONIDA_PIECES_READ_IN_PLACE", super::pieces_read_in_place),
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

    /// A discrete card of `mb` MiB of its own memory.
    fn discrete(mb: u64) -> Option<CardMemory> {
        Some(CardMemory { mb, uma: false })
    }

    /// A card of `mb` MiB that shares the PC's memory.
    fn uma(mb: u64) -> Option<CardMemory> {
        Some(CardMemory { mb, uma: true })
    }

    /// The bus writer's switch from the raw value `raw` on `card`: on, and why.
    fn writer(raw: Option<&str>, card: Option<CardMemory>) -> (bool, WriterWhy) {
        let c = writer_choice(raw.map(OsStr::new), || card);
        (c.on, c.why)
    }

    /// The bus writer's switch unset, empty or blank: on only for a discrete
    /// card of more than 8.5 GiB (8704 MiB) of its own memory; off at 8704
    /// MiB and under (8 GB cards), on a card that shares the PC's memory,
    /// and where the card is not known.
    #[test]
    fn the_bus_writer_unset_is_on_only_for_discrete_cards_over_8_5_gib() {
        for raw in [None, Some(""), Some(" "), Some("\r\n")] {
            for mb in [24576, 16384, 12288, 8705] {
                assert_eq!(writer(raw, discrete(mb)), (true, WriterWhy::LargeCard), "{raw:?}, {mb} MiB");
            }
            for mb in [8704, 8192, 8188, 6144, 2048] {
                assert_eq!(writer(raw, discrete(mb)), (false, WriterWhy::SmallCard), "{raw:?}, {mb} MiB");
            }
            for mb in [512, 8192, 16384, 24576] {
                assert_eq!(writer(raw, uma(mb)), (false, WriterWhy::Uma), "{raw:?}, UMA {mb} MiB");
            }
            assert_eq!(writer(raw, None), (false, WriterWhy::NotKnown), "{raw:?}, the card not known");
        }
        assert_eq!(writer_choice(None, || discrete(24576)).card, CardSaid::Known(CardMemory { mb: 24576, uma: false }));
        assert_eq!(writer_choice(None, || None).card, CardSaid::NotKnown);
    }

    /// The bus writer's switch set wins whatever the card, read as today
    /// (`0`, `off`, `false`, `no` off, any other value on), and the card is
    /// then not asked.
    #[test]
    fn the_bus_writer_set_wins_whatever_the_card() {
        let cards = [discrete(24576), discrete(8705), discrete(8704), discrete(8192), uma(16384), None];
        for card in cards {
            for v in ["0", "off", "OFF", "false", "No", " 0 ", "off\r\n"] {
                assert_eq!(writer(Some(v), card), (false, WriterWhy::Set), "{v:?} on {card:?}");
            }
            for v in ["1", "on", "true", "YES", " 1 ", "2", "bogus"] {
                assert_eq!(writer(Some(v), card), (true, WriterWhy::Set), "{v:?} on {card:?}");
            }
        }
        for v in ["0", "1"] {
            let c = writer_choice(Some(OsStr::new(v)), || panic!("the card asked with the variable set to {v:?}"));
            assert_eq!(c.card, CardSaid::NotRead);
        }
    }

    /// The bus writer's switch is decided once for the run, by the first ask
    /// that knows the host (the host's making asks with its card), and
    /// never before the host is made: an ask then gets the switch as on a
    /// card not known (off unless the variable turns it on) and leaves the
    /// decision to the host. After it every ask gets that decision, nothing
    /// read again.
    #[test]
    fn the_bus_writers_switch_is_decided_once_and_never_before_the_host() {
        let unset = || None::<OsString>;
        let cell = OnceLock::new();
        assert!(!writer_asked(&cell, unset, || false, || panic!("the card asked before the host")), "before the host, unset: off");
        assert!(
            writer_asked(&cell, || Some(OsString::from("1")), || false, || panic!("the card asked before the host")),
            "before the host, set: its value"
        );
        assert_eq!(cell.get(), None, "nothing decided before the host");
        // The host's making decides, with its card.
        assert!(writer_decided(&cell, unset, || discrete(24576)), "a 24 GiB card: on");
        assert_eq!(cell.get(), Some(&true));
        // Every later ask: that decision, nothing read again.
        assert!(writer_asked(&cell, || panic!("the variable read again"), || panic!("the host asked again"), || panic!("the card asked again")));
        assert!(writer_decided(&cell, || panic!("the variable read again"), || panic!("the card asked again")));
        // Where nothing was decided at the host's making (not in a run: the
        // host's making decides or settles it either way), the first ask once
        // the host is made decides with the host's card.
        for (mb, on) in [(24576, true), (8192, false)] {
            let after = OnceLock::new();
            assert_eq!(writer_asked(&after, unset, || true, || discrete(mb)), on, "{mb} MiB");
            assert_eq!(after.get(), Some(&on));
            assert_eq!(
                writer_asked(&after, || panic!("the variable read again"), || panic!("the host asked again"), || panic!("the card asked again")),
                on
            );
        }
    }

    /// Both readers of the bus writer's switch, the host's making (with its
    /// card, `Host::create`, or settled off where the host is turned away)
    /// and the uploads in place (`crate::shadow`'s `host_copy_writer`), ask
    /// one decision: one cell, these three functions alone; the variable's
    /// name is written once.
    #[test]
    fn both_readers_of_the_bus_writers_switch_ask_one_decision() {
        let source = include_str!("perf_flags.rs").replace("\r\n", "\n");
        let code = &source[..source.find("\n#[cfg(test)]\nmod tests {").expect("the tests")];
        let squeezed = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let body = |head: &str| {
            let from = code.find(head).unwrap_or_else(|| panic!("{head}"));
            squeezed(&code[from..from + code[from..].find("\n}\n").expect("its end")])
        };
        assert!(
            body("\npub(crate) fn hostcopy_inplace_async_for(").contains("writer_decided(&WRITER, || std::env::var_os(WRITER_VAR), card)"),
            "the host's making"
        );
        assert!(body("\npub(crate) fn hostcopy_inplace_async_away(").contains("writer_away(&WRITER, why);"), "a host turned away");
        assert!(
            body("\npub(crate) fn hostcopy_inplace_async() -> bool {").contains(
                "writer_asked(&WRITER, || std::env::var_os(WRITER_VAR), || crate::host::host_if_initialized().is_some(), crate::cardmem::host_card)"
            ),
            "the uploads in place"
        );
        assert_eq!(code.matches("&WRITER").count(), 3, "the cell asked by those three alone");
        assert_eq!(code.matches("\"LEONIDA_HOSTCOPY_INPLACE_ASYNC\"").count(), 1, "the variable named once: WRITER_VAR");
    }

    /// Keeps the fields of each line logged at info or above on the test's
    /// thread, as `name=value` (strings unquoted), the message apart. As the
    /// host's tests' `Lines`, which keeps the message alone.
    struct Fields(std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>);

    impl tracing::Subscriber for Fields {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() <= tracing::Level::INFO
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            #[derive(Default)]
            struct Said {
                message: String,
                fields: Vec<String>,
            }
            impl tracing::field::Visit for Said {
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    self.fields.push(format!("{}={value}", field.name()));
                }

                fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                    if field.name() == "message" {
                        self.message = format!("{value:?}");
                    } else {
                        self.fields.push(format!("{}={value:?}", field.name()));
                    }
                }
            }
            let mut said = Said::default();
            event.record(&mut said);
            self.0.lock().unwrap_or_else(|e| e.into_inner()).push((said.message, said.fields.join(" ")));
        }

        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// The bus writer's start-up line, once per decision: on or off, set or
    /// by default (or not read, on a host turned away), why, the card's MiB
    /// and whether it is UMA (not read where the variable is set or the host
    /// turned away).
    #[test]
    fn the_bus_writers_start_up_line_says_on_or_off_set_or_default_why_and_the_card() {
        use super::{WriterAway, writer_away};
        let logged = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        // While a single subscriber lives, tracing caches a line's interest from the default of the thread that reaches
        // it first: a test without one would turn the line off for this one. With two it asks them all.
        let _second = tracing::Dispatch::new(Fields(Default::default()));
        tracing::subscriber::with_default(Fields(logged.clone()), || {
            std::thread::spawn(|| writer_decided(&OnceLock::new(), || None, || None)).join().unwrap();
            let cases: [(Option<&str>, Option<CardMemory>); 6] =
                [(None, discrete(24576)), (None, discrete(8192)), (None, uma(16384)), (None, None), (Some("0"), discrete(24576)), (Some("1"), discrete(8192))];
            for (raw, card) in cases {
                let cell = OnceLock::new();
                writer_decided(&cell, || raw.map(OsString::from), || card);
                writer_decided(&cell, || panic!("the variable read again"), || panic!("the card asked again"));
            }
            for why in [WriterAway::InPlaceOff, WriterAway::NoGpuUploadHeaps, WriterAway::Wine] {
                let cell = OnceLock::new();
                writer_away(&cell, why);
                writer_away(&cell, why);
            }
        });
        let logged = logged.lock().unwrap();
        let message = "perf: host copies written in place by the bus writer's thread, not at the title's events \
                       (LEONIDA_HOSTCOPY_INPLACE_ASYNC; unset, on for discrete cards over 8.5 GiB)";
        assert!(logged.iter().all(|(m, _)| m == message), "{logged:?}");
        let fields: Vec<&str> = logged.iter().map(|(_, f)| f.as_str()).collect();
        assert_eq!(
            fields,
            [
                "on=true source=default reason=card over 8.5 GiB card_mb=24576 uma=no",
                "on=false source=default reason=card of 8.5 GiB or less card_mb=8192 uma=no",
                "on=false source=default reason=card sharing the PC's memory (UMA) card_mb=16384 uma=yes",
                "on=false source=default reason=card not known card_mb=not known uma=not known",
                "on=false source=set reason=set card_mb=not read uma=not read",
                "on=true source=set reason=set card_mb=not read uma=not read",
                "on=false source=not read reason=host copies not written in place on this host: LEONIDA_HOSTCOPY_INPLACE off card_mb=not read uma=not read",
                "on=false source=not read reason=host copies not written in place on this host: no GPU_UPLOAD heaps card_mb=not read uma=not read",
                "on=false source=not read reason=host copies not written in place on this host: under Wine card_mb=not read uma=not read",
            ],
            "one line per decision, none for the asks after it"
        );
    }

    /// The switches the measured settings leave off (read from the
    /// environment, as above).
    #[test]
    fn the_switches_left_out_of_the_measured_settings_are_off() {
        let flags: [(&str, fn() -> bool); 5] = [
            ("LEONIDA_OPT_FENCE_WAIT", super::opt_fence_wait),
            ("LEONIDA_COPY_SLAB_REUSE", super::copy_slab_reuse),
            ("LEONIDA_COPY_BATCH_BARRIERS", super::copy_batch_barriers),
            ("LEONIDA_COPY_EARLY", super::copy_early),
            ("LEONIDA_BUSWRITE_WAIT_AT_SEND", super::buswrite_wait_at_send),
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

    #[test]
    fn the_zeros_at_discards_are_off_all_needed_or_looked_at() {
        use super::DiscardZero::{All, Look, Need, Off};
        let of = |v: &str| super::discard_zero_of(Some(OsStr::new(v)));
        assert_eq!(super::discard_zero_of(None), Off);
        assert_eq!(["", "0", "off", "needs"].map(of), [Off; 4]);
        assert_eq!(["1", " On "].map(of), [All; 2]);
        assert_eq!(["need", " NEED", "look"].map(of), [Need, Need, Look]);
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
    fn the_answers_kept_are_four_to_sixty_four() {
        use super::kept_answers_of as of;
        assert_eq!([None, Some(""), Some("many"), Some(" 16 ")].map(of), [16; 4]);
        assert_eq!([Some("0"), Some("4"), Some("32"), Some("1000")].map(of), [4, 4, 32, 64]);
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
