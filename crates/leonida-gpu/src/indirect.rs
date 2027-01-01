//! Indirect execution's arguments, bounded before the GPU reads them. The
//! title's own compute passes write most of them; a pass we drop or
//! translate wrongly leaves whatever the memory held, and a draw of four
//! billion vertices or a dispatch past the host's limits runs until the
//! host resets the display driver. So active records are copied and clamped
//! on the GPU into a device-local scratch buffer, just before execution, by a
//! compute shader of ours (HLSL compiled by the system's compiler; a 5.1
//! shader with its root signature inside), leaving the title's argument and
//! count buffers untouched.
//!
//! Each clamp of a recording writes a place of the list's scratch buffer
//! of its own (`HostList::indirect_slot`), which stays in the common state
//! as the host copies do: what orders the record's write before the
//! clamp's read is the title's barrier to execute-indirect, widened to the
//! clamp's compute read (`crate::barriers` `Read::widen`), and the clamp's
//! write before the fetch one global barrier after it
//! (`crate::barriers::Wait::ClampAfter`). The budget's words are touched
//! by atomics only (in the source below), between clamps unordered. The
//! executions that read the scratch record no barrier of their own.
//!
//! When a count buffer is given, threads at or past `min(max, count)` return
//! immediately without charging the list's budget or reading uninitialized
//! tail slots. Each list has a budget (2^27 vertex instances or threads,
//! groups counted as 64 threads, mesh groups as 128): active records past it
//! run empty, saturating without 32-bit wraparound so a list of thousands of
//! garbage records cannot run for seconds either.
//!
//! A draw record of 2^23 or more vertices or indices an instance, and a
//! mesh record over 65,535 groups, is a slot the title has not filled (it
//! leaves all ones there): such a record runs empty and charges nothing.
//!
//! shortcut: the bounds (below 2^23 vertices an instance, 2^26 vertex
//! instances, 65,535 groups per dimension and 2^20 per dispatch,
//! one-dimensional mesh dispatches, the budget) cut legitimate work beyond them; raise them if
//! the title needs more.
//!
//! A dispatch of the title's may ask for more groups in x than Direct3D 12 allows (65,535). A card
//! may run them all the same, and is asked at the start ([`whole`]); where it does not, the programs
//! whose record can pass the limit ([`LONG`]) run in parts ([`bound_split`]). What a record asks in
//! play is looked at now and then ([`watch`]). One program's direct dispatch can ask for more in y: it
//! is folded into z ([`fold`]).

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::barriers::ComputePass;
use crate::host::{HostList, host};

pub(crate) mod watch;
mod whole;

// Written for both compilers `D3DCompile` may be: Microsoft's and, under
// Wine, vkd3d-shader's, which lacks `ByteAddressBuffer`/`RWByteAddressBuffer`
// methods, `[allow_uav_condition]`, and embedded `[RootSignature(...)]`.
// Root SRVs/UAVs take structured word buffers identically.
const SOURCE: &str = r#"
cbuffer Record : register(b0) {
    uint kind;
    uint stride;
    uint records;
    uint args_offset;
    // Bit 0: a count buffer bounds the records. Bit 2: one dispatch,
    // written as SPLIT records of at most 65,535 groups in x each. Bit 3:
    // the check below.
    uint has_count;
    // (In the check: the program's tag.)
    uint count_offset;
};
StructuredBuffer<uint> src_args : register(t0);
StructuredBuffer<uint> count_buf : register(t1);
RWStructuredBuffer<uint> dst_args : register(u0);
// The list's work so far (vertex instances, threads): past the budget,
// records run empty.
RWStructuredBuffer<uint> budget : register(u1);
static const uint BUDGET = 1u << 27;
// The vertices or indices an instance from which a draw record runs empty.
static const uint MOST_DRAW = 1u << 23;
// Groups of one dispatch; more run empty.
static const uint GROUPS = 1u << 20;
static const uint SPLIT = 8;
// Each group charges the budget once: the costs of its records go here,
// one thread charges their sum, saturating as each record would in lane
// order, and every thread then reads whether its own record fitted. A
// compare and swap per record, 64 threads racing for one word, cost a
// round for each record, and in memory the CPU maps (where the
// budget was) every atomic crosses the bus on a card of its own.
groupshared uint costs[64];
groupshared uint fits[64];
groupshared uint group_all_fit;
groupshared uint largest_asked;
groupshared uint all_asked;
groupshared uint changed_count;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID, uint gi : SV_GroupIndex) {
    uint eff_count = records;
    // Bit 3: the check of one dispatch record executed as made (one group,
    // diagnostics): budget word 7 counts a record that asks more than
    // 65,535 groups in a dimension, word 8 takes the largest x, word 9 the
    // tag of a program whose record did. No record is active then: nothing
    // else is charged or written.
    if ((has_count & 8u) != 0) {
        if (id.x == 0) {
            uint at = args_offset / 4u;
            uint3 given = uint3(src_args[at], src_args[at + 1u], src_args[at + 2u]);
            uint was;
            if (max(given.x, max(given.y, given.z)) > 65535u) {
                InterlockedAdd(budget[7], 1u, was);
                InterlockedMax(budget[9], count_offset, was);
            }
            InterlockedMax(budget[8], given.x, was);
        }
        eff_count = 0;
    }
    bool split = (has_count & 4u) != 0;
    if ((has_count & 1u) != 0) {
        eff_count = min(eff_count, count_buf[count_offset / 4u]);
    }
    // Threads past the records take part in the group's charge (cost 0)
    // and store nothing.
    bool active = id.x < eff_count;
    uint stride_words = stride / 4u;
    uint src_at = (args_offset / 4u) + id.x * stride_words;
    uint dst_at = id.x * stride_words;
    uint rkind = kind;
    uint cost = 0;
    uint asked = 0;
    uint2 draw_counts = uint2(0, 0);
    uint3 groups = uint3(0, 0, 0);
    uint3 orig = uint3(0, 0, 0);
    if (gi == 0) {
        largest_asked = 0;
        all_asked = 0;
        changed_count = 0;
        group_all_fit = 0;
    }
    if (active && rkind <= 1) {
        // Draws: vertex or index count, then instances.
        uint2 want = uint2(src_args[src_at], src_args[src_at + 1u]);
        orig = uint3(want.x, want.y, 0u);
        // A record of MOST_DRAW vertices or indices an instance, or more, is
        // no draw of the title's (a slot it has not filled): it runs empty
        // and charges nothing (a window checker found 90 records of 2^24
        // vertices in one list).
        if (want.x >= MOST_DRAW) {
            want = uint2(0, 0);
        }
        uint count = want.x;
        uint instances = min(want.y, (1u << 26) / max(count, 1u));
        cost = count * instances;
        draw_counts = uint2(count, instances);
    } else if (active && rkind == 2) {
        uint3 given = uint3(src_args[src_at], src_args[src_at + 1u], src_args[src_at + 2u]);
        orig = given;
        uint3 g = min(given, uint3(65535u, 65535u, 65535u));
        // In parts: one dimension, and not the garbage of an argument
        // nothing wrote.
        if (split && g.y <= 1u && g.z <= 1u && given.x <= GROUPS) {
            g.x = min(given.x, SPLIT * 65535u);
        }
        // x * y fits 32 bits; the whole count may not.
        if (g.z != 0 && g.x * g.y > GROUPS / g.z) {
            g = uint3(0, 0, 0);
        }
        // A dispatch in parts is bounded above, by what the parts hold, and
        // charges nothing: a list with every program of a picture of
        // 3840x2160 that runs in parts would have spent the budget before
        // its last ones, which then ran empty.
        cost = split ? 0u : g.x * g.y * g.z * 64u;
        groups = g;
    } else if (active) {
        // Mesh dispatches: the console's are one-dimensional.
        uint3 g = uint3(src_args[src_at], src_args[src_at + 1u], src_args[src_at + 2u]);
        orig = g;
        // A record over the most a dispatch runs is a slot the title has
        // not filled (all ones): empty, and not counted as asked either.
        // As 65,535 groups, its meshlets would read through the garbage
        // beside it, past every buffer.
        if (g.x > 65535u) {
            g = uint3(0, 0, 0);
        }
        asked = g.x;
        g = uint3(g.x, min(g.y, 1u), min(g.z, 1u));
        cost = g.x * g.y * g.z * 128u;
        groups = g;
    }
    costs[gi] = cost;
    GroupMemoryBarrierWithGroupSync();
    if (active && rkind > 2 && asked != 0) {
        // Diagnostics, in the budget buffer's next words (below): the
        // largest group count a mesh record asked for, and the groups
        // asked in all.
        uint was;
        InterlockedMax(largest_asked, asked, was);
        InterlockedAdd(all_asked, min(asked, 1u << 24), was);
    }
    // The group's own records: none for a group past a count buffer's
    // count (an execution may ask for thousands and count a few), which
    // touches the budget not at all, as its threads did not before.
    uint first = id.x - gi;
    uint n = eff_count > first ? min(64u, eff_count - first) : 0u;
    if (gi == 0 && n > 0) {
        // Pre-sum the group's cost once, breaking immediately with sticky
        // `BUDGET + 1u` on overflow so `BUDGET - total_cost` can never
        // underflow or wrap 32-bit unsigned arithmetic. When the whole group
        // fits, the CAS retries in O(1) and skips the per-record `fits[]`
        // pass; otherwise we fall back to the exact lane-order saturating walk.
        uint total_cost = 0;
        for (uint j = 0; j < n; j++) {
            uint c = costs[j];
            if (c > BUDGET - total_cost) {
                total_cost = BUDGET + 1u;
                break;
            }
            total_cost += c;
        }
        if (total_cost == 0) {
            group_all_fit = 1u;
        } else {
            uint before;
            InterlockedOr(budget[0], 0, before);
            bool all_fit = false;
            while (before < BUDGET) {
                uint next;
                if (total_cost <= BUDGET - before) {
                    next = before + total_cost;
                    all_fit = true;
                } else {
                    all_fit = false;
                    next = before;
                    for (uint j = 0; j < n; j++) {
                        uint c = costs[j];
                        if (c > 0 && next < BUDGET) {
                            next = (BUDGET - next <= c) ? BUDGET : (next + c);
                        }
                    }
                }
                if (next == before) break;
                uint prev;
                InterlockedCompareExchange(budget[0], before, next, prev);
                if (prev == before) break;
                before = prev;
            }
            if (all_fit && before < BUDGET) {
                group_all_fit = 1u;
            } else {
                uint at = before;
                for (uint k = 0; k < n; k++) {
                    uint c = costs[k];
                    uint fit = 1;
                    if (c > 0) {
                        fit = (at < BUDGET && BUDGET - at >= c) ? 1u : 0u;
                        at = (at >= BUDGET || BUDGET - at <= c) ? BUDGET : (at + c);
                    }
                    fits[k] = fit;
                }
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    bool over = active && group_all_fit == 0u && fits[gi] == 0u;
    if (active) {
        // Diagnostics, budget words 5 and 6: aggregate changed records in
        // group-shared memory instead of issuing per-thread global atomics,
        // reusing the cached original words instead of re-reading src_args.
        bool changed;
        if (rkind <= 1) {
            uint2 out2 = over ? uint2(0, 0) : draw_counts;
            changed = out2.x != orig.x || out2.y != orig.y;
        } else {
            uint3 out3 = over ? uint3(0, 0, 0) : groups;
            changed = out3.x != orig.x || out3.y != orig.y || out3.z != orig.z;
        }
        if (changed) {
            uint was;
            InterlockedAdd(changed_count, 1u, was);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (gi == 0 && n > 0) {
        uint was;
        if (rkind > 2 && all_asked != 0) {
            InterlockedMax(budget[1], largest_asked, was);
            InterlockedAdd(budget[2], all_asked, was);
        }
        InterlockedAdd(budget[6], n, was);
        if (changed_count != 0) {
            InterlockedAdd(budget[5], changed_count, was);
        }
    }
    if (!active) {
        return;
    }
    if (rkind <= 1) {
        if (over) {
            draw_counts = uint2(0, 0);
        }
        dst_args[dst_at] = draw_counts.x;
        dst_args[dst_at + 1u] = draw_counts.y;
        for (uint off = 2u; off < stride_words; off += 1u) {
            dst_args[dst_at + off] = src_args[src_at + off];
        }
    } else {
        if (over) {
            groups = uint3(0, 0, 0);
        }
        if (split) {
            for (uint part = 0; part < SPLIT; part++) {
                uint before = part * 65535u;
                uint x = groups.x > before ? min(groups.x - before, 65535u) : 0u;
                dst_args[dst_at + part * 3u] = x;
                dst_args[dst_at + part * 3u + 1u] = groups.y;
                dst_args[dst_at + part * 3u + 2u] = groups.z;
            }
            return;
        }
        dst_args[dst_at] = groups.x;
        dst_args[dst_at + 1u] = groups.y;
        dst_args[dst_at + 2u] = groups.z;
        for (uint off = 3u; off < stride_words; off += 1u) {
            dst_args[dst_at + off] = src_args[src_at + off];
        }
    }
}
"#;

struct Clamp {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Clamp {}
// SAFETY: as above.
unsafe impl Sync for Clamp {}

fn clamp() -> Option<&'static Clamp> {
    static CLAMP: std::sync::OnceLock<Option<Clamp>> = std::sync::OnceLock::new();
    CLAMP
        .get_or_init(|| match make() {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!(error = %e, "no argument clamp: indirect execution dropped");
                None
            }
        })
        .as_ref()
}

/// Makes the clamp ahead of the first indirect execution ([`clamp`]), from a
/// thread the host starts once it stands: it waits for the host, then
/// compiles.
pub(crate) fn warm() {
    let made = std::time::Instant::now();
    if clamp().is_some() {
        tracing::info!(ms = made.elapsed().as_millis() as u64, "indirect execution: argument clamp made ahead");
    }
    if let Some(host) = host() {
        whole::ask(&host.device);
        watch::warm(host);
    }
}

fn make() -> windows::core::Result<Clamp> {
    let device = &host().ok_or_else(windows::core::Error::empty)?.device;
    make_for(device)
}

fn make_for(device: &ID3D12Device) -> windows::core::Result<Clamp> {
    make_from(device, SOURCE)
}

/// Makes and lets go a compute pipeline no start made before, never dispatched
/// (`crate::drivercache::warm`): it stores a number that is the time.
pub(crate) fn new_every_start() -> windows::core::Result<()> {
    let device = &host().ok_or_else(windows::core::Error::empty)?.device;
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos() as u64;
    let source = format!(
        "RWByteAddressBuffer dst : register(u0); [numthreads(1, 1, 1)] void main() {{ dst.Store2(0, uint2({}u, {}u)); }}",
        now as u32,
        (now >> 32) as u32
    );
    make_from(device, &source).map(drop)
}

/// The clamp compiled from `source`.
fn make_from(device: &ID3D12Device, source: &str) -> windows::core::Result<Clamp> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; out pointers ours.
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("clamp"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        if let Some(errors) = errors {
            // SAFETY: the blob's own bytes.
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            tracing::warn!("argument clamp: its shader did not compile: {}", String::from_utf8_lossy(text));
        }
        return Err(e);
    }
    let code = code.ok_or_else(windows::core::Error::empty)?;
    let root = root_signature(device)?;
    // SAFETY: the blob's own bytes.
    unsafe {
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        let pso = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytes.as_ptr().cast(),
                BytecodeLength: bytes.len(),
            },
            ..Default::default()
        })?;
        Ok(Clamp { root, pso })
    }
}

/// Constants b0 (six words), SRVs t0..t1, and UAVs u0..u1.
fn root_signature(device: &ID3D12Device) -> windows::core::Result<ID3D12RootSignature> {
    crate::host::root_signature_from_params(
        device,
        &[
            crate::host::root_param_constants(0, 6),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 1),
        ],
    )
}

/// Minimum record byte stride for a supported PC indirect argument `kind`.
fn min_stride(kind: u32) -> Option<u32> {
    match kind {
        0 => Some(16),
        1 => Some(20),
        2 | 10 => Some(12),
        _ => None,
    }
}

/// Validates record alignment and returns the scratch byte size `stride * records`.
fn validate_layout(
    (kind, stride, records): (u32, u32, u32),
    src_offset: u64,
    count_offset: Option<u64>,
) -> Option<u64> {
    let min = min_stride(kind)?;
    if stride < min || !stride.is_multiple_of(4) || !src_offset.is_multiple_of(4) {
        return None;
    }
    if count_offset.is_some_and(|off| !off.is_multiple_of(4)) {
        return None;
    }
    let bytes = u64::from(stride).checked_mul(u64::from(records))?;
    (bytes <= u64::from(u32::MAX)).then_some(bytes)
}

/// The parts [`bound_split`] makes of a dispatch, the most groups of each,
/// and the bytes between them. Six parts hold 8 groups for each 16x16 tile at
/// every render size the layer gives (153,920 at 2960x1664, 259,200 at
/// 3840x2160 and 345,600 at 5120x2160: from another port, docs/credits.md);
/// eight, the 520,092 the rays of the screen's probes were seen to ask at
/// 3840x2160 with the lighting above the console's (`LEONIDA_RT_GI_ULTRA`).
/// A record over what the parts hold runs that much, and one of more than
/// 2^20 groups, which nothing wrote, its first 65,535 (the clamp).
pub(crate) const SPLIT: u32 = 8;
/// The parts executed in a picture of at most 3840x2160: its 240x136 tiles
/// (rows rounded up) are 261,120 groups, 1,020 under the 262,140 these hold.
/// The others would run empty ([`parts_in`]).
const PARTS_IN_4K: u32 = 4;
pub(crate) const PART: u32 = 65_535;
pub(crate) const PART_BYTES: u64 = 12;

/// Records, in `list`, the non-destructive clamp of the record at `src` of
/// one dispatch that a program with a group base runs
/// (`leonida_shader::emit::USER_GROUP_BASE`), one of [`LONG`], into a
/// device-local scratch buffer ([`record_clamp_at`]): [`SPLIT`]
/// records follow each
/// other in the scratch buffer, of which the first has the first [`PART`]
/// groups in x and the next the ones after (empty if there are none). The
/// console runs 115,200 groups in one dispatch (the title's final
/// gather of indirect light: 8 for each 16x16 tile of 2560x1440); clamped
/// to what the host runs, the tiles at the bottom of the screen kept what
/// they showed before. The scratch buffer, and where in it the records are.
pub(crate) fn bound_split(list: &HostList, src: (&ID3D12Resource, u64)) -> Option<(ID3D12Resource, u64)> {
    let spec = (2, 12, 1);
    validate_layout(spec, src.1, None)?;
    let (c, budget) = (clamp()?, list.budget()?);
    let bytes = u64::from(SPLIT) * PART_BYTES;
    let (dst, at) = list.indirect_slot(bytes)?;
    clamp_into_at(list, c, (&dst, at), budget, src, None, spec, IN_PARTS).then_some((dst, at))
}

/// The program whose dispatches are held to the clamp's limits on every card, direct ones ([`cap_direct`]) and
/// indirect ones ([`bound_capped`]): `ptfx_CS_PreRenderViewportSprite`, the screen's particles. In a GPL-3.0-or-later
/// port two cards were lost in it during explosions, once behind each kind of dispatch: its record is not one with a
/// bound that was read ([`Bound::Unread`]).
const CAPPED: &str = "186de5778eb555c8";

/// Whether the dispatches of the program `hash` are held to the clamp's limits (asked once a pipeline:
/// `HostPipeline::capped`).
pub(crate) fn capped(hash: &str) -> bool {
    hash.eq_ignore_ascii_case(CAPPED)
}

/// The most groups of one dispatch, as the clamp has it (`GROUPS` in its source); one of more runs empty.
const MOST_GROUPS: u64 = 1 << 20;

/// What the clamp makes of one record, for a direct dispatch of [`CAPPED`]: at most [`PART`] groups an axis, and none
/// at all past [`MOST_GROUPS`].
pub(crate) fn cap_direct(groups: [u32; 3]) -> [u32; 3] {
    let groups = groups.map(|n| n.min(PART));
    // (Three axes of 16 bits each: the product fits.)
    let all: u64 = groups.into_iter().map(u64::from).product();
    if all > MOST_GROUPS { [0; 3] } else { groups }
}

/// The most groups of a dispatch that is folded, in all: one of more has its y held ([`fold`]), but never under [`PART`].
const MOST_FOLDED: u32 = 1 << 22;

/// A direct dispatch of more than [`PART`] groups in y, for a program that puts the number of its group together from y
/// and z (`leonida_shader::emit::folds_groups`): a `k`th of them in y, `k` times in z, so that no side is over what
/// Direct3D 12 promises on every card. Up to [`PART`] it stays as it is.
///
/// Rounded down, so that no group runs that was not asked for: up to `k - 1` of them are missing, one of 140,950. The
/// program cannot leave early by the true number, for nothing tells it that. It takes its group's number as the seed of a
/// random point and for nothing else, and the title itself adds a random fraction before it cuts that number to a whole one.
///
/// Its y is a box's volume times a density, which nothing bounds. A card that ran none of so many would run them all now: so
/// one of more than [`MOST_FOLDED`] groups gets fewer points.
pub(crate) fn fold([x, y, z]: [u32; 3]) -> [u32; 3] {
    if y <= PART || z != 1 {
        return [x, y, z];
    }
    let y = y.min((MOST_FOLDED / x.max(1)).max(PART));
    let k = y.div_ceil(PART);
    [x, y / k, k]
}

/// Whether `run` is [`fold`]'s of `asked` with its y held: more is missing than its rounding leaves out.
pub(crate) fn is_held(asked: [u32; 3], run: [u32; 3]) -> bool {
    run != asked && u64::from(run[1]) * u64::from(run[2]) + u64::from(run[2]) <= u64::from(asked[1])
}

/// The one record at `src` of [`CAPPED`], clamped into a place of the list's scratch memory: as [`bound_split`], not in
/// parts.
pub(crate) fn bound_capped(list: &HostList, src: (&ID3D12Resource, u64)) -> Option<(ID3D12Resource, u64)> {
    let spec = (2, 12, 1);
    validate_layout(spec, src.1, None)?;
    let (c, budget) = (clamp()?, list.budget()?);
    let (dst, at) = list.indirect_slot(PART_BYTES)?;
    clamp_into_at(list, c, (&dst, at), budget, src, None, spec, 0).then_some((dst, at))
}

/// The records of an indirect call of the title's, of the kind, the stride and the most records in `spec`, with its
/// `count` of them if it gives one, clamped into a place of the list's scratch memory: they lie there as the title's do in
/// its own. For a call whose numbers may be old memory (`crate::unwritten`).
pub(crate) fn bound_call(
    list: &HostList,
    spec: (u32, u32, u32),
    src: (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
) -> Option<(ID3D12Resource, u64)> {
    let bytes = validate_layout(spec, src.1, count.map(|(_, at)| at))?;
    let (c, budget) = (clamp()?, list.budget()?);
    let (dst, at) = list.indirect_slot(bytes)?;
    clamp_into_at(list, c, (&dst, at), budget, src, count, spec, 0).then_some((dst, at))
}

/// `LEONIDA_MESH_RECORDS_BOUND=1`: the title's mesh records are held to the clamp's limits ahead of the execution. To find out
/// whether an RTX 50 stops for one: those stop in the pass that draws the world's objects by such records, and one that
/// nothing wrote asks for more groups than a card may be given. Off everywhere: a clamp and its barrier for each draw took an
/// RTX 4070 from 37 frames a second to 11.
pub(crate) fn mesh_records_bound() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_MESH_RECORDS_BOUND");
        if on {
            tracing::info!("the title's mesh records are held to what a card may be given, and the game is much slower (LEONIDA_MESH_RECORDS_BOUND)");
        }
        on
    })
}

/// `records` mesh records at `src`, `stride` bytes apart and as many as `count` says of them, clamped into a place of the
/// list's scratch memory. `None`: not, and they are executed where they are.
pub(crate) fn bound_mesh(
    list: &HostList,
    src: (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    (stride, records): (u32, u32),
) -> Option<(ID3D12Resource, u64)> {
    if records == 0 {
        return None;
    }
    bound_call(list, (10, stride, records), src, count)
}

/// Bits of the clamp's `has_count`.
const IN_PARTS: u32 = 4;
/// The check of a record executed as made ([`record_check`]).
#[cfg(feature = "diagnostics")]
const CHECK: u32 = 8;

/// Why an indirect dispatch of a program with a group base is executed as
/// the title made it on every card ([`bounded`]): what keeps its record at
/// or below [`PART`] groups in x at every render size the layer gives (at
/// most 3840x2160, 240 x 136 tiles of 16 pixels, and 5120x2160, 320 x 135
/// of them), or that nothing read says it can pass them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Bound {
    /// The CPU writes the count and caps it: the batch cull's blocks
    /// (at most 17 and 1,024).
    Cpu = 0,
    /// The writer adds a fixed amount once per group of a dispatch of its
    /// own (the classified gathers, at most 9,180 at 2160p; the
    /// reconstruction, 1,170 at 1080p; the water simulation, 1,024).
    Writer = 1,
    /// The writer adds once per 16x16 tile of the screen (at most 32,640 at
    /// 3840x2160, 43,520 at 5120x2160).
    Screen = 2,
    /// No bound is read for it, and nothing read says its record can pass
    /// the limit (it is not one of [`LONG`]); a diagnostics build checks
    /// every such record ([`record_check`]), and every build some ([`watch`]).
    Unread = 3,
}

/// How many groups in x the record of a program of [`LONG`] asks at most, by
/// the size of the picture the title renders. Read from the program itself
/// (which bits of its group's number name the tile, which the place in it)
/// and from what writes its list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Groups {
    /// One for each 8x8 tile: 32,400 at 1080p, 57,600 at 1440p, 129,600 at
    /// 2160p.
    Tile8,
    /// So many for each 16x16 tile. 4 (the work lists name a tile's
    /// quarters): 32,640 at 1080p, 57,600 at 1440p, 129,600 at 2160p. 8: 65,280,
    /// 115,200 and 259,200.
    Tiles(u32),
    /// So many for each 16x16 tile with the reflections traced on half the
    /// grid, as the title does below its highest quality, and four times that on
    /// the full grid ([`lighting`]): the program takes its group's number apart by
    /// the reflections' width against the screen's.
    Reflected(u32),
    /// The reflections' rays sorted by direction, 32 a group, on the same
    /// grids: one group not full for each of the 8 directions in each 32x32
    /// block at most, so 80,610 at 1080p on the full grid where every pixel
    /// reflects (from another port, docs/credits.md).
    ReflectedSorted,
    /// So many for each probe of the screen's: four of them for a 32x32 tile, or
    /// one for an 8x8 one with the lighting above the console's (the first two
    /// words of the title's table of levels, `apps/leonida` `gi_levels.rs`). And
    /// for 4, the rays sorted by direction, one not full for each of the 8
    /// directions in each 16 x 16 tiles.
    Probes(u32),
    /// Four for each 16x16 tile of a picture a tile wider on each side.
    Scattered,
    /// That many at any size.
    Fixed(u32),
    /// By what the picture shows: no bound by its size.
    Content,
}

impl Groups {
    /// The parts of [`PART`] groups such a record can fill in a picture of
    /// `width` x `height`, at most [`SPLIT`]; as many as such a picture has
    /// ([`parts_in`]) by content, or where the size is not known.
    fn parts(self, [width, height]: [u32; 2], lit: Lighting) -> u32 {
        let most = match self {
            Groups::Fixed(groups) => u128::from(groups),
            Groups::Content => return parts_in([width, height]),
            _ if width == 0 || height == 0 => return parts_in([width, height]),
            _ => {
                let tiles = |side: u32| u128::from(width.div_ceil(side)) * u128::from(height.div_ceil(side));
                match self {
                    Groups::Tile8 => tiles(8),
                    Groups::Tiles(each) => tiles(16) * u128::from(each),
                    Groups::Reflected(each) => tiles(16) * u128::from(each) * if lit.full_grid { 4 } else { 1 },
                    Groups::ReflectedSorted => {
                        let half = if lit.full_grid { 1 } else { 2 };
                        let [w, h] = [width, height].map(|n| n.div_ceil(half));
                        let bins = u128::from(w.div_ceil(32)) * u128::from(h.div_ceil(32)) * 8;
                        (u128::from(w) * u128::from(h) + bins * 31).div_ceil(32)
                    }
                    Groups::Probes(each) => {
                        let (side, probes) = if lit.above_console { (8, 1) } else { (32, 4) };
                        let partly = if each > 1 { tiles(side * 16) * 8 } else { 0 };
                        tiles(side) * probes * u128::from(each) + partly
                    }
                    _ => u128::from(width.div_ceil(16) + 2) * u128::from(height.div_ceil(16) + 2) * 4,
                }
            }
        };
        most.div_ceil(u128::from(PART)).clamp(1, u128::from(SPLIT)) as u32
    }
}

/// The parts a record is executed in where nothing smaller is known of it,
/// in a picture of `width` x `height` (0: not known): what 8 groups for each
/// 16x16 tile fill, [`PARTS_IN_4K`] at least.
fn parts_in([width, height]: [u32; 2]) -> u32 {
    let tiles = u128::from(width.div_ceil(16)) * u128::from(height.div_ceil(16));
    (tiles * 8).div_ceil(u128::from(PART)).clamp(u128::from(PARTS_IN_4K), u128::from(SPLIT)) as u32
}

/// What the title's lighting may ask beyond the console's.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Lighting {
    /// Reflections traced on the full grid.
    full_grid: bool,
    /// The quality above the console's: a probe for every 8x8 pixels, four times the rays.
    above_console: bool,
}

/// [`Lighting`], a bit each.
static LIGHTING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The raw reflections hold the title on the full grid, whatever [`LIGHTING`] says of it.
static GRID_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Before the title runs: its reflections may be traced on the full grid (`full_grid`), or its global illumination be
/// at the level above the console's (`above_console`, which has the full grid too).
pub fn lighting(full_grid: bool, above_console: bool) {
    let bits = u32::from(full_grid || above_console) | u32::from(above_console) << 1;
    LIGHTING.store(bits, std::sync::atomic::Ordering::Relaxed);
}

/// At the title's frame reset: the raw reflections hold its reflections on the full grid from here on, or no more.
pub fn grid_held(full: bool) {
    GRID_HELD.store(full, std::sync::atomic::Ordering::Relaxed);
}

fn lit() -> Lighting {
    lighting_of(LIGHTING.load(std::sync::atomic::Ordering::Relaxed), GRID_HELD.load(std::sync::atomic::Ordering::Relaxed))
}

fn lighting_of(bits: u32, held: bool) -> Lighting {
    Lighting { full_grid: bits & 1 != 0 || held, above_console: bits & 2 != 0 }
}

/// The largest picture the title told its upscaler it renders or asks for,
/// along each axis, since the start.
static RENDERED: [std::sync::atomic::AtomicU32; 2] = [const { std::sync::atomic::AtomicU32::new(0) }; 2];
/// The largest picture each upscaler context of the title's renders at, those it has now.
static CONTEXTS: std::sync::Mutex<Vec<[u32; 2]>> = std::sync::Mutex::new(Vec::new());
/// The largest of [`CONTEXTS`] along each axis, `w << 32 | h`; 0 for none.
static RENDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The title makes an upscaler for pictures of up to `render` in and `upscale` out.
pub(crate) fn upscaler_made(render: [u32; 2], upscale: [u32; 2]) {
    for size in [render, upscale] {
        for (most, side) in RENDERED.iter().zip(size) {
            most.fetch_max(side, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let mut contexts = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
    contexts.push(render);
    RENDERS.store(widest(&contexts), std::sync::atomic::Ordering::Relaxed);
}

/// The title lets go an upscaler made for pictures of up to `render`.
pub(crate) fn upscaler_gone(render: [u32; 2]) {
    let mut contexts = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = contexts.iter().position(|size| *size == render) {
        contexts.swap_remove(at);
    }
    RENDERS.store(widest(&contexts), std::sync::atomic::Ordering::Relaxed);
}

/// The larger side of `sizes` along each axis, `w << 32 | h`; 0 for none.
fn widest(sizes: &[[u32; 2]]) -> u64 {
    let [w, h] = sizes.iter().fold([0, 0], |most: [u32; 2], size| [most[0].max(size[0]), most[1].max(size[1])]);
    u64::from(w) << 32 | u64::from(h)
}

/// The size the title renders at, or more: what its upscaler contexts are made for while DLSS or FSR answers, else the
/// larger, along each axis, of the swap chain's ([`crate::host::output_size`]) and any an upscaler was made for (from
/// another port, docs/credits.md, which takes the swap chain's); none while there is neither.
pub(crate) fn picture() -> [u32; 2] {
    let rendered = RENDERED.each_ref().map(|side| side.load(std::sync::atomic::Ordering::Relaxed));
    let renders = RENDERS.load(std::sync::atomic::Ordering::Relaxed);
    picture_of(if crate::dlss::answers() { renders } else { 0 }, crate::host::output_size(), rendered)
}

/// [`picture`] where an upscaler's contexts are for `renders`, the swap chain's picture is `output` (both `w << 32 | h`,
/// 0 for none) and the largest an upscaler was made for `rendered`.
fn picture_of(renders: u64, output: u64, rendered: [u32; 2]) -> [u32; 2] {
    match (renders, output) {
        (0, 0) => [0, 0],
        (0, _) => [((output >> 32) as u32).max(rendered[0]), (output as u32).max(rendered[1])],
        _ => [(renders >> 32) as u32, renders as u32],
    }
}

/// The parts an indirect dispatch of program `hash`, which takes the number of its first group, runs in. 1: the record
/// is executed as the title made it, with no clamp ahead of it and no wait for one. So it is for every program whose
/// record does not pass [`PART`] groups (not one of [`LONG`]), and for the others where the card runs a longer
/// dispatch whole ([`whole`]; `LEONIDA_WHOLE_DISPATCHES`) or the picture is too small to fill a second part
/// (`LEONIDA_SMART_SPLIT`; without it, [`parts_in`] on every card).
pub(crate) fn parts_of(hash: &str) -> u32 {
    let Some(groups) = long(hash) else { return 1 };
    if !crate::perf_flags::smart_split() {
        return parts_in(picture());
    }
    if whole::runs() && crate::perf_flags::whole_dispatches() {
        return 1;
    }
    groups.parts(picture(), lit())
}

fn long(hash: &str) -> Option<Groups> {
    LONG.binary_search_by(|(h, _)| (*h).cmp(hash)).ok().map(|i| LONG[i].1)
}

/// The programs whose indirect dispatches are executed in parts
/// ([`bound_split`]) on a card that cuts a long one: by the program's own
/// arithmetic the record can pass [`PART`] groups in x at a render size the
/// layer gives. By hash, in order, with that arithmetic; read from every
/// compute program of the title's that takes its first group's number (893
/// of 2,682), the ones the console never runs among them. Eleven were in the
/// base; the others were found by other ports too (docs/credits.md), or are the
/// same arithmetic in another build of a program found.
///
/// Two of the bounds are not read but seen. The light probes' (`Primary_*`):
/// 8 groups for each probe updated, by content; 5 a tile at most in play at
/// 1712x960, 4 at 3840x2160. The scattering's list is of a picture a little
/// larger than the render: another port counted 58,320 groups at 2560x1440.
const LONG: &[(&str, Groups)] = &[
    ("03e3e26783a5799b", Groups::Reflected(1)), // RayBudgeting_Cull_RayBinning
    ("049459e0c78e0d50", Groups::Reflected(1)), // RayPrePass_Water
    ("05767b5d544b0c7a", Groups::Probes(1)), // ScreenProbes_TraceRays_Voxels
    ("068786c4b7e04851", Groups::Tiles(4)), // TemporalResolveAlpha
    ("0873f80dd84a3c5c", Groups::ReflectedSorted), // RaytraceShadows_Mixed
    ("08e50a381bf0a55d", Groups::ReflectedSorted), // RaytraceVBuffer_RayBinning_ShaderBinning_Shared
    ("09a73f5bcb3ee2e8", Groups::Reflected(1)), // RayBudgeting_Fill
    ("0b66319d2ec8ee68", Groups::Tiles(8)), // Primary_GenerateShaderBins
    ("0ea6fac38d096770", Groups::Content), // DenoiseShadowMaskLDSPacked
    ("0f303afc7d91c03a", Groups::Fixed(65_536)), // TrailMapBlitBlurCombineFade_indirect
    ("0f9382de73901605", Groups::Probes(1)), // ScreenProbes_TraceRays_BVH_Shared_ShaderBinning
    ("0fa0a1fcb90a8d21", Groups::Reflected(2)), // RaytraceVBuffer_ShaderBinning
    ("0ffd3b911e35e7d0", Groups::Tiles(4)), // TemporalResolve1_Opaque_FrameStatistics
    ("1069ceb574bc92ca", Groups::Tiles(4)), // TemporalResolveAlpha
    ("11276d0c8bbe180a", Groups::Reflected(1)), // RayPrePass_Water_SSR
    ("1250dc0656b3c091", Groups::Tiles(8)), // RTShadowTrace32TemporalHQ_Tiled
    ("1990de5f0da40d2e", Groups::Tiles(8)), // FinalGather_1_1_0_0
    ("1a1c5c02e73751b6", Groups::Tiles(8)), // Primary_Gather_Voxels
    ("1a90e86251be0059", Groups::Scattered), // IndirectApplyDiffusionInScattering
    ("1f1fbd86759b3da2", Groups::Tile8), // ProjDecalReduceClassification_Scalarized
    ("20b29129b7ef19a1", Groups::Tiles(8)), // FinalGather_1_1_1_1
    ("22f3f0f74693bff9", Groups::Tiles(2)), // RTShadowTrace32TemporalHQ_OneOver4RPP_TiledFarOnly
    ("27eda70a9b51b1b7", Groups::Tiles(8)), // Primary_SpatialFilter
    ("280ca1bc1c661b09", Groups::Tiles(8)), // FinalGather_0_0_0_0
    ("2d16a9b30ad8b6bb", Groups::Tile8), // BilateralBlurAndUpdateHistory
    ("2dc364df5d3278b8", Groups::Tiles(8)), // FinalGather_0_1_1_0
    ("2e92491c2ae5472b", Groups::Tile8), // EntityFireResolve_Scalarized
    ("2fe078146e7045ff", Groups::Tiles(8)), // Primary_Shade
    ("306e8053bb5c7b83", Groups::Probes(4)), // ScreenProbes_TraceRays_RayBinning_BVH_Shared_ShaderBinning_WithFar
    ("3257f01e42c55983", Groups::Reflected(2)), // ResolveVBuffer_Voxels
    ("34992f2b65a789a5", Groups::Tiles(4)), // TemporalResolve1_Alpha
    ("3592426e3e9142d8", Groups::Tiles(8)), // Primary_GatherVBuffer_WithFar
    ("381b0f5373ee35d4", Groups::Reflected(2)), // ResolveVBuffer
    ("381ef16494cc782d", Groups::Reflected(2)), // RaytraceVBuffer_ShaderBinning_WithFar
    ("3adb6fc86da11a5b", Groups::Probes(4)), // ScreenProbes_TraceRays_RayBinning_BVH_Shared_ShaderBinning
    ("3b91b8b7fbd36f87", Groups::Reflected(2)), // ResolveGBuffer_Water
    ("3c9d23fa83d63d43", Groups::Tiles(4)), // TemporalResolveOpaque2
    ("4031c6c05fa7ec48", Groups::Tiles(4)), // TemporalResolveOpaque_FrameStatistics
    ("41d9434155880e8a", Groups::ReflectedSorted), // RaytraceVBuffer_RayBinning_ShaderBinning_Mixed
    ("441c0b3940ddfa2d", Groups::Tiles(4)), // TemporalResolveWater
    ("4a1a6cda9de2974b", Groups::Tiles(8)), // Primary_ShadeCopy
    ("4ffbe3ba14ce55f2", Groups::Tiles(8)), // FinalGather_0_0_0_1
    ("50d8d611c254e5ed", Groups::Tiles(8)), // FinalGather_0_1_0_0
    ("51ada146938b49a2", Groups::ReflectedSorted), // RaytraceShadows_Shared
    ("526c84818961beb6", Groups::Reflected(2)), // RaytraceVBuffer_Voxels
    ("534b3645dd344ab2", Groups::Tiles(8)), // RTShadowTrace32HQ_TiledFarOnly
    ("559d9f0184e15fe3", Groups::Content), // TraceShadowRays_Checkerboard
    ("5bd8c98d531f1ffb", Groups::Tiles(4)), // UpscaleOpaque_Standard
    ("5dc3b25986622949", Groups::Tile8), // TransmissionVolumetrics_Tiled
    ("6547aeeef562cc81", Groups::Tiles(4)), // TemporalResolve1_Opaque
    ("66d8f8f6a74feddb", Groups::Probes(4)), // ScreenProbes_GenerateRayBins
    ("693d1d787d4a22eb", Groups::Tiles(2)), // RTShadowTrace32TemporalHQ_OneOver4RPP_Tiled
    ("697f2629f7dc5be0", Groups::ReflectedSorted), // RaytraceVBuffer_Voxels_RayBinning
    ("6a6ba6d64dfab671", Groups::Tiles(8)), // FinalGather_0_0_1_1
    ("6d7fe7745ab9c6d8", Groups::ReflectedSorted), // RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar
    ("6f2179fb967ad15a", Groups::Tiles(8)), // FinalGather_0_0_1_0
    ("6f225b641c5b0708", Groups::Tile8), // TransmissionVolumetrics_Tiled_LocalLights
    ("6f6258015564a908", Groups::Tiles(8)), // FinalGather_1_0_1_0
    ("6fad2980c2774c90", Groups::Tile8), // UpdateHistory
    ("70b205a9bd63b9f0", Groups::Tiles(4)), // UpscaleAlpha
    ("7168dd781ca7efb9", Groups::Reflected(1)), // RayPrePass_Opaque_SSR
    ("71883e40620a567a", Groups::Tiles(4)), // TemporalResolve2_Opaque_FrameStatistics
    ("731a39171b568298", Groups::Scattered), // IndirectApplyDiffusionInScattering_HeatHaze
    ("743d27046a4314fb", Groups::Tiles(8)), // FinalGather_1_0_1_1
    ("780546beec578f2c", Groups::Tiles(4)), // TemporalResolveWater
    ("813783478ebb80e6", Groups::Tiles(8)), // RTShadowTrace32TemporalHQ_TiledFarOnly
    ("81560230fcde2b0a", Groups::Tiles(8)), // Primary_Gather_Fallback
    ("81c535cf85fd9fd5", Groups::Tiles(4)), // TemporalResolveOpaque
    ("8673201660135e58", Groups::Reflected(1)), // DeferredFallbacksWater_SkyProbe
    ("88def822f75bd744", Groups::Reflected(1)), // RayBudgeting_Cull
    ("89ed0b981f99573c", Groups::Reflected(1)), // ResolveVolumetrics
    ("8e5d070d8d4793ea", Groups::ReflectedSorted), // RaytraceVBuffer_RayBinning_ShaderBinning_Shared_WithFar
    ("940c2635dc1312f4", Groups::Tiles(8)), // FinalGather_1_1_1_0
    ("9a33a94e28209a2f", Groups::Reflected(1)), // TemporalResolve2_Water
    ("9ac4b1d124bf5473", Groups::Probes(4)), // ScreenProbes_TraceRays_RayBinning_BVH_Mixed_ShaderBinning
    ("a1b20bc47e3c9597", Groups::Tiles(2)), // RTDistantShadowTrace32_Tiled
    ("a1e398046e064c21", Groups::Tiles(4)), // UpscaleWater_Blur
    ("a41f0b553a07e79d", Groups::Tiles(4)), // RTShadowTrace32TemporalHQ_OneOver2RPP_TiledFarOnly
    ("a6478bc7f3711c07", Groups::Reflected(2)), // ResolveGBuffer_Opaque
    ("a953d5b93efe8424", Groups::Probes(1)), // ScreenProbes_TraceRays_Fallback
    ("aeb93e0888250bd3", Groups::Tiles(8)), // Primary_GatherVBuffer
    ("aff1236477734c5c", Groups::Probes(4)), // ScreenProbes_EvaluateRayRequests
    ("b1ef93ea4cf24e66", Groups::Tiles(4)), // UpscaleOpaque_FrameStatistics_Standard
    ("b7953a05b189dfc1", Groups::Reflected(1)), // DeferredFallbacksAlpha_SkyProbe
    ("b96880482a17f632", Groups::Tile8), // ProjDecalReduceClassification_Vectorized
    ("bb85ae39b74872a7", Groups::Reflected(2)), // ResolveGBuffer_Alpha
    ("c2e79432ea3aa5fe", Groups::Tiles(4)), // UpscaleOpaque
    ("c4183d3cbee28e8e", Groups::Tile8), // ProjDecalResolve_Vectorized
    ("c6e25bcbf786246b", Groups::Tiles(4)), // UpscaleOpaque_FrameStatistics
    ("c7fd991b910dc7fe", Groups::Tiles(4)), // TransmissionVolumetricsTemporal_Tiled
    ("c940b98b5601d7a8", Groups::Tiles(8)), // FinalGather_1_1_0_1
    ("ca91c1392fd098a4", Groups::Probes(1)), // ScreenProbes_TraceRays_BVH_Shared_ShaderBinning_WithFar
    ("cad2edef5ecea3ba", Groups::Tiles(4)), // Transmission
    ("cb6adcc6da2613ff", Groups::Probes(4)), // ScreenProbes_EvaluateRayRequests_RayBinning
    ("cdaa46da629ca631", Groups::Tiles(4)), // TemporalResolve1_Water
    ("ce33eeaaf36bce05", Groups::Tiles(8)), // Primary_GatherCopy_WithDepthMoment
    ("cfd83392ec9ae408", Groups::Tiles(8)), // Primary_GatherCopy
    ("d0e2a82c01b3fdf1", Groups::Tiles(8)), // FinalGather_0_1_0_1
    ("d19c3febe49c9d35", Groups::Tiles(8)), // FinalGather_0_1_1_1
    ("d2b169b82f67ec5b", Groups::Reflected(1)), // RayPrePass_Alpha
    ("d5f6125b52723fc9", Groups::Probes(1)), // ScreenProbes_TraceRays_BVH_Mixed_ShaderBinning_WithFar
    ("da903250b26c2b55", Groups::Tile8), // EntityFireResolve_Scalarized
    ("dce085c07b9414b6", Groups::Tile8), // BilateralBlur
    ("dcfecfae48dceed5", Groups::Tiles(8)), // FinalGather_1_0_0_1
    ("dd411d22d78b3625", Groups::Reflected(1)), // GenerateRayBins
    ("e4a9f58e3acfcf7b", Groups::Tile8), // ProjDecalResolve_Scalarized
    ("e5ac0f572b96838e", Groups::Tile8), // EntityFireReduceClassification_Vectorized
    ("e8c962358d862e3f", Groups::Tiles(2)), // RTDistantShadowTraceLeakPlug32_Tiled
    ("e9067a02d77c7de4", Groups::Tile8), // EntityFireResolve_Vectorized
    ("edb8e66237fc38e6", Groups::Reflected(1)), // RayPrePass_Alpha_SSR
    ("efa08e9c39dd660b", Groups::Tiles(4)), // UpscaleWater
    ("f22a76fcb967ee59", Groups::Probes(4)), // ScreenProbes_TraceRays_RayBinning_BVH_Mixed_ShaderBinning_WithFar
    ("f41afb810c1e29c6", Groups::Reflected(2)), // GenerateShaderBins_Tiled
    ("f76abe011ea678b3", Groups::Probes(1)), // ScreenProbes_TraceRays_BVH_Mixed_ShaderBinning
    ("f8b9b39e20d59780", Groups::Tile8), // EntityFireResolve_Vectorized
    ("fb515ca95d694c18", Groups::Tiles(8)), // RTShadowTrace32HQ_Tiled
    ("fbfcd5cf080a1ed0", Groups::Tiles(8)), // FinalGather_1_0_0_0
    ("fd8393c7f4e0e3da", Groups::Reflected(1)), // RayPrePass_Opaque
    ("ff8fe948b132510f", Groups::Tile8), // EntityFireReduceClassification_Scalarized
    ("ffd9788ba9fec033", Groups::Tiles(4)), // RTShadowTrace32TemporalHQ_OneOver2RPP_Tiled
    ("ffdb43445541c981", Groups::Probes(4)), // ScreenProbes_GenerateShaderBins
];

#[cfg(test)]
mod parts_tests {
    use super::{Groups, LONG, Lighting, PART, SPLIT, bounded, lighting_of, long, parts_in, picture_of, widest};

    const CONSOLE: Lighting = Lighting { full_grid: false, above_console: false };
    const FULL_GRID: Lighting = Lighting { full_grid: true, above_console: false };
    const ABOVE: Lighting = Lighting { full_grid: true, above_console: true };

    #[test]
    fn a_picture_s_size_bounds_the_parts() {
        use Groups::{Content, Tile8, Tiles};
        for (size, parts) in [
            ([1280, 720], [1, 1, 1]),
            ([1920, 1080], [1, 1, 1]),
            ([1920, 1088], [1, 1, 1]),
            ([2560, 1440], [1, 1, 2]),
            // (65,520 groups of 8x8 tiles; 65,856 quarters, over a part)
            ([2688, 1560], [1, 2, 3]),
            ([2960, 1664], [2, 2, 3]),
            ([3840, 2160], [2, 2, 4]),
            ([3840, 2176], [2, 2, 4]),
            ([5120, 1440], [2, 2, 4]),
            ([5120, 2160], [3, 3, 6]),
            ([5120, 2176], [3, 3, 6]),
            ([u32::MAX, u32::MAX], [SPLIT, SPLIT, SPLIT]),
            // Not known: as many as ever.
            ([0, 1080], [4, 4, 4]),
            ([0, 0], [4, 4, 4]),
        ] {
            assert_eq!([Tile8, Tiles(4), Tiles(8)].map(|g| g.parts(size, CONSOLE)), parts, "{size:?}");
            assert_eq!(Content.parts(size, CONSOLE), parts_in(size));
        }
        // A picture of 4K and below is executed in as many parts as ever; a wider one in what 8 groups a tile fill.
        assert_eq!([[0, 0], [1920, 1080], [3840, 2176], [5120, 1440]].map(parts_in), [4; 4]);
        assert_eq!([[3840, 2400], [5120, 2160], [u32::MAX, u32::MAX]].map(parts_in), [5, 6, SPLIT]);
        // The last group of a part, and the first of the next.
        assert_eq!([65_535, 65_536].map(|n| Tile8.parts([8 * n, 8], CONSOLE)), [1, 2]);
        assert_eq!([16_383, 16_384].map(|n| Tiles(4).parts([16 * n, 16], CONSOLE)), [1, 2]);
    }

    #[test]
    fn a_grid_the_raw_reflections_hold_counts_as_the_full_one() {
        assert!(lighting_of(0, false) == CONSOLE && lighting_of(0, true) == FULL_GRID);
        assert!(lighting_of(1, false) == FULL_GRID && lighting_of(1, true) == FULL_GRID);
        assert!(lighting_of(3, false) == ABOVE && lighting_of(3, true) == ABOVE);
    }

    /// `full_reflections` in F1: four times the groups. At 1920x1080 and below nothing passes a part; at 2560x1440 the
    /// programs of 32 threads do (115,200 groups), at 3840x2160 those of 64 too (129,600).
    #[test]
    fn reflections_on_the_full_grid_pass_a_part_above_1080p_only() {
        use Groups::Reflected;
        for (size, half, full) in [
            ([1712, 960], [1, 1], [1, 1]),
            ([1920, 1080], [1, 1], [1, 1]),
            ([1920, 1088], [1, 1], [1, 1]),
            ([2224, 1248], [1, 1], [1, 2]),
            ([2560, 1440], [1, 1], [1, 2]),
            ([3840, 2160], [1, 1], [2, 4]),
            ([5120, 2160], [1, 2], [3, 6]),
        ] {
            assert_eq!([Reflected(1), Reflected(2)].map(|g| g.parts(size, CONSOLE)), half, "{size:?}, half the grid");
            assert_eq!([Reflected(1), Reflected(2)].map(|g| g.parts(size, FULL_GRID)), full, "{size:?}, the full grid");
        }
        // Every pass of the chain, by the threads of its group.
        for hash in ["7168dd781ca7efb9", "fd8393c7f4e0e3da", "88def822f75bd744", "03e3e26783a5799b", "dd411d22d78b3625"] {
            assert_eq!(long(hash), Some(Reflected(1)), "{hash}");
        }
        for hash in ["f41afb810c1e29c6", "0fa0a1fcb90a8d21", "a6478bc7f3711c07", "381b0f5373ee35d4"] {
            assert_eq!(long(hash), Some(Reflected(2)), "{hash}");
        }
        // The spatial filters are given one group a tile on either grid (`by_hash/code.rs`).
        for hash in ["63381c3250b287fa", "ff6fdf23ce0b9048"] {
            assert_eq!(long(hash), None, "{hash}");
        }
    }

    /// Rays left over in each direction of each block: a part more than their number alone fills.
    #[test]
    fn the_sorted_reflections_have_a_part_for_the_groups_not_full() {
        let sorted = long("0873f80dd84a3c5c").expect("in the table");
        for (size, half, full) in [
            ([1280, 720], 1, 1),
            ([1712, 960], 1, 1),
            ([1920, 1080], 1, 2),
            ([2560, 1440], 1, 3),
            ([3840, 2160], 2, 5),
        ] {
            assert_eq!([CONSOLE, FULL_GRID].map(|lit| sorted.parts(size, lit)), [half, full], "{size:?}");
        }
        // The programs that read the same list, one group an entry (697f by its name alone: its text was not read).
        for hash in ["08e50a381bf0a55d", "41d9434155880e8a", "51ada146938b49a2", "697f2629f7dc5be0", "6d7fe7745ab9c6d8", "8e5d070d8d4793ea"] {
            assert_eq!(long(hash), Some(Groups::ReflectedSorted), "{hash}");
        }
        // Never fewer than the rays alone take.
        for size in [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160]] {
            for lit in [CONSOLE, FULL_GRID] {
                assert!(sorted.parts(size, lit) >= Groups::Reflected(2).parts(size, lit), "{size:?}");
            }
        }
    }

    /// The trail map's last pass: its writer adds the groups of each of its tiles, 65,536 for all of them, one over.
    #[test]
    fn the_trail_map_s_group_over_has_a_part_at_every_size() {
        let trail = long("0f303afc7d91c03a").expect("in the table");
        for size in [[0, 0], [1280, 720], [1920, 1080], [3840, 2160]] {
            assert_eq!(trail.parts(size, CONSOLE), 2, "{size:?}");
        }
        assert_eq!([65_535, 65_536].map(|n| Groups::Fixed(n).parts([1920, 1080], CONSOLE)), [1, 2]);
    }

    #[test]
    fn the_screen_probes_rays_fill_the_parts_of_the_lighting_in_use() {
        use Groups::Probes;
        for (size, console, above) in [
            ([1920, 1080], [1, 1], [1, 2]),
            ([2560, 1440], [1, 1], [1, 4]),
            ([3840, 2160], [1, 2], [2, SPLIT]),
        ] {
            assert_eq!([Probes(1), Probes(4)].map(|g| g.parts(size, CONSOLE)), console, "{size:?}");
            assert_eq!([Probes(1), Probes(4)].map(|g| g.parts(size, ABOVE)), above, "{size:?}");
        }
        // What was seen asked: 25,920 at 1712x960, 520,092 at 3840x2160 above the console's quality.
        assert_eq!(1712u32.div_ceil(32) * 960u32.div_ceil(32) * 4 * 4, 25_920);
        assert!((3840 / 8 * 2160 / 8 * 4..=SPLIT * PART).contains(&520_092));
    }

    #[test]
    fn the_picture_is_what_the_upscaler_renders_at_or_the_largest_known() {
        let size = |w: u64, h: u64| w << 32 | h;
        // An upscaler answers: 3840x2160 asked of a render of 2560x1440.
        assert_eq!(picture_of(size(2560, 1440), size(3840, 2160), [3840, 2160]), [2560, 1440]);
        // None: the larger along each axis.
        assert_eq!(picture_of(0, size(2560, 1440), [0, 0]), [2560, 1440]);
        assert_eq!(picture_of(0, size(2560, 1440), [1707, 960]), [2560, 1440]);
        assert_eq!(picture_of(0, size(1920, 1080), [3840, 2160]), [3840, 2160], "a picture larger than the window's");
        assert_eq!(picture_of(0, 0, [1920, 1080]), [0, 0], "no swap chain yet");
        // While a new context stands beside the one before, the larger counts; then the one left.
        assert_eq!(widest(&[[2560, 1440], [1920, 1088]]), size(2560, 1440));
        assert_eq!(widest(&[[1920, 1088]]), size(1920, 1088));
        assert_eq!(widest(&[]), 0);
    }

    /// In parts it would pass the cap, and a record with a bound that was read would need none.
    #[test]
    fn the_capped_program_is_in_no_other_list() {
        assert!(super::capped(super::CAPPED) && !super::capped("0000000000000000"));
        assert_eq!(super::bounded(super::CAPPED), Some(super::Bound::Unread));
    }

    /// Nothing else than today where Direct3D 12's promise holds, whatever x and z are.
    #[test]
    fn a_dispatch_within_the_promise_is_not_folded() {
        use super::{PART, fold, is_held};
        for groups in [[0; 3], [1; 3], [2, 52, 1], [17, 3000, 1], [1, PART, 1], [1024, PART, 1], [PART; 3], [259_200, 1, 1]] {
            assert_eq!(fold(groups), groups);
            assert!(!is_held(groups, fold(groups)));
        }
        // (No title's: its z is 1, and the program would take another for a fold.)
        for groups in [[1, 70_000, 0], [1, 70_000, 2]] {
            assert!(fold(groups) == groups && !is_held(groups, groups), "{groups:?}");
        }
    }

    /// No side over the promise, no group that was not asked for, fewer missing than there are folds, and a number of its own
    /// for each group: every y from the first over the promise to some millions.
    #[test]
    fn a_folded_dispatch_is_within_the_promise_and_never_more_than_asked() {
        use super::{MOST_FOLDED, PART, fold, is_held};
        for x in [0, 1, 2, 17, 29, 64, 1024] {
            let room = (MOST_FOLDED / x.max(1)).max(PART);
            for y in PART + 1..=5_000_000 {
                let run = fold([x, y, 1]);
                let [_, rows, k] = run;
                let points = rows * k;
                assert!(run[0] == x && rows <= PART && k <= 255, "{x} x {y}: {run:?}");
                let most = y.min(room);
                assert!(points <= most && most - points < k, "{x} x {y}: {run:?}");
                assert_eq!(is_held([x, y, 1], run), y > room && y - points >= k, "{x} x {y}: {run:?}");
            }
        }
        assert_eq!(fold([1, 65_536, 1]), [1, 32_768, 2]);
        assert_eq!(fold([1, 65_537, 1]), [1, 32_768, 2]);
        assert_eq!(fold([1, 140_559, 1]), [1, 46_853, 3]);
        assert_eq!(fold([1, 140_950, 1]), [1, 46_983, 3]);
        assert_eq!(fold([17, 140_559, 1]), [17, 46_853, 3]);
        assert_eq!(fold([1024, 140_559, 1]), [1024, PART, 1]);
        assert_eq!(fold([1, u32::MAX, 1]), [1, MOST_FOLDED / 65, 65]);
        assert_eq!(fold([u32::MAX, u32::MAX, 1]), [u32::MAX, PART, 1]);
    }

    /// The fold stands ahead of the call and of all that goes by its numbers, and only for a program whose translation puts
    /// its group's number together again.
    #[test]
    fn a_direct_dispatch_is_folded_before_it_is_made() {
        let source = include_str!("draw.rs").replace("\r\n", "\n");
        let text = &source[source.find("    pub(crate) fn dispatch(&mut self, list: &HostList, x: u32, y: u32, z: u32, threads: bool) {").expect("the dispatch")..];
        let place = |what: &str| text.find(what).unwrap_or_else(|| panic!("{what}"));
        let fold = place("let [x, y, z] = if p.folds && y > crate::indirect::PART { fold([x, y, z]) } else { [x, y, z] };");
        assert!(place("crate::indirect::cap_direct(given)") < fold && fold < place("self.twins_aside(list, p, [x, y, z])"));
        assert!(fold < place("list.list.Dispatch("));
        // (The whole expression: nothing else may stand beside it.)
        let source = include_str!("pipeline/host.rs").split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(source.contains(
            "folds: bound.first().is_some_and(|s| { u64::from_str_radix(&s.shader.hash, 16)\
             .is_ok_and(leonida_shader::emit::folds_groups) && !s.translated().replaced }),"
        ));
    }

    #[test]
    fn a_direct_dispatch_is_capped_as_the_clamp_caps_a_record() {
        use super::{MOST_GROUPS, PART, SOURCE, cap_direct};
        assert!(SOURCE.contains("static const uint GROUPS = 1u << 20;"));
        assert_eq!(MOST_GROUPS, 1 << 20);
        for kept in [[0; 3], [1; 3], [PART, 1, 1], [1024, 1024, 1], [0, PART, PART]] {
            assert_eq!(cap_direct(kept), kept);
        }
        assert_eq!(cap_direct([PART + 1, 1, 1]), [PART, 1, 1]);
        assert_eq!(cap_direct([u32::MAX, 0, 1]), [PART, 0, 1]);
        for runaway in [[1024, 1024, 2], [1025, 1024, 1], [PART, 17, 1], [u32::MAX; 3]] {
            assert_eq!(cap_direct(runaway), [0; 3], "{runaway:?}");
        }
    }

    #[test]
    fn the_programs_run_in_parts_are_in_order_and_not_bounded() {
        assert!(LONG.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(LONG.iter().all(|(hash, _)| bounded(hash).is_none()));
        assert!(LONG.iter().all(|(hash, _)| hash.len() == 16 && hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))));
        assert_eq!(super::parts_of("0000000000000000"), 1, "a program not in the table runs as the title made it");
    }

    /// Each part of a dispatch tells its program the number of its first group; a program written by hand that does not
    /// add it does the first part's work again in every other.
    #[test]
    fn every_hand_written_program_run_in_parts_adds_its_first_group() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let mut found = 0;
        for (hash, _) in LONG {
            let Ok(text) = std::fs::read_to_string(folder.join(format!("{hash}.compute.hlsl"))) else { continue };
            found += 1;
            let code: String = text.lines().map(|l| l.split("//").next().unwrap_or_default()).collect::<Vec<_>>().join("\n");
            assert!(code.contains("SV_GroupID"), "{hash}: does not read its group's number");
            let name = ["gl_WorkGroupID.x", "group_id.x", "gid.x", "group.x"].into_iter().find(|n| code.contains(n));
            let name = name.unwrap_or_else(|| panic!("{hash}: its group's number under another name"));
            let uses: Vec<&str> = code.match_indices(name).map(|(at, _)| code[at + name.len()..].trim_start()).collect();
            // (`gl_WorkGroupID.x + <the dword>`: every use of the bare number is that sum.)
            assert!(uses.iter().all(|after| after.starts_with('+')), "{hash}: {name} used without the first group's");
        }
        assert!(found >= 30, "{found} found in {}", folder.display());
    }
}

/// The programs whose record's bound is read ([`Bound`]), by hash, in
/// order.
const BOUNDED: &[(&str, Bound)] = &[
    ("0184869d6e47e5fa", Bound::Writer), // Gather_Classified_8
    ("037ba4fa5aecbf89", Bound::Writer), // Gather_Classified_15
    ("06796b9a23b4a7b1", Bound::Writer), // GatherRaymarchedLocalLightsClassified13
    ("0a4eca09cad151c0", Bound::Writer), // Gather_Classified_31
    ("0d6e8ac93ccea91b", Bound::Writer), // GatherRaymarchedLocalLightsClassified6
    ("13f18b271bfdaca6", Bound::Writer), // GatherRaymarchedLocalLightsClassified28
    ("1ac5f63486c4698b", Bound::Writer), // GatherRaymarchedLocalLightsClassified30
    ("20ab5ea44cad8dca", Bound::Writer), // GatherRaymarchedLocalLightsClassified3
    ("26cf79a814c4a7c8", Bound::Writer), // Gather_Classified_25
    ("2854b7f2e22168ed", Bound::Screen), // NearPlaneTileClassificationSingleRender_UseEarlyOut
    ("2862e80ae0bfbd1f", Bound::Writer), // Gather_Classified_5
    ("2d1a812e23c2b70f", Bound::Writer), // GatherRaymarchedLocalLightsClassified11
    ("2dc1a06791036e46", Bound::Writer), // GatherRaymarchedLocalLightsClassified8
    ("374e035a642e7955", Bound::Screen), // NearPlaneTileClassificationSingleRender_BoundsCheck_UseEarlyOut
    ("38c735dff962d023", Bound::Writer), // Sweep
    ("3b471c122be79b3e", Bound::Cpu), // BatchCullMeshlets
    ("481d8caa494c661c", Bound::Writer), // Gather_Classified_22
    ("4a88a9732b2f30c4", Bound::Writer), // GatherRaymarchedLocalLightsClassified10
    ("4c97c2ac777ebc3c", Bound::Writer), // GatherRaymarchedLocalLightsClassified5
    ("4c9cd93d98b9347f", Bound::Writer), // GatherRaymarchedLocalLightsClassified15
    ("4fed4bf6248dbea2", Bound::Writer), // GatherRaymarchedLocalLightsClassified29
    ("542917a7b1af4dcd", Bound::Writer), // GatherRaymarchedLocalLightsClassified21
    ("5b919f378a79b1a1", Bound::Writer), // GatherRaymarchedLocalLightsClassified19
    ("5d31643ffcd84085", Bound::Writer), // Gather_Classified_27
    ("5d6ccbb896943e8f", Bound::Screen), // NearPlaneTileClassificationSingleRender
    ("5e197ce95da2d6ad", Bound::Writer), // GatherRaymarchedLocalLightsClassified22
    ("63381c3250b287fa", Bound::Screen), // SpatialFilter_Std
    ("6697dff15287e544", Bound::Writer), // GatherRaymarchedLocalLightsClassified16
    ("6f47c21364591991", Bound::Screen), // NearPlaneTileClassificationSingleRender_BoundsCheck
    ("7398df71d31fc190", Bound::Writer), // GatherRaymarchedLocalLightsClassified4
    ("756fa3f4e4b4e935", Bound::Writer), // Gather_Classified_29
    ("764ca63daec9c616", Bound::Cpu), // BatchCullMeshlets_ParaboloidShadows
    ("776d835da5ffa646", Bound::Writer), // Gather_Classified_18
    ("782e8e19cfa21ce1", Bound::Writer), // GatherRaymarchedLocalLightsClassified12
    ("7a071f906f98311b", Bound::Writer), // GatherRaymarchedLocalLightsClassified20
    ("7c1419b5888b6d38", Bound::Writer), // Gather_Classified_4
    ("7cd148448c6f5f5e", Bound::Screen), // ClearTileSingleRender
    ("84eafa50504bc9ef", Bound::Writer), // Gather_Classified_16
    ("85f8e9aba7fde2a6", Bound::Writer), // Gather_Classified_20
    ("87df99711607dd60", Bound::Writer), // Gather_Classified_19
    ("8a7b68076089f7a8", Bound::Writer), // Gather_Classified_17
    ("8bbcbda6008eaa37", Bound::Writer), // Gather_Classified_2
    ("8d0899ce5fcf72a7", Bound::Writer), // GatherRaymarchedLocalLightsClassified9
    ("90f66a7ce8cd6085", Bound::Writer), // Gather_Classified_7
    ("9146291b38ea9ce1", Bound::Cpu), // BatchCullInitArgs
    ("915ed81ea580a276", Bound::Writer), // Gather_Classified_3
    ("919bafe017d59512", Bound::Writer), // Gather_Classified_11
    ("95233550c259a69e", Bound::Writer), // GatherRaymarchedLocalLightsClassified31
    ("962a7cfc5520cf4f", Bound::Writer), // GatherRaymarchedLocalLightsClassified7
    ("982f3cccd5c04294", Bound::Writer), // ReconstructRaymarchClassifiedNoAlpha
    ("9c15f00bc28065f6", Bound::Writer), // GatherRaymarchedLocalLightsClassified0
    ("9c6637ef8c1f1d96", Bound::Writer), // Gather_Classified_13
    ("a76402b7158613cf", Bound::Writer), // Gather_Classified_23
    ("a9983f75e1e974a1", Bound::Writer), // GatherRaymarchedLocalLightsClassified14
    ("aa1b3f9d32f16240", Bound::Screen), // FillTileSingleRender
    ("ab8bd5a9904baf76", Bound::Writer), // GatherRaymarchedLocalLightsClassified2
    ("b3077d23eaff71b8", Bound::Writer), // Gather_Classified_14
    ("b461734931c923ed", Bound::Writer), // GatherRaymarchedLocalLightsClassified18
    ("b4939788e50c1ed7", Bound::Writer), // Gather_Classified_12
    ("b90ad53ea8b086b0", Bound::Writer), // GatherRaymarchedLocalLightsClassified26
    ("bba90b2f0ff2eada", Bound::Writer), // Gather_Classified_9
    ("bc6ca78d5425c179", Bound::Writer), // Gather_Classified_1
    ("c33149466b5352ed", Bound::Writer), // Gather_Classified_28
    ("c5c4a7e31b5aa399", Bound::Writer), // GatherRaymarchedLocalLightsClassified27
    ("c7feccae4e01e454", Bound::Writer), // Gather_Classified_0
    ("ce30cb330ef34306", Bound::Writer), // Gather_Classified_10
    ("d1934235b4c1a802", Bound::Writer), // GatherRaymarchedLocalLightsClassified17
    ("d6328cc01ebc6026", Bound::Screen), // FillTileSingleRender_BoundsCheck
    ("d650520811a54b13", Bound::Screen), // ClearTileSingleRender_BoundsCheck
    ("d9978c76c746d809", Bound::Writer), // ReconstructRaymarchClassifiedFull
    ("dafaedf3b3cf3c09", Bound::Writer), // GatherRaymarchedLocalLightsClassified1
    ("db18772fff8e2c62", Bound::Writer), // Gather_Classified_21
    ("dd1a1a8167ae636e", Bound::Writer), // Gather_Classified_24
    ("df3aef23e6df0b24", Bound::Writer), // Gather_Classified_6
    ("e1efefa86dc88889", Bound::Writer), // ComputeTimestep
    ("e5008781a83e9e6d", Bound::Writer), // Gather_Classified_26
    ("e510f34f4e2abadb", Bound::Writer), // GatherRaymarchedLocalLightsClassified23
    ("e71c92f2a86c8760", Bound::Writer), // GatherRaymarchedLocalLightsClassified24
    ("e8dae012dd07a9ba", Bound::Cpu), // BatchCullMeshlets_ParaboloidShadows_Prev
    ("ede59e0c382bd4d9", Bound::Writer), // Gather_Classified_30
    ("fb251bdc3c450bd3", Bound::Writer), // GatherRaymarchedLocalLightsClassified25
    ("fc5e66f8f873d3bb", Bound::Cpu), // BatchCullMeshlets_Prev
    ("ff6fdf23ce0b9048", Bound::Screen), // SpatialFilter
];

/// Whether an indirect dispatch of program `hash` is executed as the title
/// made it on every card, and why: every program but those of [`LONG`].
pub(crate) fn bounded(hash: &str) -> Option<Bound> {
    if long(hash).is_some() {
        return None;
    }
    Some(BOUNDED.binary_search_by(|(h, _)| (*h).cmp(hash)).map_or(Bound::Unread, |i| BOUNDED[i].1))
}

/// Diagnostics: the bound of a program whose record is executed as made; [`Bound::Unread`] for one of [`LONG`], which
/// the card runs whole or the picture keeps to one part.
#[cfg(feature = "diagnostics")]
pub(crate) fn bound_of(hash: &str) -> Bound {
    bounded(hash).unwrap_or(Bound::Unread)
}

/// Diagnostics: in `list`, before the execution of the record at `src` of a
/// program executed as made, one group of the clamp's pipeline that reads
/// the record and notes in the list's budget words whether a dimension
/// passes [`PART`] (word 7) and the largest x (word 8). It writes no record
/// and charges no budget: no barrier after it. The title's barrier that
/// orders the clamp's read of a record (`crate::barriers` `Read::widen`)
/// orders it. Replaces the list's compute root signature and pipeline
/// (callers bind theirs after). False, with nothing recorded, if the
/// record or the clamp is not there.
#[cfg(feature = "diagnostics")]
pub(crate) fn record_check(list: &HostList, (src, src_offset): (&ID3D12Resource, u64), tag: u32) -> bool {
    let Some(bytes) = validate_layout((2, 12, 1), src_offset, None) else { return false };
    let (Some(c), Some(budget)) = (clamp(), list.budget()) else { return false };
    // SAFETY: a live D3D12 buffer resource.
    let base = unsafe { src.GetGPUVirtualAddress() };
    let (src_gpu, args_offset) = match src_offset.checked_add(bytes).filter(|&end| end <= u64::from(u32::MAX)) {
        Some(_) => (base, src_offset as u32),
        None => (base + src_offset, 0),
    };
    if !src_gpu.is_multiple_of(4) || !budget.is_multiple_of(4) {
        return false;
    }
    list.note_op(|| "check (ours, the group counts of a record executed as made by its count's bound)".to_owned());
    let constants = [2u32, 12, 1, args_offset, CHECK, tag];
    // SAFETY: an open list; our root signature and pipeline; the record's
    // buffer and the list's budget words, live. Nothing is written but the
    // budget's words 7 and 8, by atomics.
    unsafe {
        let l = &list.list;
        l.SetComputeRootSignature(&c.root);
        l.SetPipelineState(&c.pso);
        l.SetComputeRootUnorderedAccessView(4, budget);
        l.SetComputeRoot32BitConstants(0, 6, constants.as_ptr().cast(), 0);
        l.SetComputeRootShaderResourceView(1, src_gpu);
        l.SetComputeRootShaderResourceView(2, src_gpu);
        // Not written in the check mode.
        l.SetComputeRootUnorderedAccessView(3, budget);
        l.Dispatch(1, 1, 1);
    }
    true
}

/// Diagnostics, from the budget words of a list's last run (word 7: exempt
/// records that asked more than [`PART`] groups in a dimension; word 8: the
/// largest x one asked; word 9: the tag of a program one of them was of,
/// its hash's first eight digits), since the last report.
#[cfg(feature = "diagnostics")]
pub(crate) static EXEMPT_ASKED: [std::sync::atomic::AtomicU64; 3] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// The clamp into `list`'s scratch buffer `dst` from `at` bytes on, a place
/// no earlier clamp of the recording wrote (`HostList::indirect_slot`):
/// the scratch stays common, nothing orders the clamp's write after earlier
/// work (the title's barrier, widened, orders the record it reads), and one
/// global barrier orders it before the fetch.
#[allow(clippy::too_many_arguments)]
fn clamp_into_at(
    list: &HostList,
    c: &Clamp,
    (dst, at): (&ID3D12Resource, u64),
    budget: u64,
    src: (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    spec: (u32, u32, u32),
    how: u32,
) -> bool {
    let recorded = record_clamp_at(c, &list.list, (dst, at), budget, src, count, spec, how);
    if recorded {
        crate::barriers::wait(list, crate::barriers::Wait::ClampAfter);
    }
    recorded
}

/// Records the clamp, the records written from `dst_at` bytes into `dst`,
/// with no barrier and no transition ([`record_passes`]). `how`:
/// [`IN_PARTS`], one dispatch in parts ([`bound_split`]); 0, not. False,
/// with nothing recorded, if the layout or the addresses do not fit the
/// clamp.
#[allow(clippy::too_many_arguments)]
fn record_clamp_at(
    c: &Clamp,
    l: &impl ComputePass,
    (dst, dst_at): (&ID3D12Resource, u64),
    budget: u64,
    (src, src_offset): (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    (kind, stride, records): (u32, u32, u32),
    how: u32,
) -> bool {
    let Some(bytes) = validate_layout(
        (kind, stride, records),
        src_offset,
        count.map(|(_, off)| off),
    ) else {
        return false;
    };
    // SAFETY: live D3D12 buffer resources.
    let (src_base, dst_gpu) = unsafe { (src.GetGPUVirtualAddress(), dst.GetGPUVirtualAddress() + dst_at) };
    if !src_base.is_multiple_of(4) || !dst_gpu.is_multiple_of(4) || !budget.is_multiple_of(4) {
        return false;
    }
    let (src_gpu, args_offset) = match src_offset
        .checked_add(bytes)
        .filter(|&end| end <= u64::from(u32::MAX))
    {
        Some(_) => (src_base, src_offset as u32),
        None => {
            let Some(rebased) = src_base.checked_add(src_offset) else {
                return false;
            };
            (rebased, 0)
        }
    };
    let (count_gpu, has_count, count_offset) = match count {
        Some((buf, off)) => {
            // SAFETY: a live D3D12 buffer resource.
            let base = unsafe { buf.GetGPUVirtualAddress() };
            if !base.is_multiple_of(4) {
                return false;
            }
            match off.checked_add(4).filter(|&end| end <= u64::from(u32::MAX)) {
                Some(_) => (base, 1u32, off as u32),
                None => {
                    let Some(rebased) = base.checked_add(off) else {
                        return false;
                    };
                    (rebased, 1u32, 0u32)
                }
            }
        }
        None => (src_gpu, 0u32, 0u32),
    };
    let constants = [kind, stride, records, args_offset, has_count | how, count_offset];
    record_passes(c, l, budget, &[(src_gpu, count_gpu, dst_gpu, constants, records)]);
    true
}

/// One pass of the clamp: the source, count (or table) and destination
/// GPU addresses, its constants, and its records.
type Pass = (u64, u64, u64, [u32; 6], u32);

/// Records `passes` into `l`, the passes alone (the caller orders them,
/// [`clamp_into_at`]).
fn record_passes(c: &Clamp, l: &impl ComputePass, budget: u64, passes: &[Pass]) {
    // Diagnostics: counted.
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(crate::copystat::C::IndirectBounded, 1);
    // SAFETY: an open list; our root signature and pipeline; live source,
    // count, scratch destination, and budget buffers. `src` and `count` stay
    // in `COMMON` / `GENERIC_READ` via implicit buffer promotion, and the
    // scratch destination stays `COMMON`, as the host copies do.
    unsafe {
        let mut bound = false;
        for &(src_gpu, count_gpu, dst_gpu, constants, records) in passes {
            if records == 0 {
                continue;
            }
            if !bound {
                l.bind_pass(&c.root, &c.pso);
                l.pass_uav(4, budget);
                bound = true;
            }
            l.pass_constants(0, &constants);
            l.pass_srv(1, src_gpu);
            l.pass_srv(2, count_gpu);
            l.pass_uav(3, dst_gpu);
            l.pass_dispatch(records.div_ceil(64), 1, 1);
        }
    }
}

#[cfg(test)]
mod mesh_bound_tests {
    use super::validate_layout;

    /// As the title has them: some strides, and counts of none to thousands.
    #[test]
    fn the_places_of_mesh_records_are_as_far_apart_as_the_titles() {
        assert_eq!(validate_layout((10, 12, 1), 4, None), Some(12));
        assert_eq!(validate_layout((10, 32, 4096), 64, Some(8)), Some(131_072));
        assert_eq!(validate_layout((10, 8, 1), 0, None), None);
        assert_eq!(validate_layout((10, 14, 1), 0, None), None);
    }
}

#[cfg(test)]
mod clamp_shader_tests {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, ID3DBlob};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    use windows::core::{Interface, PCSTR, s};

    use super::{IN_PARTS, PART, SOURCE, SPLIT, make_for, record_clamp_at};

    #[test]
    fn clamp_shader_compiles_and_uses_group_aggregated_atomics() {
        assert!(SOURCE.contains("InterlockedAdd(budget[6], n, was)"));
        assert!(SOURCE.contains("InterlockedAdd(budget[5], changed_count, was)"));
        assert!(!SOURCE.contains("InterlockedAdd(budget[6], 1u"));
        assert!(!SOURCE.contains("InterlockedAdd(budget[5], 1u"));
        // The shader's parts are the host's: it writes SPLIT records, the host executes SPLIT.
        assert!(SOURCE.contains(&format!("static const uint SPLIT = {SPLIT};")), "the shader's SPLIT is not indirect::SPLIT");
        assert!(SOURCE.contains("if (c > BUDGET - total_cost) {\n                total_cost = BUDGET + 1u;\n                break;\n            }"));

        let mut code: Option<ID3DBlob> = None;
        let mut errors: Option<ID3DBlob> = None;
        // SAFETY: static source string and entry/target literals live for the call.
        let res = unsafe {
            D3DCompile(
                SOURCE.as_ptr().cast(),
                SOURCE.len(),
                PCSTR::null(),
                None,
                None,
                s!("main"),
                s!("cs_5_1"),
                0,
                0,
                &mut code,
                Some(&mut errors),
            )
        };
        assert!(res.is_ok(), "indirect clamp shader failed to compile: {res:?}");
        let blob = code.expect("compiled DXBC blob");
        // SAFETY: valid COM blob returned by D3DCompile.
        assert!(unsafe { blob.GetBufferSize() } > 0);
    }

    #[test]
    #[ignore = "requires a D3D12 device"]
    fn clamp_shader_executes_bit_exact_on_hardware() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation on the default adapter.
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }
            .expect("D3D12CreateDevice failed");
        let device = device.expect("D3D12 device");
        let clamp = make_for(&device).expect("compile clamp pipeline");

        // Helper for a mapped shared UAV buffer (CPU write-back + GPU read/write).
        let make_shared = |bytes: u64| -> (ID3D12Resource, *mut u32) {
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut buf: Option<ID3D12Resource> = None;
            let mut ptr = std::ptr::null_mut();
            // SAFETY: plain creation and mapping of a CPU-accessible UAV buffer.
            unsafe {
                device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COMMON,
                        None,
                        &mut buf,
                    )
                    .expect("CreateCommittedResource failed");
                let b = buf.unwrap();
                b.Map(0, None, Some(&mut ptr)).expect("Map failed");
                std::ptr::write_bytes(ptr.cast::<u8>(), 0, bytes as usize);
                (b, ptr.cast::<u32>())
            }
        };

        // 1. Multi-group draw clamping fast path (70 records across 2 groups: 69 valid + 1 sentinel).
        let (src, src_p) = make_shared(4096);
        let (dst, dst_p) = make_shared(4096);
        let (budget, budget_p) = make_shared(256);
        // SAFETY: writing within the 4096-byte mapped src buffer (70 * 16 = 1120 bytes).
        unsafe {
            for i in 0..70u32 {
                let base = (i * 4) as usize;
                if i == 5 {
                    // Unfilled sentinel slot (>= 2^23) -> clamped to (0, 0), changed = true.
                    *src_p.add(base) = 1 << 24;
                    *src_p.add(base + 1) = 1;
                } else {
                    *src_p.add(base) = 100;
                    *src_p.add(base + 1) = 3;
                }
                *src_p.add(base + 2) = 7;
                *src_p.add(base + 3) = 11;
            }
        }

        // 1b. Single-group budget saturation slow path (deterministic lane order).
        let (ov_src, ov_src_p) = make_shared(256);
        let (ov_dst, ov_dst_p) = make_shared(256);
        let (ov_budget, ov_budget_p) = make_shared(256);
        // SAFETY: writing 4 draw records (64 bytes) and pre-seeding budget[0].
        unsafe {
            for i in 0..4u32 {
                let base = (i * 4) as usize;
                *ov_src_p.add(base) = if i == 3 { 0 } else { 500 };
                *ov_src_p.add(base + 1) = if i == 3 { 0 } else { 2 }; // cost = 1000 each
                *ov_src_p.add(base + 2) = i;
                *ov_src_p.add(base + 3) = i + 10;
            }
            // Room for 2,500 -> records 0 & 1 fit (2,000), record 2 overflows (1,000 > 500),
            // record 3 has cost 0 so still passes unchanged.
            *ov_budget_p.add(0) = (1u32 << 27) - 2_500;
        }

        // 2. Test compute split (IN_PARTS) for 259,200 groups in x: the final gather at 3840x2160.
        let (split_src, split_src_p) = make_shared(256);
        let (split_dst, split_dst_p) = make_shared(256);
        let (split_budget, split_budget_p) = make_shared(256);
        // SAFETY: writing 3 dwords into 256-byte buffer.
        unsafe {
            *split_src_p.add(0) = 259_200;
            *split_src_p.add(1) = 1;
            *split_src_p.add(2) = 1;
        }
        // 2b. One group more than the parts hold (524,281): all they hold.
        let (over_src, over_src_p) = make_shared(256);
        let (over_dst, over_dst_p) = make_shared(256);
        let (over_budget, over_budget_p) = make_shared(256);
        // SAFETY: writing 3 dwords into 256-byte buffer.
        unsafe {
            *over_src_p.add(0) = SPLIT * PART + 1;
            *over_src_p.add(1) = 1;
            *over_src_p.add(2) = 1;
        }

        // 2c. A record nothing wrote. 2d. A list whose budget is spent.
        let (unwritten_src, unwritten_src_p) = make_shared(256);
        let (unwritten_dst, unwritten_dst_p) = make_shared(256);
        let (unwritten_budget, _) = make_shared(256);
        let (spent_src, spent_src_p) = make_shared(256);
        let (spent_dst, spent_dst_p) = make_shared(256);
        let (spent_budget, spent_budget_p) = make_shared(256);
        // SAFETY: writing 3 dwords into each 256-byte buffer.
        unsafe {
            unwritten_src_p.cast::<[u32; 3]>().write([u32::MAX, 1, 1]);
            spent_src_p.cast::<[u32; 3]>().write([129_600, 1, 1]);
            *spent_budget_p.add(0) = 1 << 27;
        }

        // 3. Test mesh indirect (rkind = 10) with 3 records: 2 valid (10, 50) + 1 invalid (0xFFFF_FFFF).
        let (mesh_src, mesh_src_p) = make_shared(256);
        let (mesh_dst, mesh_dst_p) = make_shared(256);
        let (mesh_budget, mesh_budget_p) = make_shared(256);
        // SAFETY: writing 9 dwords into 256-byte buffer.
        unsafe {
            *mesh_src_p.add(0) = 10;
            *mesh_src_p.add(1) = 1;
            *mesh_src_p.add(2) = 1;
            *mesh_src_p.add(3) = 50;
            *mesh_src_p.add(4) = 1;
            *mesh_src_p.add(5) = 1;
            *mesh_src_p.add(6) = u32::MAX;
            *mesh_src_p.add(7) = 1;
            *mesh_src_p.add(8) = 1;
        }

        // 4. Upper-bound saturation stress test: 64 active draw records each at the
        // max per-record draw cost (vertex_count = 1, instance_count = 1 << 26 -> cost = 2^26).
        // Combined with the source invariant check above, verifies that only the first 2
        // records (2 * 2^26 == BUDGET == 2^27) pass and records 2..64 are clamped to 0.
        let (wrap_src, wrap_src_p) = make_shared(4096);
        let (wrap_dst, wrap_dst_p) = make_shared(4096);
        let (wrap_budget, wrap_budget_p) = make_shared(256);
        // SAFETY: writing 64 * 16 = 1024 bytes into 4096-byte buffer.
        unsafe {
            for i in 0..64u32 {
                let base = (i * 4) as usize;
                *wrap_src_p.add(base) = 1;
                *wrap_src_p.add(base + 1) = 1u32 << 26;
                *wrap_src_p.add(base + 2) = i;
                *wrap_src_p.add(base + 3) = i + 1;
            }
        }

        // SAFETY: plain D3D12 command queue/list execution and fence sync.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .expect("CreateCommandQueue");
            let alloc: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .expect("CreateCommandAllocator");
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .expect("CreateCommandList");

            assert!(record_clamp_at(
                &clamp,
                &list,
                (&dst, 0),
                budget.GetGPUVirtualAddress(),
                (&src, 0),
                None,
                (0, 16, 70),
                0,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&ov_dst, 0),
                ov_budget.GetGPUVirtualAddress(),
                (&ov_src, 0),
                None,
                (0, 16, 4),
                0,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&split_dst, 0),
                split_budget.GetGPUVirtualAddress(),
                (&split_src, 0),
                None,
                (2, 12, 1),
                IN_PARTS,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&over_dst, 0),
                over_budget.GetGPUVirtualAddress(),
                (&over_src, 0),
                None,
                (2, 12, 1),
                IN_PARTS,
            ));
            for (src, dst, budget) in
                [(&unwritten_src, &unwritten_dst, &unwritten_budget), (&spent_src, &spent_dst, &spent_budget)]
            {
                let budget = budget.GetGPUVirtualAddress();
                assert!(record_clamp_at(&clamp, &list, (dst, 0), budget, (src, 0), None, (2, 12, 1), IN_PARTS));
            }
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&mesh_dst, 0),
                mesh_budget.GetGPUVirtualAddress(),
                (&mesh_src, 0),
                None,
                (10, 12, 3),
                0,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&wrap_dst, 0),
                wrap_budget.GetGPUVirtualAddress(),
                (&wrap_src, 0),
                None,
                (0, 16, 64),
                0,
            ));

            list.Close().expect("Close");
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("CreateFence");
            let event = CreateEventW(None, false, false, None).expect("CreateEventW");
            queue.Signal(&fence, 1).expect("Signal");
            fence.SetEventOnCompletion(1, event).expect("SetEventOnCompletion");
            WaitForSingleObject(event, INFINITE);
            let _ = CloseHandle(event);

            // Verify Case 1 (70 draws across 2 groups: record 5 sentinel -> 0, all 69 valid preserved).
            assert_eq!((*dst_p.add(0), *dst_p.add(1), *dst_p.add(2), *dst_p.add(3)), (100, 3, 7, 11));
            assert_eq!((*dst_p.add(5 * 4), *dst_p.add(5 * 4 + 1)), (0, 0));
            assert_eq!((*dst_p.add(69 * 4), *dst_p.add(69 * 4 + 1)), (100, 3));
            assert_eq!(*budget_p.add(0), 69 * 300);
            assert_eq!(*budget_p.add(1), 0, "non-mesh dispatch must not touch largest_asked");
            assert_eq!(*budget_p.add(2), 0, "non-mesh dispatch must not touch all_asked");
            assert_eq!(*budget_p.add(5), 1, "only sentinel draw changed");
            assert_eq!(*budget_p.add(6), 70, "all 70 draw records counted");

            // Verify Case 1b (budget saturation slow path).
            assert_eq!((*ov_dst_p.add(0), *ov_dst_p.add(1)), (500, 2));
            assert_eq!((*ov_dst_p.add(4), *ov_dst_p.add(5)), (500, 2));
            assert_eq!((*ov_dst_p.add(8), *ov_dst_p.add(9)), (0, 0));
            assert_eq!((*ov_dst_p.add(12), *ov_dst_p.add(13)), (0, 0));
            assert_eq!(*ov_budget_p.add(0), 1u32 << 27, "budget should saturate cleanly");
            assert_eq!(*ov_budget_p.add(5), 1, "only record 2 overflowed");
            assert_eq!(*ov_budget_p.add(6), 4, "all 4 records counted");

            // Verify Case 2 (compute split: 3 x 65535 + 62595 = 259200, four parts and the others empty).
            assert_eq!((*split_dst_p.add(0), *split_dst_p.add(1), *split_dst_p.add(2)), (65_535, 1, 1));
            assert_eq!((*split_dst_p.add(3), *split_dst_p.add(4), *split_dst_p.add(5)), (65_535, 1, 1));
            assert_eq!((*split_dst_p.add(6), *split_dst_p.add(7), *split_dst_p.add(8)), (65_535, 1, 1));
            assert_eq!((*split_dst_p.add(9), *split_dst_p.add(10), *split_dst_p.add(11)), (62_595, 1, 1));
            assert_eq!((*split_dst_p.add(12), *split_dst_p.add(15)), (0, 0));
            assert_eq!(*split_dst_p.add(21), 0, "the eighth");
            assert_eq!(*split_budget_p.add(0), 0, "a dispatch in parts charges nothing");
            assert_eq!(*split_budget_p.add(5), 0);
            assert_eq!(*split_budget_p.add(6), 1);

            // Verify Case 2b (over the parts: every part full, the group over lost, counted as changed).
            for part in 0..SPLIT as usize {
                let at = over_dst_p.add(part * 3);
                assert_eq!((*at, *at.add(1), *at.add(2)), (PART, 1, 1), "part {part}");
            }
            assert_eq!(*over_budget_p.add(0), 0);
            assert_eq!(*over_budget_p.add(5), 1, "the clamped record is counted as changed");
            assert_eq!(*over_budget_p.add(6), 1);

            // Verify Case 2c (all ones, a record nothing wrote: its first 65,535 groups alone).
            assert_eq!((*unwritten_dst_p.add(0), *unwritten_dst_p.add(3)), (PART, 0));

            // Verify Case 2d (the budget spent: a dispatch in parts still runs whole).
            assert_eq!((*spent_dst_p.add(0), *spent_dst_p.add(3)), (PART, 129_600 - PART));

            // Verify Case 3 (mesh: 10 + 50 valid, u32::MAX clamped to 0).
            assert_eq!((*mesh_dst_p.add(0), *mesh_dst_p.add(1), *mesh_dst_p.add(2)), (10, 1, 1));
            assert_eq!((*mesh_dst_p.add(3), *mesh_dst_p.add(4), *mesh_dst_p.add(5)), (50, 1, 1));
            assert_eq!((*mesh_dst_p.add(6), *mesh_dst_p.add(7), *mesh_dst_p.add(8)), (0, 0, 0));
            assert_eq!(*mesh_budget_p.add(0), 60 * 128);
            assert_eq!(*mesh_budget_p.add(1), 50, "largest_asked = 50");
            assert_eq!(*mesh_budget_p.add(2), 60, "all_asked = 10 + 50");
            assert_eq!(*mesh_budget_p.add(5), 1, "1 mesh sentinel record changed");
            assert_eq!(*mesh_budget_p.add(6), 3, "all 3 mesh records counted");

            // Verify Case 4 (64 * 2^26 upper-bound saturation stress test: only records 0 and 1 fit).
            for i in 0..64usize {
                let expected = if i < 2 { (1, 1u32 << 26) } else { (0, 0) };
                assert_eq!(
                    (*wrap_dst_p.add(i * 4), *wrap_dst_p.add(i * 4 + 1)),
                    expected,
                    "record {i} mismatch in 64x2^26 upper-bound saturation test"
                );
            }
            assert_eq!(*wrap_budget_p.add(0), 1u32 << 27, "budget must saturate at BUDGET");
            assert_eq!(*wrap_budget_p.add(5), 62, "records 2..64 (62 records) must be clamped");
            assert_eq!(*wrap_budget_p.add(6), 64, "all 64 records counted");
        }
    }
}
