//! Detiling of streamed block-compressed mips on the card
//! (`LEONIDA_DETILE_GPU=1`, off by default).
//!
//! A streaming thread detiles each mip it receives into upload memory
//! (`crate::texture::detile_into`). For a mip whose addresses are plain bit
//! sums (no pipe or bank XOR) the thread instead copies the mip's tiled
//! bytes whole into upload memory, and a compute pass puts them in rows in
//! a buffer of the card's, from which the copy into the texture reads. The
//! thread's gather over the tiles is what leaves the CPU; its straight copy
//! stays.
//!
//! The shader is ours and small: HLSL text compiled once with the system's
//! compiler (`crate::host::compile`, as `crate::indirect`'s) and made into a
//! pipeline directly. It is not a title shader: nothing here goes through
//! `leonida-shader` or the pipeline cache.
//!
//! Adapted from a GPL-3.0 port (see docs/credits.md): the idea, the per-bit address offsets and the arenas of
//! scratch memory. Written here in this file's words.

use leonida_formats::texture::{Dimension, Layout, Swizzle};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{Interface, s};

use crate::hostmem::Pool;

/// An element of a tiled mip is at its tile's start plus the offsets of the
/// set bits of x and of y (`params[8..16]`, `params[16..24]`): the tile is
/// found from the row and column of tiles. The 24 constants are `Params`'
/// variables in order, each 4 bytes (a test reads the offsets from the
/// compiled shader).
const SHADER: &str = r#"
cbuffer Params : register(b0) {
    uint width, height, row_pitch, element_bytes;
    uint tile_w_log2, tile_h_log2, tiles_per_row, tile_bytes;
    uint x0, x1, x2, x3, x4, x5, x6, x7;
    uint y0, y1, y2, y3, y4, y5, y6, y7;
};
ByteAddressBuffer tiled : register(t0);
RWByteAddressBuffer rows : register(u0);
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint x = id.x;
    uint y = id.y;
    if (x >= width || y >= height) return;
    uint at = ((y >> tile_h_log2) * tiles_per_row + (x >> tile_w_log2)) * tile_bytes;
    // (Scalars, not arrays: an array of a constant buffer takes 16 bytes an
    // element, and the root constants are written 4 bytes each.)
    uint xbit[8] = { x0, x1, x2, x3, x4, x5, x6, x7 };
    uint ybit[8] = { y0, y1, y2, y3, y4, y5, y6, y7 };
    [unroll] for (uint b = 0; b < 8; b++) {
        if ((x >> b) & 1) at |= xbit[b];
        if ((y >> b) & 1) at |= ybit[b];
    }
    uint to = y * row_pitch + x * element_bytes;
    if (element_bytes == 8) rows.Store2(to, tiled.Load2(at));
    else rows.Store4(to, tiled.Load4(at));
}
"#;

/// 32-bit root constants the shader reads.
const CONSTANTS: usize = 24;

struct Passes {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

static PASS: OnceLock<Option<Passes>> = OnceLock::new();

/// Whether the detiling on the card is on (`LEONIDA_DETILE_GPU`), read once.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_DETILE_GPU");
        if on {
            tracing::info!("streamed mips: block-compressed mips are detiled on the card (LEONIDA_DETILE_GPU)");
        }
        on
    })
}

fn pass() -> Option<&'static Passes> {
    PASS.get_or_init(|| {
        let made = make_pass();
        if let Err(e) = &made {
            tracing::warn!(error = %e, "detiling on the card unavailable: mips stay on the CPU");
        }
        made.ok()
    })
    .as_ref()
}

fn make_pass() -> windows::core::Result<Passes> {
    let host = crate::host::host().ok_or_else(windows::core::Error::empty)?;
    let params = [
        crate::host::root_param_constants(0, CONSTANTS as u32),
        crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
        crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
    ];
    let root = crate::host::root_signature_from_params(&host.device, &params)?;
    let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1"))?;
    // SAFETY: the description and the compiled bytes live through the call.
    let pipeline = unsafe {
        host.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        })?
    };
    Ok(Passes { root, pipeline })
}

/// Whether mip `mip` of `layout` is one the shader reads: a 2D block
/// compressed texture of 8 or 16 byte elements, one sample, in a tiled mode
/// without XOR, the mip not in the tail, and big enough (64 KiB of texels
/// and of tiled memory) for the pass to be worth its barriers.
pub(crate) fn supports(layout: &Layout, mip: u32) -> bool {
    let d = &layout.desc;
    let Some(m) = layout.mips.get(mip as usize) else { return false };
    let least = 64 * 1024;
    d.dimension == Dimension::Tex2d
        && d.depth == 1
        && !layout.thick
        && d.samples == 1
        && d.block == 4
        && matches!(d.element_bytes, 8 | 16)
        && d.swizzle != Swizzle::LINEAR
        && !d.swizzle.xor()
        && layout.addressable()
        && m.tail.is_none()
        && layout.block[0] <= 256
        && layout.block[1] <= 256
        && u64::from(m.width) * u64::from(m.height) * u64::from(d.element_bytes) >= least
        && u64::from(m.pitch) * u64::from(m.rows) * u64::from(d.element_bytes) >= least
}

/// The shader's constants for mip `mip` written with rows `row_pitch` bytes
/// apart. `None` where an axis of the layout is not a sum of its bits'
/// offsets (checked on every column and row of a tile), so the shader would
/// place texels wrongly.
fn parameters(layout: &Layout, mip: u32, row_pitch: u32) -> Option<[u32; CONSTANTS]> {
    if !supports(layout, mip) {
        return None;
    }
    let m = &layout.mips[mip as usize];
    let base = layout.offset(mip, 0, 0, 0).ok()?;
    let mut p = [0u32; CONSTANTS];
    p[..8].copy_from_slice(&[
        m.width,
        m.height,
        row_pitch,
        layout.desc.element_bytes,
        layout.block[0].trailing_zeros(),
        layout.block[1].trailing_zeros(),
        m.pitch / layout.block[0],
        u32::try_from(layout.alignment).ok()?,
    ]);
    let (across, down) = (m.width.min(layout.block[0]), m.height.min(layout.block[1]));
    for bit in 0..8 {
        let v = 1u32 << bit;
        if v < across {
            p[8 + bit] = u32::try_from(layout.offset(mip, v, 0, 0).ok()? - base).ok()?;
        }
        if v < down {
            p[16 + bit] = u32::try_from(layout.offset(mip, 0, v, 0).ok()? - base).ok()?;
        }
    }
    // An address inside a tile stays inside it.
    let inside = p[8..24].iter().fold(0u32, |all, &o| all | o);
    if u64::from(inside) >= layout.alignment {
        return None;
    }
    for x in 0..across {
        if u64::from(sum_of_bits(&p[8..16], x)) != layout.offset(mip, x, 0, 0).ok()? - base {
            return None;
        }
    }
    for y in 0..down {
        if u64::from(sum_of_bits(&p[16..24], y)) != layout.offset(mip, 0, y, 0).ok()? - base {
            return None;
        }
    }
    Some(p)
}

/// The offsets of the set bits of `v`, together.
fn sum_of_bits(offsets: &[u32], v: u32) -> u32 {
    (0..8).filter(|b| v >> b & 1 != 0).fold(0, |at, b| at | offsets[b])
}

/// What the shader does for texel (`x`, `y`): where its element lies in the
/// mip's tiled bytes. The model of the shader the tests hold to the layout.
#[cfg(test)]
fn address(p: &[u32; CONSTANTS], x: u32, y: u32) -> u64 {
    let tile = u64::from(y >> p[5]) * u64::from(p[6]) + u64::from(x >> p[4]);
    tile * u64::from(p[7]) + u64::from(sum_of_bits(&p[8..16], x) | sum_of_bits(&p[16..24], y))
}

// The scratch memory the passes write, in arenas.
//
// An arena is one buffer of the card's. Passes of one frame are packed one
// after the other in it; it is handed out again from its start only once
// every list that holds it has finished (nothing but the arenas' own list
// holds it: `Arc::strong_count == 1`). A burst of big mips does not make a
// buffer each: the arenas are few, and where none has room the mip is
// detiled on the CPU, which already has its bytes.

/// An arena's size: a 4096 x 4096 BC7 mip fits.
const ARENA_BYTES: u64 = 16 << 20;
/// Milliseconds an arena sits unused before [`trim_idle`] gives it back (all
/// but the one kept warm, or all of them while the card is over its budget).
const IDLE_MS: u64 = 10_000;

pub(crate) struct Arena<T> {
    buffer: T,
    used: AtomicU64,
    /// The frame of its last reservation.
    frame: AtomicU64,
    /// Since when (ms, from 1) it is held by nothing, or 0.
    idle_since: AtomicU64,
}

struct Arenas<T> {
    list: Vec<Arc<Arena<T>>>,
    /// A thread is making an arena (outside the lock).
    making: bool,
}

static ARENAS: Mutex<Arenas<ID3D12Resource>> = Mutex::new(Arenas { list: Vec::new(), making: false });

/// How many arenas there may be: 3, 2 on a card with a tight budget, one
/// under pressure on the card's memory.
fn arena_limit(tight: bool, over_target: bool, over_budget: bool) -> usize {
    match (over_budget, over_target, tight) {
        (true, _, _) | (_, true, true) => 1,
        (_, true, false) => 2,
        (_, _, true) => 2,
        _ => 3,
    }
}

fn current_limit() -> usize {
    let f = crate::cardmem::figures();
    arena_limit(
        crate::cardmem::tight_budget(),
        f.is_some_and(|f| f.budget != 0 && f.used > f.target()),
        f.is_some_and(|f| f.over_budget()),
    )
}

/// `bytes` (to 512) of an arena: its buffer, the offset in it, and the
/// arena, which holds the space while it is kept. `None` for a request over
/// an arena or where none has room.
fn reserve<T: Clone>(
    arenas: &Mutex<Arenas<T>>,
    bytes: u64,
    frame: u64,
    limit: usize,
    make: impl FnOnce(u64) -> Option<T>,
) -> Option<(T, u64, Arc<Arena<T>>)> {
    let len = bytes.checked_next_multiple_of(512)?;
    if len == 0 || len > ARENA_BYTES {
        return None;
    }
    let take = |a: &Arc<Arena<T>>, at: u64| {
        a.used.store(at + len, Relaxed);
        a.frame.store(frame, Relaxed);
        a.idle_since.store(0, Relaxed);
        Some((a.buffer.clone(), at, a.clone()))
    };
    let mut lock = arenas.lock().unwrap_or_else(|e| e.into_inner());
    // One of this frame's, held: its mips share one hold.
    for a in &lock.list {
        let at = a.used.load(Relaxed);
        if Arc::strong_count(a) > 1 && a.frame.load(Relaxed) == frame && at + len <= ARENA_BYTES {
            return take(a, at);
        }
    }
    // One held by nothing, from its start.
    for a in &lock.list {
        if Arc::strong_count(a) == 1 {
            return take(a, 0);
        }
    }
    // A new one, made outside the lock.
    if !lock.making && lock.list.len() < limit {
        lock.making = true;
        drop(lock);
        let made = make(ARENA_BYTES);
        let mut lock = arenas.lock().unwrap_or_else(|e| e.into_inner());
        lock.making = false;
        let arena = Arc::new(Arena {
            buffer: made?,
            used: AtomicU64::new(0),
            frame: AtomicU64::new(frame),
            idle_since: AtomicU64::new(0),
        });
        lock.list.push(arena.clone());
        return take(&arena, 0);
    }
    // At the limit: an arena of an earlier frame that is under half full
    // (a fuller one is let to drain, not kept held by small mips).
    for a in &lock.list {
        let at = a.used.load(Relaxed);
        if at < ARENA_BYTES / 2 && at + len <= ARENA_BYTES {
            return take(a, at);
        }
    }
    None
}

/// Gives back the arenas held by nothing: all of them with `keep` 0; else
/// any beyond `limit`, and those held by nothing for [`IDLE_MS`] beyond the
/// first `keep` held by nothing (those stay warm, however long idle). The
/// arenas given back, to be dropped outside the lock.
fn trim<T>(arenas: &Mutex<Arenas<T>>, now: u64, limit: usize, keep: usize) -> Vec<Arc<Arena<T>>> {
    let mut gone = Vec::new();
    let mut lock = arenas.lock().unwrap_or_else(|e| e.into_inner());
    let (mut kept, mut left) = (0, lock.list.len());
    let stamp = now.max(1);
    lock.list.retain(|a| {
        if Arc::strong_count(a) > 1 {
            a.idle_since.store(0, Relaxed);
            return true;
        }
        let since = a.idle_since.load(Relaxed);
        if since == 0 {
            a.idle_since.store(stamp, Relaxed);
        }
        let expired = since != 0 && stamp.saturating_sub(since) >= IDLE_MS;
        if keep == 0 || left > limit || (kept >= keep && expired) {
            left -= 1;
            gone.push(a.clone());
            return false;
        }
        kept += 1;
        true
    });
    gone
}

/// Once a submission of mips and once a second (`crate::hostmem::second`):
/// gives back what sat unused.
pub(crate) fn trim_idle() {
    if !enabled() {
        return;
    }
    let over = crate::cardmem::figures().is_some_and(|f| f.over_budget());
    drop(trim(&ARENAS, crate::host::now_ms(), current_limit(), usize::from(!over)));
}

fn make_arena(size: u64) -> Option<ID3D12Resource> {
    let host = crate::host::host()?;
    crate::heaps::buffer(
        &host.device,
        crate::heaps::Kind::Card,
        Pool::Streamed,
        size,
        D3D12_RESOURCE_STATE_COMMON,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    )
    .or_else(|| host.uav_buffer(Pool::Streamed, size))
}

/// A mip to be detiled by the pass in a list: its tiled bytes in upload
/// memory, the rows' place in an arena, the shader's constants. It must
/// outlive the submission of the list ([`Prepared::hold`]).
pub(crate) struct Prepared {
    raw: ID3D12Resource,
    raw_at: u64,
    rows: ID3D12Resource,
    /// The texture copy's source: the arena's buffer, the rows' offset.
    pub(crate) footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    arena: Arc<Arena<ID3D12Resource>>,
    params: [u32; CONSTANTS],
}

// SAFETY: D3D12 resources are free-threaded; the bytes were copied before
// the mip was queued.
unsafe impl Send for Prepared {}

impl Prepared {
    /// What keeps the arena from being handed out again, to be retired with
    /// the submission (`crate::host::retire_release`).
    pub(crate) fn hold(&self) -> Arc<Arena<ID3D12Resource>> {
        self.arena.clone()
    }

    /// The upload buffer of the tiled bytes, to be retired as upload buffers are.
    pub(crate) fn source_buffer(&self) -> &ID3D12Resource {
        &self.raw
    }

    /// The arena's buffer (the copy's source).
    pub(crate) fn rows_buffer(&self) -> &ID3D12Resource {
        &self.rows
    }
}

/// Makes the mip ready for the pass, or `None` (the CPU detiles it): the
/// switch is off, the layout is not [`supports`]ed, the pass could not be
/// made, no arena has room, or there is no upload memory. `source` is the
/// mip's tiled bytes (its whole tiles), `footprint` where its rows go in
/// the copy (offset 0, rows `footprint.Footprint.RowPitch` apart), `bytes`
/// the footprint's size.
pub(crate) fn prepare(
    layout: &Layout,
    mip: u32,
    source: &[u8],
    mut footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    bytes: u64,
) -> Option<Prepared> {
    if !enabled() || !supports(layout, mip) {
        return None;
    }
    let started = stats::clock();
    let made = prepare_in(layout, mip, source, &mut footprint, bytes);
    match &made {
        Some(_) => stats::gpu(bytes, started),
        None => stats::declined(),
    }
    made
}

fn prepare_in(
    layout: &Layout,
    mip: u32,
    source: &[u8],
    footprint: &mut D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    bytes: u64,
) -> Option<Prepared> {
    let m = &layout.mips[mip as usize];
    // The shader reads whole tiles and writes within the footprint.
    let tiles = u64::from(m.pitch / layout.block[0]) * u64::from(m.rows / layout.block[1]);
    let row = u64::from(m.width) * u64::from(layout.desc.element_bytes);
    let pitch = u64::from(footprint.Footprint.RowPitch);
    let last = u64::from(m.height - 1) * pitch;
    if (source.len() as u64) < tiles * layout.alignment
        || source.len() > u32::MAX as usize
        || m.height > 65_535
        || row > pitch
        || last + row > bytes
        || pitch > u64::from(u32::MAX)
    {
        return None;
    }
    let params = parameters(layout, mip, footprint.Footprint.RowPitch)?;
    pass()?;
    let (rows, at, arena) = reserve(&ARENAS, bytes, crate::frame::current(), current_limit(), make_arena)?;
    // The root view needs 4 bytes (16 for the element's reads); the memory
    // is asked for with room to start on 16.
    let (raw, raw_at, data) = crate::texevents::upload_memory(source.len() as u64 + 16, true)?;
    let skip = raw_at.wrapping_neg() & 15;
    // SAFETY: the upload memory holds `source.len() + 16` bytes at `data`,
    // `skip` below 16.
    unsafe { std::ptr::copy_nonoverlapping(source.as_ptr(), data.add(skip as usize), source.len()) };
    footprint.Offset = at;
    Some(Prepared { raw, raw_at: raw_at + skip, rows, footprint: *footprint, arena, params })
}

/// Records, ahead of a wave's texture copies, the passes of `ops`: each
/// arena from the common state to unordered access, every dispatch, each
/// arena on to the copy source state. [`finish`] returns them to common.
///
/// # Safety
///
/// `list` is open; every `Prepared` is held ([`Prepared::hold`]) and its
/// buffers retired until the list has run.
pub(crate) unsafe fn dispatch(list: &ID3D12GraphicsCommandList, ops: &[&Prepared]) {
    let Some(pass) = PASS.get().and_then(Option::as_ref) else { return };
    if ops.is_empty() {
        return;
    }
    move_arenas(list, ops, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    // SAFETY: the caller's open list; the pass was made by `prepare`.
    unsafe {
        list.SetComputeRootSignature(&pass.root);
        list.SetPipelineState(&pass.pipeline);
        for p in ops {
            list.SetComputeRoot32BitConstants(0, CONSTANTS as u32, p.params.as_ptr().cast(), 0);
            list.SetComputeRootShaderResourceView(1, p.raw.GetGPUVirtualAddress() + p.raw_at);
            list.SetComputeRootUnorderedAccessView(2, p.rows.GetGPUVirtualAddress() + p.footprint.Offset);
            list.Dispatch(p.params[0].div_ceil(64), p.params[1], 1);
        }
    }
    move_arenas(list, ops, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
}

/// Records, after the copies [`dispatch`] made ready, the arenas back to common.
///
/// # Safety
///
/// As [`dispatch`].
pub(crate) unsafe fn finish(list: &ID3D12GraphicsCommandList, ops: &[&Prepared]) {
    if !ops.is_empty() {
        move_arenas(list, ops, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
    }
}

/// One barrier for each distinct arena of `ops`.
fn move_arenas(
    list: &ID3D12GraphicsCommandList,
    ops: &[&Prepared],
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut seen: Vec<usize> = Vec::with_capacity(ops.len().min(8));
    let mut barriers = Vec::with_capacity(ops.len().min(8));
    for p in ops {
        let key = p.rows.as_raw() as usize;
        if !seen.contains(&key) {
            seen.push(key);
            barriers.push(crate::host::transition(&p.rows, before, after));
        }
    }
    // SAFETY: an open list (the caller's) and resources it holds.
    unsafe { list.ResourceBarrier(&barriers) };
}

/// The counters of `LEONIDA_PHASE_STATS=1`: one line every five seconds.
pub(crate) mod stats {
    use super::*;
    use std::time::Instant;

    /// Mips on the card, their rows' bytes, microseconds the thread took to
    /// copy their tiled bytes; mips of a kind the pass takes that the CPU
    /// detiled; bytes and microseconds of the CPU's detiling (all of it).
    static COUNT: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
    const MIPS: usize = 0;
    const BYTES: usize = 1;
    const COPY_US: usize = 2;
    const DECLINED: usize = 3;
    const CPU_BYTES: usize = 4;
    const CPU_US: usize = 5;
    static SAID: AtomicU64 = AtomicU64::new(0);
    const EVERY_MS: u64 = 5_000;

    /// A clock for a count, when the counters run.
    pub(crate) fn clock() -> Option<Instant> {
        crate::phasestats::on().then(Instant::now)
    }

    pub(super) fn gpu(bytes: u64, started: Option<Instant>) {
        COUNT[MIPS].fetch_add(1, Relaxed);
        COUNT[BYTES].fetch_add(bytes, Relaxed);
        if let Some(t) = started {
            COUNT[COPY_US].fetch_add(t.elapsed().as_micros() as u64, Relaxed);
            say();
        }
    }

    pub(super) fn declined() {
        COUNT[DECLINED].fetch_add(1, Relaxed);
    }

    /// A CPU detiling of `bytes`, while the switch is on.
    pub(crate) fn cpu(bytes: u64, started: Option<Instant>) {
        if let (true, Some(t)) = (enabled(), started) {
            COUNT[CPU_BYTES].fetch_add(bytes, Relaxed);
            COUNT[CPU_US].fetch_add(t.elapsed().as_micros() as u64, Relaxed);
            say();
        }
    }

    /// The CPU time the card's mips did not take: what the CPU would have
    /// taken for their bytes at the rate it was seen to detile, less the
    /// copy the thread made. `None` before the CPU was seen to detile.
    pub(crate) fn avoided_us(bytes: u64, copy_us: u64, cpu_bytes: u64, cpu_us: u64) -> Option<i64> {
        (cpu_bytes > 0).then(|| (u128::from(bytes) * u128::from(cpu_us) / u128::from(cpu_bytes)) as i64 - copy_us as i64)
    }

    fn say() {
        let now = crate::host::now_ms();
        let last = SAID.load(Relaxed);
        if now.saturating_sub(last) < EVERY_MS || SAID.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
            return;
        }
        let c: Vec<u64> = COUNT.iter().map(|c| c.load(Relaxed)).collect();
        let avoided = avoided_us(c[BYTES], c[COPY_US], c[CPU_BYTES], c[CPU_US]);
        tracing::info!(
            "mips detiled on the card (LEONIDA_PHASE_STATS): {} mips, {:.1} MB; {} of a kind it takes left to the CPU; \
             {:.1} ms copying their tiled bytes; the CPU detiled {:.1} MB in {:.1} ms otherwise; CPU time not taken {}",
            c[MIPS],
            c[BYTES] as f64 / 1e6,
            c[DECLINED],
            c[COPY_US] as f64 / 1e3,
            c[CPU_BYTES] as f64 / 1e6,
            c[CPU_US] as f64 / 1e3,
            avoided.map_or("unknown (no CPU detile seen yet)".to_string(), |us| format!("~{:.1} ms", us as f64 / 1e3)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_formats::texture::Desc;

    fn layout(width: u32, height: u32, element_bytes: u32, swizzle: Swizzle, mips: u32) -> Layout {
        Layout::new(&Desc {
            dimension: Dimension::Tex2d,
            width,
            height,
            depth: 1,
            mips,
            element_bytes,
            block: 4,
            samples: 1,
            swizzle,
        })
        .expect("layout")
    }

    /// Bytes that tell their place: a byte's value is a function of its address.
    fn tiled(layout: &Layout) -> Vec<u8> {
        (0..layout.size).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
    }

    #[test]
    fn the_shader_model_puts_every_texel_where_the_layout_detiles_it_from() {
        let modes = [Swizzle::SW_4KB_S, Swizzle::SW_4KB_D, Swizzle::SW_64KB_S, Swizzle::SW_64KB_D];
        let mut checked = 0;
        for swizzle in modes {
            for (w, h, bpe) in [(1024, 1024, 8), (1024, 512, 16), (2048, 1024, 8), (4000, 2200, 16), (516, 1032, 8)] {
                let layout = layout(w, h, bpe, swizzle, 6);
                let data = tiled(&layout);
                for mip in 0..layout.desc.mips {
                    let m = &layout.mips[mip as usize];
                    let pitch = (m.width * bpe).next_multiple_of(256);
                    let Some(p) = parameters(&layout, mip, pitch) else { continue };
                    let mut want = vec![0u8; (pitch * m.height) as usize];
                    let depth_pitch = want.len();
                    layout.detile(&data, mip, 0, &mut want, pitch as usize, depth_pitch).expect("detile");
                    let base = layout.offset(mip, 0, 0, 0).unwrap();
                    for y in 0..m.height {
                        for x in 0..m.width {
                            let from = (base + address(&p, x, y)) as usize;
                            let to = (y * pitch + x * bpe) as usize;
                            assert_eq!(
                                data[from..from + bpe as usize],
                                want[to..to + bpe as usize],
                                "{swizzle:?} {w}x{h} x{bpe} mip {mip} texel {x},{y}"
                            );
                        }
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked >= 20, "only {checked} mips were the pass's");
    }

    #[test]
    fn the_shader_reads_within_the_whole_tiles_of_the_mip() {
        for swizzle in [Swizzle::SW_4KB_S, Swizzle::SW_64KB_D] {
            let layout = layout(2600, 1300, 16, swizzle, 5);
            for mip in 0..layout.desc.mips {
                let m = &layout.mips[mip as usize];
                let Some(p) = parameters(&layout, mip, (m.width * 16).next_multiple_of(256)) else { continue };
                let tiles = u64::from(m.pitch / layout.block[0]) * u64::from(m.rows / layout.block[1]);
                let last = address(&p, m.width - 1, m.height - 1).max(address(&p, m.width - 1, 0)).max(address(&p, 0, m.height - 1));
                assert!(last + 16 <= tiles * layout.alignment);
            }
        }
    }

    #[test]
    fn what_the_pass_does_not_take_stays_with_the_cpu() {
        // XOR modes, linear, uncompressed, volumes, small mips, the tail.
        assert!(!supports(&layout(1024, 1024, 8, Swizzle::SW_64KB_S_X, 1), 0));
        assert!(!supports(&layout(1024, 1024, 8, Swizzle::SW_64KB_S_T, 1), 0));
        assert!(!supports(&layout(1024, 1024, 8, Swizzle::LINEAR, 1), 0));
        let mut small = layout(1024, 1024, 8, Swizzle::SW_64KB_S, 8);
        assert!(supports(&small, 0));
        assert!(!supports(&small, 7), "a mip under 64 KiB");
        assert!(!supports(&small, 8), "a mip there is none of");
        small.desc.block = 1;
        assert!(!supports(&small, 0), "uncompressed");
        small.desc.block = 4;
        small.desc.element_bytes = 4;
        assert!(!supports(&small, 0), "an element of 4 bytes");
        let mut sampled = layout(1024, 1024, 8, Swizzle::SW_64KB_S, 1);
        sampled.desc.samples = 2;
        assert!(!supports(&sampled, 0));
        let mut array = layout(1024, 1024, 8, Swizzle::SW_64KB_S, 1);
        array.desc.dimension = Dimension::Tex3d;
        assert!(!supports(&array, 0));
    }

    #[test]
    fn the_shader_compiles_with_the_system_compiler() {
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1")).expect("the detile shader compiles");
        assert!(code.len() > 100);
    }

    #[test]
    fn the_constants_of_the_shader_are_24_dwords_one_after_the_other() {
        use windows::Win32::Graphics::Direct3D::Fxc::D3DReflect;
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1")).expect("compiles");
        let mut raw = std::ptr::null_mut();
        // SAFETY: the compiled bytes live through the call; the pointer is
        // the interface asked for, owned by `reflection` from here.
        let reflection: ID3D12ShaderReflection = unsafe {
            D3DReflect(code.as_ptr().cast(), code.len(), &ID3D12ShaderReflection::IID, &mut raw).expect("reflects");
            ID3D12ShaderReflection::from_raw(raw)
        };
        // SAFETY: plain queries on the reflection.
        unsafe {
            let buffer = reflection.GetConstantBufferByIndex(0).expect("a constant buffer");
            let mut desc = D3D12_SHADER_BUFFER_DESC::default();
            buffer.GetDesc(&mut desc).expect("the constant buffer");
            assert_eq!(desc.Variables as usize, CONSTANTS);
            assert_eq!(desc.Size as usize, 4 * CONSTANTS);
            let names = ["width", "height", "row_pitch", "element_bytes", "tile_w_log2", "tile_h_log2", "tiles_per_row", "tile_bytes"]
                .map(String::from)
                .into_iter()
                .chain((0..8).map(|i| format!("x{i}")))
                .chain((0..8).map(|i| format!("y{i}")));
            for (i, name) in names.enumerate() {
                let mut v = D3D12_SHADER_VARIABLE_DESC::default();
                buffer.GetVariableByIndex(i as u32).expect("a variable").GetDesc(&mut v).expect("a variable");
                assert_eq!(v.Name.to_string().unwrap(), name);
                assert_eq!(v.StartOffset as usize, 4 * i, "{name}");
                assert_eq!(v.Size, 4, "{name}");
            }
        }
    }

    #[test]
    fn bits_that_are_not_a_sum_are_refused() {
        assert_eq!(sum_of_bits(&[1, 2, 4, 8, 16, 32, 64, 128], 0b1011), 0b1011);
        assert_eq!(sum_of_bits(&[16, 1, 0, 0, 0, 0, 0, 0], 0b11), 17);
        assert_eq!(sum_of_bits(&[16, 1, 0, 0, 0, 0, 0, 0], 0), 0);
    }

    #[test]
    fn the_arena_limit_falls_with_the_cards_pressure() {
        assert_eq!(arena_limit(false, false, false), 3);
        assert_eq!(arena_limit(true, false, false), 2);
        assert_eq!(arena_limit(false, true, false), 2);
        assert_eq!(arena_limit(true, true, false), 1);
        assert_eq!(arena_limit(false, false, true), 1);
    }

    fn arenas() -> Mutex<Arenas<u64>> {
        Mutex::new(Arenas { list: Vec::new(), making: false })
    }

    #[test]
    fn arenas_pack_a_frame_and_are_handed_out_again_only_when_nothing_holds_them() {
        let pool = arenas();
        let made = |size| Some(size);
        let a = reserve(&pool, 1, 1, 2, made).unwrap();
        assert_eq!(a.1, 0);
        // The same frame packs after it, to 512.
        let b = reserve(&pool, ARENA_BYTES - 512, 1, 2, |_| panic!("room in the arena")).unwrap();
        assert_eq!(b.1, 512);
        assert!(Arc::ptr_eq(&a.2, &b.2));
        // Full: another frame's request makes the second arena, the limit.
        let c = reserve(&pool, ARENA_BYTES, 2, 2, made).unwrap();
        assert!(!Arc::ptr_eq(&a.2, &c.2));
        // Both held and past half: no room, no third.
        assert!(reserve(&pool, 512, 3, 2, |_| panic!("at the limit")).is_none());
        // Nothing holds the first: it starts again at 0.
        drop((a, b));
        let again = reserve(&pool, 1024, 3, 2, |_| panic!("an arena is free")).unwrap();
        assert_eq!(again.1, 0);
        // A request over an arena, or none.
        assert!(reserve(&pool, ARENA_BYTES + 1, 3, 3, made).is_none());
        assert!(reserve(&pool, 0, 3, 3, made).is_none());
        assert!(reserve(&pool, u64::MAX, 3, 3, made).is_none());
        drop(c);
    }

    #[test]
    fn an_older_frames_arena_past_half_is_not_held_again_by_small_mips() {
        let pool = arenas();
        let made = |size| Some(size);
        let first = reserve(&pool, 12 << 20, 1, 2, made).unwrap();
        let second = reserve(&pool, 256 << 10, 2, 2, made).unwrap();
        assert!(!Arc::ptr_eq(&first.2, &second.2));
        // Frame 3 at the limit shares the arena under half, not the full one.
        let third = reserve(&pool, 512 << 10, 3, 2, |_| panic!("at the limit")).unwrap();
        assert!(Arc::ptr_eq(&second.2, &third.2));
        assert_eq!(third.1, 256 << 10);
    }

    #[test]
    fn idle_arenas_are_given_back_after_their_time_and_beyond_the_limit() {
        let pool = arenas();
        let made = |size| Some(size);
        let a = reserve(&pool, 512, 1, 3, made).unwrap();
        let b = reserve(&pool, ARENA_BYTES, 2, 3, made).unwrap();
        // Held ones stay.
        assert!(trim(&pool, 1_000, 3, 1).is_empty());
        drop((a, b));
        // First look stamps them; the time has not run.
        assert!(trim(&pool, 2_000, 3, 1).is_empty());
        assert!(trim(&pool, 2_000 + IDLE_MS - 1, 3, 1).is_empty());
        // After it, one is kept warm and the other given back.
        assert_eq!(trim(&pool, 2_000 + IDLE_MS, 3, 1).len(), 1);
        assert_eq!(pool.lock().unwrap().list.len(), 1);
        // Over the limit goes at once; none kept goes at once.
        assert_eq!(trim(&pool, 2_000 + IDLE_MS, 0, 1).len(), 1);
        let again = reserve(&pool, 512, 9, 3, made).unwrap();
        drop(again);
        assert_eq!(trim(&pool, 1, 3, 0).len(), 1);
    }

    #[test]
    fn the_cpu_time_not_taken_is_the_cpus_rate_on_the_mips_bytes_less_the_copy() {
        // The CPU detiled 10 MB in 5000 us: 500 us a MB; 4 MB would take 2000, the copy took 300.
        assert_eq!(stats::avoided_us(4_000_000, 300, 10_000_000, 5_000), Some(1_700));
        assert_eq!(stats::avoided_us(4_000_000, 300, 0, 0), None);
        assert_eq!(stats::avoided_us(1_000_000, 900, 1_000_000, 100), Some(-800));
    }
}
