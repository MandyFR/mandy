//! The fed graphics heap's copies as rows of one dispatch (`LEONIDA_HEAP_SCATTER`): ours, not the model's.
//!
//! The model records one `CopyBufferRegion` per queued copy of the fed heap, and so did ours: 7,500 to 9,800 a frame
//! on the submitting thread, about 37 % of its busy time in [`super::send`] while the card waits for it. Here each
//! such copy is a row of a table in upload memory (its source, its place in the card buffer, its length), and one
//! dispatch on a compute queue writes every row's bytes, and no other byte.
//!
//! Rows of one run share no byte (`super::runs`): the dispatch writes them in any order, and the runs one after the
//! other, with one barrier between two. Pieces are cut exactly (`crate::staging::Staging::exact`), so a row begins and
//! ends anywhere: the shader writes the card's words, a whole word with a store, a word the row holds only in part
//! with an atomic AND of the other bytes and an atomic OR of its own, so that two rows of a run that share a word both
//! land.

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

/// The shader: one group a row ([`Row`]), each of its threads a word of the card at a time, or a block of 16 bytes
/// where the row's source and card agree on 16 (its body, `Load4` and `Store4`). A word the row holds whole is stored; one it holds in part takes an atomic AND of the row's bytes out, then an atomic OR of them in, so
/// that the word's other bytes (another row's of the run, or the card's) stay. It loads only the one or two words of
/// the source that hold the bytes it needs (`ByteAddressBuffer` reads whole words at multiples of 4), and never a word
/// outside those that hold the row's bytes. The root views have no bounds: a row past the card's last word or its
/// source's writes and reads nothing (the CPU sends such a copy as a copy already, [`plan`]). The sources are declared volatile: the
/// CPU goes on writing other parts of the arenas while a dispatch reads them.
pub(super) const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=8, b0), SRV(t0, flags = DATA_VOLATILE), SRV(t1, flags = DATA_VOLATILE), SRV(t2, flags = DATA_VOLATILE), SRV(t3, flags = DATA_VOLATILE), SRV(t4), UAV(u0)"
// The dispatch's rows, from `first` (one group a row); the card's bytes and each source's, taken down to 4.
cbuffer Part : register(b0) { uint first; uint rows; uint card_bytes; uint unused; uint4 source_bytes; };
ByteAddressBuffer src0 : register(t0);
ByteAddressBuffer src1 : register(t1);
ByteAddressBuffer src2 : register(t2);
ByteAddressBuffer src3 : register(t3);
// Per row: where its bytes begin in its source, where they go in the card, how many, its source (the slot is the
// low two bits).
ByteAddressBuffer table : register(t4);
RWByteAddressBuffer card : register(u0);
uint load(uint slot, uint at) {
    if (slot == 0u) return src0.Load(at);
    if (slot == 1u) return src1.Load(at);
    if (slot == 2u) return src2.Load(at);
    return src3.Load(at);
}
uint4 load4(uint slot, uint at) {
    if (slot == 0u) return src0.Load4(at);
    if (slot == 1u) return src1.Load4(at);
    if (slot == 2u) return src2.Load4(at);
    return src3.Load4(at);
}
uint bytes_of(uint slot) {
    if (slot == 0u) return source_bytes.x;
    if (slot == 1u) return source_bytes.y;
    if (slot == 2u) return source_bytes.z;
    return source_bytes.w;
}
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 g : SV_GroupID, uint t : SV_GroupIndex) {
    if (g.x >= rows) return;
    uint4 row = table.Load4((first + g.x) * 16u);
    uint src = row.x;
    uint dst = row.y;
    uint len = row.z;
    uint slot = row.w & 3u;
    uint end = dst + len;
    uint src_end = src + len;
    if (len == 0u || end < dst || end > card_bytes || src_end < src || src_end > bytes_of(slot)) return;
    uint past = (end + 3u) & ~3u;
    uint d0 = dst & ~3u;
    // Where the source and the card agree on 16, the body [body, body_end) goes in 16-byte blocks; the words before and
    // after it (all the words where there is no body) one at a time.
    uint body = past;
    uint body_end = past;
    if (((src ^ dst) & 15u) == 0u) {
        uint from16 = (dst + 15u) & ~15u;
        uint to16 = end & ~15u;
        if (from16 < to16) {
            body = from16;
            body_end = to16;
        }
    }
    for (uint b = body + t * 16u; b < body_end; b += 1024u) {
        card.Store4(b, load4(slot, src + (b - dst)));
    }
    uint head = (body - d0) / 4u;
    uint words = head + (past - body_end) / 4u;
    for (uint i = t; i < words; i += 64u) {
        uint d = i < head ? d0 + i * 4u : body_end + (i - head) * 4u;
        // The row's bytes of this word, [lo, hi), and where they begin in the source.
        uint lo = max(d, dst);
        uint hi = min(d + 4u, end);
        uint s = src + (lo - dst);
        uint n = hi - lo;
        uint o = s & 3u;
        uint a = s & ~3u;
        uint w0 = load(slot, a);
        uint w1 = 0u;
        if (o + n > 4u) {
            w1 = load(slot, a + 4u);
        }
        uint x = w0;
        if (o != 0u) {
            x = (w0 >> (o * 8u)) | (w1 << (32u - o * 8u));
        }
        uint p = lo - d;
        uint v = x << (p * 8u);
        uint mask = 0xffffffffu;
        if (n != 4u) {
            mask = ((1u << (n * 8u)) - 1u) << (p * 8u);
        }
        if (mask == 0xffffffffu) {
            card.Store(d, v);
        } else {
            uint was;
            card.InterlockedAnd(d, ~mask, was);
            card.InterlockedOr(d, v & mask, was);
        }
    }
}
"#;

/// The shader's root signature and pipeline.
pub(super) struct Pass {
    pub(super) root: ID3D12RootSignature,
    pub(super) pso: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// The pass, made at the first ask on `device` (the copy queue's); `None`, said once, where the shader or its pipeline
/// could not be made: the sends then stay copies on the copy queue.
pub(super) fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| match make(device) {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(
                "the fed graphics heap's copies as rows: no pass ({e}); they stay copies on the copy queue \
                 (LEONIDA_HEAP_SCATTER, said once)"
            );
            None
        }
    })
    .as_ref()
}

fn make(device: &ID3D12Device) -> windows::core::Result<Pass> {
    // SAFETY: the literal names are NUL-terminated; the code lives through the calls; the root signature is inside it.
    unsafe {
        let code =
            crate::compiler::compile_named(SOURCE, s!("scatter"), s!("main"), s!("cs_5_1"), 0)?;
        let bytes = code.bytes()?;
        let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
        let pso: ID3D12PipelineState =
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: bytes.as_ptr().cast(),
                    BytecodeLength: bytes.len(),
                },
                ..Default::default()
            })?;
        crate::host::name(&pso, || {
            "leonida: the fed graphics heap's copies as rows".into()
        });
        Ok(Pass { root, pso })
    }
}

/// The most bytes of the card one row holds: a group of 64 threads, a word each, sixteen times.
pub(super) const CHUNK: u64 = 4096;
/// The most groups (one a row) of one dispatch.
pub(super) const GROUPS_MOST: u32 = 65_535;
/// The sources one dispatch reads.
pub(super) const SOURCES: usize = 4;

/// One row of the table, as the shader reads it (`Load4` at 16 bytes a row).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Row {
    /// Where the bytes begin in the source.
    pub(super) src: u32,
    /// Where they go in the card buffer.
    pub(super) dst: u32,
    /// How many, at most [`CHUNK`].
    pub(super) len: u32,
    /// The source's number in the send: its slot in the dispatch is the low two bits, its dispatch's sources the
    /// rest ([`SOURCES`] a dispatch).
    pub(super) source: u32,
}

const _: () = assert!(size_of::<Row>() == 16, "a row is the shader's 16 bytes");

/// What the plan reads of a copy of the send.
#[derive(Clone, Copy, Debug)]
pub(super) struct Item {
    /// The buffer it writes (a key, the same for the same buffer).
    pub(super) to: usize,
    /// For a copy of the fed heap out of an arena: its source's number in the send (`widths` of [`plan`]).
    pub(super) source: usize,
    /// Where its bytes begin in its source, where they go, how many.
    pub(super) offset: u64,
    pub(super) at: u64,
    pub(super) len: u64,
    /// A copy of the fed heap (`crate::host::CopyClass::Heap`).
    pub(super) heap: bool,
    /// Its upload buffer is an arena (`crate::staging`), not a buffer of its own.
    pub(super) arena: bool,
}

/// What the recording does, in order.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The copies of a run that stay copies (the send's indices, in queue order): joined and recorded as before.
    Copies(Vec<usize>),
    /// Rows `[first, first + count)` of the table, one group a row, reading the sources of dispatch `group` (sources
    /// `SOURCES * group` on, one a slot).
    Dispatch { first: u32, count: u32, group: u32 },
    /// Between two runs: what the run before wrote is written before the next reads or writes it.
    Barrier,
}

/// Why a send with copies of the fed heap goes as copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kept {
    /// A copy of the fed heap out of an upload buffer of its own (the first fill, a piece over 4 MiB): the card
    /// buffer would be written as a copy's destination and as unordered access between two boundaries.
    Own,
    /// Another class's copy writes the card buffer, or the copies of the fed heap go to two buffers, or a buffer is
    /// past 32-bit offsets (the card within a chunk of them: the shader's loop must not wrap). None of these is
    /// expected.
    Other,
    /// A copy of the fed heap ends past its card's last word or its source's (each taken down to 4): the shader moves
    /// whole words, and its root views have no bounds, so the send goes as copies (none expected).
    Past,
}

/// A send's steps and rows.
#[derive(Debug, Default)]
pub(super) struct Plan {
    pub(super) steps: Vec<Step>,
    pub(super) rows: Vec<Row>,
    /// The copies of the fed heap taken as rows, and their bytes.
    pub(super) copies: u64,
    pub(super) bytes: u64,
    /// Words of the card written in part (by the atomics), over all rows.
    pub(super) masked: u64,
    pub(super) dispatches: u64,
    pub(super) barriers: u64,
}

/// The rows of a copy of `len` bytes from `offset` of its source to `at` of the card, `(source, card, length)` each:
/// cut where the card's bytes pass a multiple of `chunk` (a multiple of 4), so that only the copy's own first and last
/// words are written in part.
pub(super) fn rows_of(
    offset: u64,
    at: u64,
    len: u64,
    chunk: u64,
) -> impl Iterator<Item = (u64, u64, u64)> {
    let end = at + len;
    let mut dst = at;
    std::iter::from_fn(move || {
        if dst >= end {
            return None;
        }
        let to = ((dst / chunk + 1) * chunk).min(end);
        let row = (offset + (dst - at), dst, to - dst);
        dst = to;
        Some(row)
    })
}

/// The words of the card that `[dst, dst + len)` (`len` > 0) holds only in part, each with the mask of the bytes of it
/// the range holds (lowest byte first): its first word and its last, one where the two are the same word, none where
/// the range begins and ends on 4.
pub(super) fn edge_masks(dst: u64, len: u64) -> [Option<(u64, u32)>; 2] {
    let end = dst + len;
    let part = |word: u64| {
        let (lo, hi) = (dst.max(word) - word, end.min(word + 4) - word);
        let bytes = if hi - lo == 4 {
            u32::MAX
        } else {
            (1u32 << (8 * (hi - lo))) - 1
        };
        Some((word, bytes << (8 * lo))).filter(|&(_, mask)| mask != u32::MAX)
    };
    let (first, last) = (dst & !3, (end - 1) & !3);
    [part(first), if last == first { None } else { part(last) }]
}

/// The steps of a send all of whose copies stay copies: its runs, a barrier between two.
pub(super) fn copy_steps(runs: Vec<Vec<usize>>) -> Vec<Step> {
    let mut steps = Vec::with_capacity(2 * runs.len());
    for run in runs {
        if !steps.is_empty() {
            steps.push(Step::Barrier);
        }
        steps.push(Step::Copies(run));
    }
    steps
}

/// The steps and rows of a send whose copies of the fed heap go as rows: `items` its copies, `runs` its runs
/// (`super::runs`, the copies left out already left out), `card_bytes` the bytes of the card buffer the copies of the
/// fed heap go to, `widths` the bytes of their sources by number ([`Item::source`]). In each run the other copies
/// stay copies, and the run's rows are one dispatch for each [`SOURCES`] sources they read (more where they are more
/// than [`GROUPS_MOST`]). A copy past the card's last word or its source's keeps the send as copies. `Err` where the
/// send goes as copies.
pub(super) fn plan(
    items: &[Item],
    runs: &[Vec<usize>],
    card_bytes: u64,
    widths: &[u64],
) -> Result<Plan, Kept> {
    let kept = || runs.iter().flatten().map(|&i| &items[i]);
    if kept().any(|it| it.heap && !it.arena) {
        return Err(Kept::Own);
    }
    let card = kept().find(|it| it.heap).map(|it| it.to);
    if kept().any(|it| it.heap != (Some(it.to) == card))
        || card_bytes > u64::from(u32::MAX) - CHUNK
        || widths.iter().any(|&w| w > u64::from(u32::MAX))
    {
        return Err(Kept::Other);
    }
    // The shader writes and reads whole words: a row ends on or before the last word of the card and of its source.
    let card_end = card_bytes & !3;
    let mut plan = Plan {
        steps: Vec::with_capacity(3 * runs.len()),
        rows: Vec::with_capacity(items.len()),
        ..Plan::default()
    };
    let mut grouped: Vec<(u32, Row)> = Vec::new();
    for run in runs {
        let mut copies = Vec::new();
        grouped.clear();
        for &i in run {
            let it = &items[i];
            if !it.heap {
                copies.push(i);
                continue;
            }
            let source_end = widths.get(it.source).map_or(0, |w| w & !3);
            if it.at + it.len > card_end || it.offset + it.len > source_end {
                return Err(Kept::Past);
            }
            plan.copies += 1;
            plan.bytes += it.len;
            for (src, dst, len) in rows_of(it.offset, it.at, it.len, CHUNK) {
                plan.masked += edge_masks(dst, len).iter().flatten().count() as u64;
                let row = Row {
                    src: src as u32,
                    dst: dst as u32,
                    len: len as u32,
                    source: it.source as u32,
                };
                grouped.push(((it.source / SOURCES) as u32, row));
            }
        }
        if copies.is_empty() && grouped.is_empty() {
            continue;
        }
        if !plan.steps.is_empty() {
            plan.steps.push(Step::Barrier);
            plan.barriers += 1;
        }
        if !copies.is_empty() {
            plan.steps.push(Step::Copies(copies));
        }
        // The run's rows by their dispatch's sources, each in queue order.
        grouped.sort_by_key(|&(group, _)| group);
        for same in grouped.chunk_by(|a, b| a.0 == b.0) {
            let group = same[0].0;
            let mut first = plan.rows.len();
            plan.rows.extend(same.iter().map(|&(_, row)| row));
            while first < plan.rows.len() {
                let count = (plan.rows.len() - first).min(GROUPS_MOST as usize);
                plan.steps.push(Step::Dispatch {
                    first: first as u32,
                    count: count as u32,
                    group,
                });
                plan.dispatches += 1;
                first += count;
            }
        }
    }
    Ok(plan)
}

/// The most bytes of a copy of the fed heap out of an upload buffer of its own that the staging takes ([`stage`]): the
/// first fill (the whole fed part) is larger, and keeps its send as copies.
pub(super) const STAGE_OWN_MOST: u64 = 64 << 20;

/// How far apart two copies out of one source may be read by one staging copy ([`stage`]): further apart, each range
/// is a copy of its own, so that a send does not copy most of an arena for two pieces at its ends.
pub(super) const STAGE_GAP: u64 = 64 << 10;

/// One copy of the bytes a send's rows read from a source into the staging buffer in the card's memory ([`stage`]):
/// `len` bytes from `from` of source `source` to `at` of the staging buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StageCopy {
    pub(super) source: usize,
    pub(super) from: u64,
    pub(super) len: u64,
    pub(super) at: u64,
}

/// A send's staging ([`stage`]): its copies, and the staging buffer's bytes (a multiple of 16).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Stage {
    pub(super) copies: Vec<StageCopy>,
    pub(super) bytes: u64,
}

/// `LEONIDA_HEAP_SCATTER=staged` (and `=staged-check`): the bytes a send's rows read go first to a buffer in the card's
/// memory, one copy for each range of a source the rows read ([`STAGE_GAP`]), and the rows read them there instead of
/// in the upload memory over the bus. The fed heap's copies out of upload buffers of their own are staged too, up to
/// `own_most` bytes each (larger ones, the first fill, keep the send as copies, [`Kept::Own`]). Each range is taken
/// from a multiple of 16 of its source to a multiple of 16 of the staging buffer, so that a byte's place mod 16 stays
/// (the shader's 16-byte blocks, [`SOURCE`]). Returns the staging and `items` read from it: the kept copies of the fed
/// heap that are staged read source 0 (the staging buffer) at their place there, as arena pieces; a copy past its
/// source's bytes reads a source there is none of (the plan refuses it).
pub(super) fn stage(
    items: &[Item],
    runs: &[Vec<usize>],
    widths: &[u64],
    own_most: u64,
) -> (Stage, Vec<Item>) {
    let mut out = items.to_vec();
    // The kept copies of the fed heap to stage: (source, from, to, item).
    let mut wanted: Vec<(usize, u64, u64, usize)> = Vec::new();
    for &i in runs.iter().flatten() {
        let it = &items[i];
        if !it.heap || it.len == 0 || (!it.arena && it.len > own_most) {
            continue;
        }
        if it.offset + it.len > widths.get(it.source).copied().unwrap_or(0) {
            out[i].source = usize::MAX;
            continue;
        }
        wanted.push((it.source, it.offset, it.offset + it.len, i));
    }
    wanted.sort_unstable();
    let mut stage = Stage::default();
    let mut k = 0;
    while k < wanted.len() {
        let (source, lo, mut hi, _) = wanted[k];
        let mut j = k + 1;
        while j < wanted.len() && wanted[j].0 == source && wanted[j].1 <= hi + STAGE_GAP {
            hi = hi.max(wanted[j].2);
            j += 1;
        }
        let (from, to) = (lo & !15, hi.next_multiple_of(16).min(widths[source]));
        let at = stage.bytes;
        stage.copies.push(StageCopy {
            source,
            from,
            len: to - from,
            at,
        });
        stage.bytes = (at + to - from).next_multiple_of(16);
        for &(_, offset, _, i) in &wanted[k..j] {
            out[i] = Item {
                source: 0,
                offset: at + (offset - from),
                arena: true,
                ..out[i]
            };
        }
        k = j;
    }
    (stage, out)
}

/// What `LEONIDA_HEAP_SCATTER`'s value asks besides the rows: the staging ([`stage`]) and the check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Variant {
    pub(super) staged: bool,
    pub(super) check: bool,
    /// `queue`: the sends go to the compute queue, as copies (no rows): what the queue costs apart from the rows.
    pub(super) queue: bool,
}

/// [`Variant`] of the value: `staged` and `staged-check` stage, `check` and `staged-check` check, `queue` keeps the
/// copies on the compute queue; any other value (`1`) none of these.
pub(super) fn variant(value: Option<&str>) -> Variant {
    let value = value.unwrap_or("");
    Variant {
        staged: value.starts_with("staged"),
        check: value == "check" || value == "staged-check",
        queue: value == "queue",
    }
}

/// The card's ranges the check reads back for the fed heap's copies `copies` (`(place, length)` each, in queue
/// order): each copy's bytes widened to whole words, and one word more on each side, inside the card's first
/// `card_bytes` (taken down to 4); merged where they meet or touch, `(place, length)` each, in order of place. Read before
/// the send and after it, the words around the copies show a byte written where no copy writes.
pub(super) fn check_ranges(copies: &[(u64, u64)], card_bytes: u64) -> Vec<(u64, u64)> {
    let end = card_bytes & !3;
    let mut spans: Vec<(u64, u64)> = copies
        .iter()
        .filter(|&&(_, len)| len != 0)
        .map(|&(at, len)| {
            (
                (at & !3).saturating_sub(4),
                ((at + len).next_multiple_of(4) + 4).min(end),
            )
        })
        .filter(|&(from, to)| from < to)
        .collect();
    spans.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(spans.len());
    for (from, to) in spans {
        match merged.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    merged
        .into_iter()
        .map(|(from, to)| (from, to - from))
        .collect()
}

/// What the card holds in `ranges` ([`check_ranges`], one after the other) once `copies` have run in queue order (a
/// later copy's bytes over an earlier one's): each copy's bytes are `bytes(i)`, of copy `i`. With, for each byte,
/// whether a copy writes it: a byte none writes must be as it was before the send. Built from the copies, not from
/// the rows, so that the check also sees a row that reads the wrong source or writes the wrong place.
pub(super) fn expected<'b>(
    copies: &[(u64, u64)],
    ranges: &[(u64, u64)],
    mut bytes: impl FnMut(usize) -> &'b [u8],
) -> (Vec<u8>, Vec<bool>) {
    let mut packed = Vec::with_capacity(ranges.len());
    let mut total = 0;
    for &(_, len) in ranges {
        packed.push(total);
        total += len;
    }
    let (mut out, mut held) = (vec![0u8; total as usize], vec![false; total as usize]);
    for (i, &(place, len)) in copies.iter().enumerate() {
        if len == 0 {
            continue;
        }
        // The range that holds the copy (each lies inside one).
        let r = ranges.partition_point(|&(from, n)| from + n <= place);
        let at = (packed[r] + place - ranges[r].0) as usize;
        out[at..at + len as usize].copy_from_slice(bytes(i));
        held[at..at + len as usize].fill(true);
    }
    (out, held)
}

/// The check's comparison of what the card held before the send and after it with [`expected`]'s bytes and which of
/// them a copy writes: the bytes a copy writes that differ from its bytes, the bytes no copy writes that changed, and
/// the place of the first of either.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Compared {
    pub(super) differing: u64,
    pub(super) beside: u64,
    pub(super) first: Option<usize>,
}

/// [`Compared`] of `before` and `after` (the read-backs) with `expected` and `held` ([`expected`]).
pub(super) fn compare(before: &[u8], after: &[u8], expected: &[u8], held: &[bool]) -> Compared {
    let mut seen = Compared::default();
    for (i, (((&was, &now), &want), &written)) in
        before.iter().zip(after).zip(expected).zip(held).enumerate()
    {
        if written && now != want {
            seen.differing += 1;
        } else if !written && now != was {
            seen.beside += 1;
        } else {
            continue;
        }
        seen.first.get_or_insert(i);
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check reads the copies' bytes widened to whole words and one word more on each side, inside the card (taken
    /// down to 4), merged where they meet or touch.
    #[test]
    fn the_checks_ranges_are_the_copies_words_and_one_more_on_each_side() {
        assert_eq!(check_ranges(&[(10, 5)], 1 << 16), [(4, 16)]);
        assert_eq!(
            check_ranges(&[(10, 5), (12, 6), (30, 2), (60, 1)], 1 << 16),
            [(4, 32), (56, 12)]
        );
        assert_eq!(
            check_ranges(&[(2, 3), (61, 2)], 66),
            [(0, 12), (56, 8)],
            "inside the card's words"
        );
        assert_eq!(
            check_ranges(&[(40, 8), (16, 8)], 1 << 16),
            [(12, 16), (36, 16)],
            "in order of place"
        );
    }

    /// The check's bytes are the copies' last writes, from the copies in queue order (a later copy's over an earlier
    /// one's), and the bytes around them are marked as written by none.
    #[test]
    fn the_checks_bytes_are_the_copies_last_writes_and_the_rest_is_marked_unwritten() {
        let sources: [Vec<u8>; 3] = [
            (0..64).collect(),
            (100..164).collect(),
            (200..216).collect(),
        ];
        let copies = [(10, 5), (12, 6), (30, 2)];
        let ranges = check_ranges(&copies, 1 << 16);
        assert_eq!(ranges, [(4, 32)]);
        let from = [(0, 0), (1, 10), (2, 3)];
        let (bytes, held) = expected(&copies, &ranges, |i| {
            let (source, at) = from[i];
            &sources[source][at..at + copies[i].1 as usize]
        });
        let mut want = vec![0u8; 32];
        let mut written = vec![false; 32];
        for (i, &(at, len)) in copies.iter().enumerate() {
            let (source, from) = from[i];
            for b in 0..len as usize {
                want[at as usize - 4 + b] = sources[source][from + b];
                written[at as usize - 4 + b] = true;
            }
        }
        assert_eq!(bytes, want);
        assert_eq!(held, written);
        assert_eq!(
            &bytes[6..14],
            &[0, 1, 110, 111, 112, 113, 114, 115],
            "the later copy over the earlier one"
        );
    }

    /// The comparison counts a byte a copy writes that differs from its bytes, and a byte no copy writes that changed
    /// from before the send; the first place is the first of either.
    #[test]
    fn the_comparison_counts_wrong_bytes_and_bytes_written_beside_the_copies() {
        let before = [9, 9, 9, 9, 9, 9];
        let expected = [0, 1, 2, 3, 0, 0];
        let held = [false, true, true, true, false, false];
        assert_eq!(
            compare(&before, &[9, 1, 2, 3, 9, 9], &expected, &held),
            Compared::default()
        );
        assert_eq!(
            compare(&before, &[9, 1, 7, 3, 9, 9], &expected, &held),
            Compared {
                differing: 1,
                beside: 0,
                first: Some(2)
            }
        );
        assert_eq!(
            compare(&before, &[8, 1, 2, 3, 9, 5], &expected, &held),
            Compared {
                differing: 0,
                beside: 2,
                first: Some(0)
            }
        );
        assert_eq!(
            compare(&before, &[9, 1, 2, 4, 9, 0], &expected, &held),
            Compared {
                differing: 1,
                beside: 1,
                first: Some(3)
            }
        );
    }

    /// xorshift, as `super::super::tests::runs_match_the_straightforward_rule_over_random_cases`.
    fn random(seed: u64) -> impl FnMut() -> u64 {
        let mut seed = seed;
        move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        }
    }

    /// A copy of the fed heap out of arena number `source`.
    fn heap(source: usize, offset: u64, at: u64, len: u64) -> Item {
        Item {
            to: 1,
            source,
            offset,
            at,
            len,
            heap: true,
            arena: true,
        }
    }

    /// The shader's work for one row (`SOURCE`'s `main`, as it loads and writes), on the CPU: `card` and `source` the
    /// two buffers' bytes, the words little-endian. A load outside the words that hold the row's source bytes fails the
    /// test (the shader never makes one: its source is a piece of an arena). The 16-byte blocks loaded and the words
    /// loaded.
    fn scatter_reference(card: &mut [u8], source: &[u8], row: Row) -> (u32, u32) {
        let (mut blocks, mut words) = (0, 0);
        let (src, dst, len) = (row.src, row.dst, row.len);
        let end = dst + len;
        let (first, past_src) = (src & !3, (src + len + 3) & !3);
        let load = |a: u32| {
            assert!(
                a >= first && a + 4 <= past_src,
                "a load at {a}, outside the row's source words [{first}, {past_src})"
            );
            u32::from_le_bytes(
                source[a as usize..a as usize + 4]
                    .try_into()
                    .expect("a word"),
            )
        };
        let (past, d0) = ((end + 3) & !3, dst & !3);
        let (mut body, mut body_end) = (past, past);
        if (src ^ dst) & 15 == 0 {
            let (from16, to16) = ((dst + 15) & !15, end & !15);
            if from16 < to16 {
                (body, body_end) = (from16, to16);
            }
        }
        let mut b = body;
        while b < body_end {
            let a = src + (b - dst);
            for w in 0..4 {
                let word = load(a + 4 * w);
                card[(b + 4 * w) as usize..(b + 4 * w + 4) as usize]
                    .copy_from_slice(&word.to_le_bytes());
            }
            blocks += 1;
            b += 16;
        }
        let head = (body - d0) / 4;
        for i in 0..head + (past - body_end) / 4 {
            let d = if i < head {
                d0 + i * 4
            } else {
                body_end + (i - head) * 4
            };
            let (lo, hi) = (d.max(dst), (d + 4).min(end));
            let (s, n) = (src + (lo - dst), hi - lo);
            let (o, a) = (s & 3, s & !3);
            let w0 = load(a);
            let w1 = if o + n > 4 { load(a + 4) } else { 0 };
            words += 1 + u32::from(o + n > 4);
            let x = if o == 0 {
                w0
            } else {
                (w0 >> (o * 8)) | (w1 << (32 - o * 8))
            };
            let p = lo - d;
            let v = x << (p * 8);
            let mask = if n == 4 {
                u32::MAX
            } else {
                ((1u32 << (n * 8)) - 1) << (p * 8)
            };
            let at = d as usize..d as usize + 4;
            let was = u32::from_le_bytes(card[at.clone()].try_into().expect("a word"));
            let word = if mask == u32::MAX {
                v
            } else {
                (was & !mask) | (v & mask)
            };
            card[at].copy_from_slice(&word.to_le_bytes());
        }
        (blocks, words)
    }

    /// A row whose source and card agree on 16 moves its body in 16-byte blocks (one load of four words each) and its
    /// edges in words: 3 to 103 from 35 is five blocks (16 to 96) and six words; one that does not agree moves only
    /// words; one too short for a block only words.
    #[test]
    fn a_row_whose_source_and_card_agree_on_16_moves_its_body_in_blocks() {
        let source: Vec<u8> = (0..256).map(|i| (i % 251 + 1) as u8).collect();
        let mut card = vec![0u8; 256];
        assert_eq!(
            scatter_reference(
                &mut card,
                &source,
                Row {
                    src: 35,
                    dst: 3,
                    len: 100,
                    source: 0
                }
            ),
            (5, 6)
        );
        assert_eq!(&card[3..103], &source[35..135]);
        assert_eq!(
            scatter_reference(
                &mut card,
                &source,
                Row {
                    src: 36,
                    dst: 3,
                    len: 100,
                    source: 0
                }
            )
            .0,
            0
        );
        assert_eq!(
            scatter_reference(
                &mut card,
                &source,
                Row {
                    src: 33,
                    dst: 1,
                    len: 20,
                    source: 0
                }
            ),
            (0, 6)
        );
    }

    /// A copy's rows hold its bytes in order, cut where the card passes a multiple of the chunk: a copy inside one
    /// chunk is one row, one that crosses k multiples is k + 1 rows, and the source moves with the card.
    #[test]
    fn a_copys_rows_hold_its_bytes_cut_where_the_card_passes_a_chunk() {
        assert_eq!(
            rows_of(7, 100, 10, 4096).collect::<Vec<_>>(),
            [(7, 100, 10)]
        );
        assert_eq!(
            rows_of(3, 100, 10_000, 4096).collect::<Vec<_>>(),
            [(3, 100, 3996), (3999, 4096, 4096), (8095, 8192, 1908)]
        );
        assert_eq!(
            rows_of(0, 4096, 4096, 4096).collect::<Vec<_>>(),
            [(0, 4096, 4096)]
        );
        assert_eq!(
            rows_of(5, 4095, 2, 4096).collect::<Vec<_>>(),
            [(5, 4095, 1), (6, 4096, 1)]
        );
        let mut next = random(0x5eed_0001);
        for _ in 0..2000 {
            let (offset, at, len) = (next() % 50_000, next() % 50_000, 1 + next() % 20_000);
            let rows: Vec<_> = rows_of(offset, at, len, CHUNK).collect();
            assert_eq!(
                rows.iter().map(|r| r.2).sum::<u64>(),
                len,
                "the rows hold the copy's bytes"
            );
            let (mut src, mut dst) = (offset, at);
            for &(s, d, l) in &rows {
                assert_eq!(
                    (s, d),
                    (src, dst),
                    "in order, the source moving with the card"
                );
                assert!(l > 0 && l <= CHUNK, "at most a chunk: {l}");
                assert_eq!(
                    d / CHUNK,
                    (d + l - 1) / CHUNK,
                    "inside one chunk of the card"
                );
                (src, dst) = (src + l, dst + l);
            }
        }
    }

    /// The words a range holds in part, against the mask built byte by byte: every place in a word and every length up
    /// to three words; a range inside one word is one word, a range from the middle of a word to the middle of the
    /// next is two with no word between, a range on 4 at both ends none.
    #[test]
    fn the_edge_words_and_their_masks_are_the_bytes_the_range_holds_of_them() {
        assert_eq!(edge_masks(5, 2), [Some((4, 0x00ff_ff00)), None]);
        assert_eq!(
            edge_masks(2, 4),
            [Some((0, 0xffff_0000)), Some((4, 0x0000_ffff))]
        );
        assert_eq!(edge_masks(8, 8), [None, None]);
        assert_eq!(edge_masks(3, 1), [Some((0, 0xff00_0000)), None]);
        assert_eq!(edge_masks(4, 5), [None, Some((8, 0x0000_00ff))]);
        for dst in 0..8u64 {
            for len in 1..=12u64 {
                let mut expected = Vec::new();
                let mut word = dst & !3;
                while word < dst + len {
                    let mask = (0..4u64)
                        .filter(|b| (dst..dst + len).contains(&(word + b)))
                        .fold(0u32, |m, b| m | (0xff << (8 * b)));
                    if mask != u32::MAX {
                        expected.push((word, mask));
                    }
                    word += 4;
                }
                let got: Vec<_> = edge_masks(dst, len).into_iter().flatten().collect();
                assert_eq!(got, expected, "dst {dst}, len {len}");
            }
        }
    }

    /// The shader's word logic gives the bytes a byte copy gives, and leaves every other byte as it was: rows of any
    /// place, length and source place, over a card that holds other bytes.
    #[test]
    fn the_shaders_word_logic_writes_what_a_byte_copy_writes_and_nothing_else() {
        let mut next = random(0x5eed_0003);
        let source: Vec<u8> = (0..1024).map(|i| (i * 7 % 251 + 1) as u8).collect();
        for _ in 0..5000 {
            let len = 1 + next() % 300;
            let dst = next() % (512 - len);
            let src = if next().is_multiple_of(3) {
                // A row whose source and card agree on 16 (blocks for its body).
                (16 * (next() % 40) + dst % 16).min(source.len() as u64 - len - 16)
            } else {
                next() % (source.len() as u64 - len)
            };
            let before: Vec<u8> = (0..512).map(|_| next() as u8).collect();
            let mut expected = before.clone();
            expected[dst as usize..(dst + len) as usize]
                .copy_from_slice(&source[src as usize..(src + len) as usize]);
            let mut card = before;
            let _ = scatter_reference(
                &mut card,
                &source,
                Row {
                    src: src as u32,
                    dst: dst as u32,
                    len: len as u32,
                    source: 0,
                },
            );
            assert_eq!(card, expected, "src {src}, dst {dst}, len {len}");
        }
    }

    /// Rows that share a word but no byte, written by the shader's logic in either order (the atomics' AND and OR of
    /// two rows interleaved), all land: four rows of one byte in one word, two rows meeting inside a word.
    #[test]
    fn rows_that_share_a_word_but_no_byte_all_land_whatever_their_order() {
        let source: Vec<u8> = (1..=64).collect();
        for rows in [
            vec![(0, 9, 1), (1, 10, 1), (2, 11, 1), (3, 8, 1)],
            vec![(10, 5, 6), (40, 11, 3)],
            vec![(20, 13, 1), (30, 14, 9), (50, 6, 7)],
        ] {
            let mut expected = vec![0xEEu8; 32];
            for &(s, d, l) in &rows {
                expected[d..d + l].copy_from_slice(&source[s..s + l]);
            }
            for order in [false, true] {
                let mut card = vec![0xEEu8; 32];
                let mut ordered = rows.clone();
                if order {
                    ordered.reverse();
                }
                for (s, d, l) in ordered {
                    let _ = scatter_reference(
                        &mut card,
                        &source,
                        Row {
                            src: s as u32,
                            dst: d as u32,
                            len: l as u32,
                            source: 0,
                        },
                    );
                }
                assert_eq!(card, expected, "{rows:?}, reversed {order}");
            }
        }
    }

    /// The steps of a send all of whose copies stay copies: each run's copies, a barrier between two runs.
    #[test]
    fn copies_alone_are_their_runs_with_a_barrier_between_two() {
        assert_eq!(
            copy_steps(vec![vec![0, 2], vec![1]]),
            [
                Step::Copies(vec![0, 2]),
                Step::Barrier,
                Step::Copies(vec![1])
            ]
        );
        assert_eq!(copy_steps(vec![vec![3]]), [Step::Copies(vec![3])]);
        assert!(copy_steps(Vec::new()).is_empty());
    }

    /// Over random sends of the fed heap's copies (up to six sources, overlaps, other classes' copies to other buffers):
    /// the rows of a run share no byte, a barrier stands between two runs, the other copies of a run stay copies in its
    /// step, each copy's rows hold its bytes, and each dispatch reads one group of sources and holds at most
    /// `GROUPS_MOST` rows.
    #[test]
    fn a_plans_runs_share_no_byte_and_a_barrier_stands_between_two() {
        let mut next = random(0x5eed_0004);
        for case in 0..1500 {
            let n = 1 + (next() % 40) as usize;
            let items: Vec<Item> = (0..n)
                .map(|_| {
                    let len = 1 + next() % 9000;
                    if next().is_multiple_of(6) {
                        let (to, at, len) =
                            (2 + (next() % 2) as usize, next() % 64, 1 + next() % 16);
                        Item {
                            to,
                            source: 0,
                            offset: 0,
                            at,
                            len,
                            heap: false,
                            arena: true,
                        }
                    } else {
                        heap(
                            (next() % 6) as usize,
                            next() % 100_000,
                            next() % 30_000,
                            len,
                        )
                    }
                })
                .collect();
            let runs = super::super::runs(
                &items
                    .iter()
                    .map(|i| (i.to, i.at, i.len))
                    .collect::<Vec<_>>(),
            );
            let plan = plan(&items, &runs, 64 << 10, &[1 << 20; 6]).expect("rows");
            assert_eq!(
                plan.barriers as usize,
                runs.len().saturating_sub(1),
                "case {case}"
            );
            let mut per_run: Vec<Vec<Step>> = vec![Vec::new()];
            for step in plan.steps {
                if step == Step::Barrier {
                    per_run.push(Vec::new());
                } else {
                    per_run.last_mut().unwrap().push(step);
                }
            }
            assert_eq!(per_run.len(), runs.len(), "case {case}: one part a run");
            let mut rows_of_copy: Vec<u64> = vec![0; n];
            for (run, steps) in runs.iter().zip(&per_run) {
                let others: Vec<usize> = run.iter().copied().filter(|&i| !items[i].heap).collect();
                let copies: Vec<&Vec<usize>> = steps
                    .iter()
                    .filter_map(|s| {
                        if let Step::Copies(c) = s {
                            Some(c)
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(copies.len(), usize::from(!others.is_empty()), "case {case}");
                if let Some(c) = copies.first() {
                    assert_eq!(**c, others, "case {case}: the run's other copies, in order");
                }
                let mut spans: Vec<(u64, u64)> = Vec::new();
                for step in steps {
                    let &Step::Dispatch {
                        first,
                        count,
                        group,
                    } = step
                    else {
                        continue;
                    };
                    assert!((1..=GROUPS_MOST).contains(&count), "case {case}");
                    for row in &plan.rows[first as usize..(first + count) as usize] {
                        assert_eq!(
                            row.source / SOURCES as u32,
                            group,
                            "case {case}: the dispatch's sources"
                        );
                        spans.push((u64::from(row.dst), u64::from(row.dst + row.len)));
                    }
                }
                spans.sort_unstable();
                assert!(
                    spans.windows(2).all(|w| w[0].1 <= w[1].0),
                    "case {case}: rows of a run share no byte"
                );
                for &i in run.iter().filter(|&&i| items[i].heap) {
                    rows_of_copy[i] = items[i].len;
                }
            }
            let bytes: u64 = plan.rows.iter().map(|r| u64::from(r.len)).sum();
            assert_eq!(
                bytes,
                rows_of_copy.iter().sum::<u64>(),
                "case {case}: the rows hold the kept copies' bytes"
            );
            assert_eq!(plan.bytes, bytes, "case {case}");
        }
    }

    /// A send with a copy of the fed heap out of an upload buffer of its own goes as copies, and so does one where
    /// another class's copy writes the card buffer; a send of copies out of arenas does not.
    #[test]
    fn a_send_with_a_heap_copy_of_its_own_buffer_goes_as_copies() {
        let own = Item {
            arena: false,
            ..heap(0, 0, 0, 64)
        };
        let other = Item {
            heap: false,
            ..heap(0, 0, 128, 64)
        };
        let card = 1 << 16;
        assert_eq!(
            plan(&[heap(0, 0, 0, 64), own], &[vec![0, 1]], card, &[1 << 20]).err(),
            Some(Kept::Own)
        );
        assert_eq!(
            plan(&[heap(0, 0, 0, 64), other], &[vec![0, 1]], card, &[1 << 20]).err(),
            Some(Kept::Other)
        );
        let two_cards = Item {
            to: 9,
            ..heap(0, 0, 128, 64)
        };
        assert_eq!(
            plan(
                &[heap(0, 0, 0, 64), two_cards],
                &[vec![0, 1]],
                card,
                &[1 << 20]
            )
            .err(),
            Some(Kept::Other)
        );
        assert_eq!(
            plan(&[heap(0, 0, 0, 64)], &[vec![0]], 1 << 32, &[1 << 20]).err(),
            Some(Kept::Other),
            "past 32 bits"
        );
        // The shader's loop steps 256 bytes a word at a time: a card within a chunk of 2^32 could wrap it.
        let near = u64::from(u32::MAX) - CHUNK + 1;
        assert_eq!(
            plan(&[heap(0, 0, 0, 64)], &[vec![0]], near, &[1 << 20]).err(),
            Some(Kept::Other),
            "a chunk from 2^32"
        );
        let fine = plan(
            &[heap(0, 0, 0, 64), heap(0, 64, 64, 64)],
            &[vec![0, 1]],
            card,
            &[1 << 20],
        )
        .expect("rows");
        assert_eq!((fine.copies, fine.rows.len(), fine.dispatches), (2, 2, 1));
    }

    /// More rows than one dispatch takes go in several, each naming its first row: 70,000 rows of one source are
    /// a dispatch of 65,535 and one of 4,465.
    #[test]
    fn more_rows_than_a_dispatch_takes_go_in_several_from_their_first_row() {
        let items: Vec<Item> = (0..70_000u64).map(|i| heap(0, i, i * 2, 1)).collect();
        let plan = plan(&items, &[(0..70_000).collect()], 1 << 20, &[1 << 20]).expect("rows");
        let dispatches: Vec<&Step> = plan
            .steps
            .iter()
            .filter(|s| matches!(s, Step::Dispatch { .. }))
            .collect();
        assert_eq!(
            dispatches,
            [
                &Step::Dispatch {
                    first: 0,
                    count: 65_535,
                    group: 0
                },
                &Step::Dispatch {
                    first: 65_535,
                    count: 4_465,
                    group: 0
                }
            ]
        );
        assert_eq!((plan.rows.len(), plan.dispatches), (70_000, 2));
    }

    /// Five sources: the rows of the first four are one dispatch, the fifth's another, each row naming its source;
    /// the rows of a dispatch are in queue order.
    #[test]
    fn rows_of_more_than_four_sources_go_in_a_dispatch_for_each_four() {
        let items: Vec<Item> = (0..5).map(|s| heap(4 - s, 0, s as u64 * 16, 16)).collect();
        let plan = plan(&items, &[(0..5).collect()], 1 << 16, &[1 << 20; 5]).expect("rows");
        assert_eq!(
            plan.steps,
            [
                Step::Dispatch {
                    first: 0,
                    count: 4,
                    group: 0
                },
                Step::Dispatch {
                    first: 4,
                    count: 1,
                    group: 1
                }
            ]
        );
        assert_eq!(
            plan.rows.iter().map(|r| r.source).collect::<Vec<_>>(),
            [3, 2, 1, 0, 4]
        );
        assert_eq!(
            plan.rows.iter().map(|r| r.dst).collect::<Vec<_>>(),
            [16, 32, 48, 64, 0]
        );
    }

    /// A copy past the card's last word or its source's (each taken down to 4: the shader writes and reads whole words,
    /// and its root views have no bounds) keeps its send as copies, so that no copy is dropped: one ending in the card's
    /// last, partial word, one ending in the source's; a send whose copies end on those last words goes as rows.
    #[test]
    fn a_copy_past_its_cards_or_sources_last_word_keeps_the_send_as_copies() {
        let fine = [heap(0, 0, 0, 16), heap(0, 0, 32, 32), heap(1, 1018, 24, 2)];
        let rows = plan(&fine, &[(0..3).collect()], 70, &[4096, 1022]).expect("rows");
        assert_eq!(rows.copies, 3);
        let past_card = [heap(0, 0, 0, 16), heap(0, 0, 64, 5)];
        assert_eq!(
            plan(&past_card, &[vec![0, 1]], 70, &[4096]).err(),
            Some(Kept::Past),
            "65..69 of a card of 70"
        );
        let past_source = [heap(0, 0, 0, 16), heap(1, 1018, 24, 3)];
        assert_eq!(
            plan(&past_source, &[vec![0, 1]], 70, &[4096, 1022]).err(),
            Some(Kept::Past),
            "1021 of a source of 1022"
        );
    }

    /// The words written in part are counted: a row from 2 to 9 (two edges) and one on 4 at both ends (none).
    #[test]
    fn the_words_written_in_part_are_counted() {
        let plan = plan(
            &[heap(0, 0, 2, 7), heap(0, 0, 16, 8)],
            &[vec![0, 1]],
            64,
            &[4096],
        )
        .expect("rows");
        assert_eq!(plan.masked, 2);
    }

    /// The shader compiles as the runtime's other shaders of its own do (`crate::compiler::compile_named`, `cs_5_1`),
    /// and its root signature and pipeline are made, on the software adapter.
    #[test]
    fn the_shader_compiles_and_its_pipeline_is_made() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else {
            return;
        };
        assert!(pass(&device).is_some(), "the pass is made");
    }

    /// The value's variant: `staged` stages, `check` checks, `staged-check` both, `1` and others neither.
    #[test]
    fn the_switchs_value_asks_for_staging_and_the_check() {
        let v = |staged, check| Variant {
            staged,
            check,
            queue: false,
        };
        assert_eq!(variant(Some("1")), v(false, false));
        assert_eq!(variant(Some("check")), v(false, true));
        assert_eq!(variant(Some("staged")), v(true, false));
        assert_eq!(variant(Some("staged-check")), v(true, true));
        assert_eq!(variant(None), v(false, false));
        assert_eq!(
            variant(Some("queue")),
            Variant {
                staged: false,
                check: false,
                queue: true
            }
        );
    }

    /// The staging copies one range for each source the kept copies of the fed heap read, two where its copies are
    /// further apart than `STAGE_GAP`, from and to multiples of 16, and the items read the same bytes from the staging
    /// buffer, at the same place mod 16: random sends of up to six sources, the copies left out not staged.
    #[test]
    fn the_staging_copies_each_source_range_once_and_every_row_reads_its_bytes() {
        let mut next = random(0x5eed_0005);
        let widths = [1 << 20, (1 << 20) - 3, 1 << 20, 1 << 20, 1 << 20, 1 << 20];
        let sources: Vec<Vec<u8>> = (0..6)
            .map(|k| {
                (0..widths[k] as usize)
                    .map(|i| ((i * 7 + k * 13) % 251 + 1) as u8)
                    .collect()
            })
            .collect();
        for case in 0..300 {
            let n = 1 + (next() % 30) as usize;
            let items: Vec<Item> = (0..n)
                .map(|i| {
                    let source = (next() % 6) as usize;
                    // Near one another (one range), now and then far (a range of its own).
                    let base = if next().is_multiple_of(5) {
                        600_000
                    } else {
                        1000 * source as u64
                    };
                    let len = 1 + next() % 3000;
                    let offset = (base + next() % 20_000).min(widths[source] - len);
                    heap(source, offset, 4096 * i as u64, len)
                })
                .collect();
            let kept: Vec<usize> = (0..n).filter(|i| i % 7 != 3).collect();
            let runs = vec![kept.clone()];
            let (stage, staged) = stage(&items, &runs, &widths, 1 << 30);
            assert_eq!(stage.bytes % 16, 0, "case {case}");
            let mut buffer = vec![0u8; stage.bytes as usize];
            for c in &stage.copies {
                assert!(c.from % 16 == 0 && c.at % 16 == 0, "case {case}: {c:?}");
                assert!(
                    c.from + c.len <= widths[c.source] && c.at + c.len <= stage.bytes,
                    "case {case}: {c:?}"
                );
                buffer[c.at as usize..(c.at + c.len) as usize].copy_from_slice(
                    &sources[c.source][c.from as usize..(c.from + c.len) as usize],
                );
            }
            for &i in &kept {
                let (was, now) = (items[i], staged[i]);
                assert_eq!(
                    (now.source, now.arena, now.at, now.len),
                    (0, true, was.at, was.len),
                    "case {case}"
                );
                assert_eq!(
                    now.offset % 16,
                    was.offset % 16,
                    "case {case}: the place mod 16 stays"
                );
                assert_eq!(
                    &buffer[now.offset as usize..(now.offset + now.len) as usize],
                    &sources[was.source][was.offset as usize..(was.offset + was.len) as usize],
                    "case {case}: item {i}"
                );
            }
            for i in (0..n).filter(|i| !kept.contains(i)) {
                assert_eq!(
                    (staged[i].source, staged[i].offset),
                    (items[i].source, items[i].offset),
                    "left out"
                );
            }
            // Ranges of one source are further apart than the gap.
            let mut by_source = stage.copies.clone();
            by_source.sort_by_key(|c| (c.source, c.from));
            for w in by_source.windows(2).filter(|w| w[0].source == w[1].source) {
                assert!(
                    w[1].from > w[0].from + w[0].len + STAGE_GAP - 32,
                    "case {case}: {w:?}"
                );
            }
        }
    }

    /// Two copies out of one arena: one staging copy where they are close, two where they are further apart than the
    /// gap.
    #[test]
    fn copies_far_apart_in_an_arena_are_two_staging_copies() {
        let widths = [4 << 20];
        let close = [heap(0, 100, 0, 50), heap(0, 3000, 64, 50)];
        assert_eq!(
            stage(&close, &[vec![0, 1]], &widths, 1 << 30).0,
            Stage {
                copies: vec![StageCopy {
                    source: 0,
                    from: 96,
                    len: 2960,
                    at: 0
                }],
                bytes: 2960
            }
        );
        let far = [heap(0, 100, 0, 50), heap(0, 2 << 20, 64, 50)];
        assert_eq!(
            stage(&far, &[vec![0, 1]], &widths, 1 << 30).0,
            Stage {
                copies: vec![
                    StageCopy {
                        source: 0,
                        from: 96,
                        len: 64,
                        at: 0
                    },
                    StageCopy {
                        source: 0,
                        from: 2 << 20,
                        len: 64,
                        at: 64
                    }
                ],
                bytes: 128
            }
        );
    }

    /// A copy of the fed heap out of an upload buffer of its own is staged up to the most asked, and then read as an
    /// arena piece; a larger one is left as it was (the plan keeps the send as copies); a copy past its source's bytes is
    /// left for the plan to refuse.
    #[test]
    fn an_own_buffer_copy_is_staged_up_to_the_most_and_one_past_its_source_keeps_the_send_as_copies()
     {
        let own = |len| Item {
            arena: false,
            ..heap(1, 0, 4096, len)
        };
        let (stage_small, small) = stage(
            &[heap(0, 8, 0, 40), own(1000)],
            &[vec![0, 1]],
            &[4096, 1000],
            1024,
        );
        assert_eq!(
            (small[1].arena, small[1].source, stage_small.copies.len()),
            (true, 0, 2)
        );
        let (_, large) = stage(
            &[heap(0, 8, 0, 40), own(2000)],
            &[vec![0, 1]],
            &[4096, 2000],
            1024,
        );
        assert_eq!(
            (large[1].arena, large[1].source, large[1].offset),
            (false, 1, 0),
            "left as it was"
        );
        assert_eq!(
            plan(&large, &[vec![0, 1]], 1 << 16, &[1 << 20]).err(),
            Some(Kept::Own)
        );
        let past = [heap(0, 8, 0, 40), heap(1, 990, 64, 20)];
        let (stage_past, staged) = stage(&past, &[vec![0, 1]], &[4096, 1000], 1024);
        assert_eq!(
            stage_past.copies.len(),
            1,
            "nothing staged of the copy past its source"
        );
        assert_eq!(
            plan(&staged, &[vec![0, 1]], 1 << 16, &[stage_past.bytes]).err(),
            Some(Kept::Past)
        );
    }
}
