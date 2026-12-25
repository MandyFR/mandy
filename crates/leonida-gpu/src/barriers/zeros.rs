//! What the console's discard leaves of a texture, given to the host copies
//! that share the alias pool's memory (`LEONIDA_DISCARD_ZERO`, off by default).
//!
//! A texture the title takes out of the undefined layout with the discard
//! flag, straight into a layout its shaders read or read and write, is given
//! zeros: by a clear where it is a render target, by a copy of zeros
//! otherwise. Only textures in the pool's heap (`crate::poolheap`) are; a card
//! with a copy of its own for each member records what it did before.
//!
//! With `LEONIDA_DISCARD_ZERO=need` only the kinds the title reads before it
//! writes them are, and those not known, whatever layout they are discarded into
//! ([`kinds`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::*;
use crate::perf_flags::DiscardZero;

mod kinds;
pub(crate) use kinds::pictures;

#[cfg(test)]
const BARRIER_FLAG_DISCARD: u32 = 1;
const LAYOUT_DIRECT_UNORDERED_ACCESS: u32 = 20;
const LAYOUT_COMPUTE_UNORDERED_ACCESS: u32 = 26;
const LAYOUT_COMPUTE_COPY_DEST: u32 = 29;

/// The entries of a call that take a pooled texture into use and give it
/// zeros: places in the call's textures.
#[derive(Default)]
pub(super) struct Picks {
    cleared: Vec<usize>,
    /// What each of `cleared` is cleared to: the title's clear value for the
    /// texture, zero without one.
    colours: Vec<[f32; 4]>,
    copied: Vec<usize>,
    /// Of `copied`, those filled with [`LOUD`] instead (`LEONIDA_DISCARD_ZERO=look`).
    loud: Vec<usize>,
}

/// What a texture that is taken to need no zeros is filled with to see whether
/// that is so: loud and finite in every format, in floats and as the bits a copy
/// writes (65504 in 16-bit floats, bright in the others).
const LOUD: f32 = 4096.0;
const LOUD_BITS: u32 = 0x7bff_7bff;

impl Picks {
    pub(super) fn clear(&mut self) {
        self.cleared.clear();
        self.colours.clear();
        self.copied.clear();
        self.loud.clear();
    }

    pub(super) fn is_empty(&self) -> bool {
        self.cleared.is_empty() && self.copied.is_empty()
    }

    /// The title's entry `(layout, flags)`, the `at`th texture entry of its
    /// call, on `copy`: whether it gives the texture zeros.
    pub(super) fn entry(&mut self, at: usize, layout: [u32; 2], flags: u32, copy: &crate::resource::HostTexture) -> bool {
        let mode = crate::perf_flags::discard_zero();
        if layout[0] != LAYOUT_UNDEFINED || mode == DiscardZero::Off || !copy.pooled() {
            return false;
        }
        // SAFETY: a plain query on a live resource.
        let desc = unsafe { copy.texture.GetDesc() };
        let Some(taken) = taken(layout, flags, desc.Flags, desc.Format.0 as u32, desc.SampleDesc.Count) else {
            return false;
        };
        let (taken, loud) = by_kind(mode, taken, given(desc.Flags, desc.Format.0 as u32, desc.SampleDesc.Count), || {
            kinds::needs(kinds::Kind::of(&desc, layout[1])).is_some()
        });
        note_taken(taken);
        match taken {
            Taken::Cleared => {
                self.cleared.push(at);
                self.colours.push(if loud { [LOUD; 4] } else { copy.clear_colour().unwrap_or_default() });
            }
            Taken::Copied => {
                self.copied.push(at);
                self.loud.extend(loud.then_some(at));
            }
            _ => return false,
        }
        true
    }
}

/// What becomes of a texture that `taken` says of its layout, and whether it is
/// filled with [`LOUD`] and not zeros. By its kind but at [`DiscardZero::All`],
/// whatever writes it in the layout it goes to: `given`, how it can be given
/// zeros, where it `needs` them. One taken with no discard is left as it is.
fn by_kind(mode: DiscardZero, taken: Taken, given: Option<Taken>, needs: impl FnOnce() -> bool) -> (Taken, bool) {
    if mode == DiscardZero::All || taken == Taken::Kept {
        return (taken, false);
    }
    match given {
        Some(given) if needs() => (given, false),
        Some(given) if mode == DiscardZero::Look => (given, true),
        Some(_) => (Taken::Written, false),
        None => (taken, false),
    }
}

/// How a texture of resource flags `made`, `format` and `samples` can be given
/// zeros: [`Taken::Cleared`], [`Taken::Copied`] or not at all.
fn given(made: D3D12_RESOURCE_FLAGS, format: u32, samples: u32) -> Option<Taken> {
    let taken = taken([LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS], 1, made, format, samples)?;
    matches!(taken, Taken::Cleared | Taken::Copied).then_some(taken)
}

/// What becomes of an alias-pool texture (pooled or committed) at a title
/// entry that takes it into use out of the undefined layout ([`taken`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Taken {
    /// Given zeros, by a clear of it as a render target.
    Cleared,
    /// Given zeros, by a copy: one that shaders write and that is no render
    /// target.
    Copied,
    // Left as it is, holding what shares its memory, and counted
    // ([`note_taken`]).
    /// Discarded into a layout only draws, clears, copies or resolves
    /// write it in.
    Written,
    /// With no discard flag.
    Kept,
    /// Of several samples.
    Samples,
    /// A depth texture, a render target of a typeless format (no view of it
    /// clears it, and D3D12 takes only a copy of a whole subresource as a
    /// target's initialisation, not [`copy_zeros`]' parts), or one that
    /// neither draws nor shaders write.
    Other,
}

/// What becomes of a pooled texture of resource flags `made`, `format` and
/// `samples` at a title entry of `layout` (before and after) and `flags`;
/// `None` where the entry does not take it into use.
///
/// The title discards textures straight into a layout its shaders read,
/// or read and write, and then reads texels it has not written (the Series
/// S profile's focus view samples two 1920x1080 targets so every frame; its
/// water reads a target a compute shader wrote part of): the console's
/// discard of a compressed target leaves its metadata saying cleared, and
/// the reads give zero. The host's discard leaves the memory as it is, here
/// other members' last writes: the focus view drew them as green and yellow
/// blocks, the water as fringes. A texture of memory of its own came out
/// right only because nothing else wrote that memory. So such a texture is
/// given zeros on the host instead.
fn taken(
    layout: [u32; 2],
    flags: u32,
    made: D3D12_RESOURCE_FLAGS,
    format: u32,
    samples: u32,
) -> Option<Taken> {
    if layout[0] != LAYOUT_UNDEFINED || layout[1] == LAYOUT_UNDEFINED {
        return None;
    }
    let unordered = matches!(
        layout[1],
        LAYOUT_UNORDERED_ACCESS | LAYOUT_DIRECT_UNORDERED_ACCESS | LAYOUT_COMPUTE_UNORDERED_ACCESS
    );
    let target = made.contains(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
    let depth = made.contains(D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    Some(if flags & 1 == 0 {
        Taken::Kept
    } else if (written_layout(layout[1]) || layout[1] == LAYOUT_COMPUTE_COPY_DEST) && !unordered {
        Taken::Written
    } else if samples > 1 {
        Taken::Samples
    } else if target && !depth && clear_format(format).is_some() {
        Taken::Cleared
    } else if !target && made.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS) {
        Taken::Copied
    } else {
        Taken::Other
    })
}

/// Counts what became of pooled textures taken into use, and says the counts
/// once, some way into play: what is left as it is names what a picture still
/// wrong with the pool shared may come from.
fn note_taken(taken: Taken) {
    /// A few hundred a frame: about half a minute.
    const SAID_AT: u64 = 1 << 17;
    static SEEN: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
    static ALL: AtomicU64 = AtomicU64::new(0);
    if ALL.load(Relaxed) >= SAID_AT {
        return;
    }
    SEEN[taken as usize].fetch_add(1, Relaxed);
    if ALL.fetch_add(1, Relaxed) + 1 == SAID_AT {
        let n = |taken: Taken| SEEN[taken as usize].load(Relaxed);
        tracing::info!(
            "alias pool: of the first {SAID_AT} times the title took a texture that shares memory into use, {} were given \
             zeros by a clear and {} by a copy; left holding what shares their memory: {} discarded to be drawn, cleared or \
             copied into, {} with no discard, {} of several samples, {} depth textures and others (said once)",
            n(Taken::Cleared),
            n(Taken::Copied),
            n(Taken::Written),
            n(Taken::Kept),
            n(Taken::Samples),
            n(Taken::Other),
        );
    }
}

/// Concrete `DXGI_FORMAT` raw value suitable for a zero `ClearRenderTargetView`
/// of a colour render target of `format`, or `None` for typeless formats that
/// cannot take a colour RTV (96-bit RGB, depth-stencil, or BC block-compressed).
/// All-zero float/UNORM/UINT bit patterns are identical (`0x0000_0000`), so
/// clearing a typeless render target through a compatible concrete format zeroes
/// every bit for every subsequent shader view.
pub(crate) fn clear_format(format: u32) -> Option<u32> {
    match format {
        1 => Some(2),   // R32G32B32A32_TYPELESS -> R32G32B32A32_FLOAT
        9 => Some(10),  // R16G16B16A16_TYPELESS -> R16G16B16A16_FLOAT
        15 => Some(16), // R32G32_TYPELESS -> R32G32_FLOAT
        23 => Some(24), // R10G10B10A2_TYPELESS -> R10G10B10A2_UNORM
        27 => Some(28), // R8G8B8A8_TYPELESS -> R8G8B8A8_UNORM
        33 => Some(34), // R16G16_TYPELESS -> R16G16_FLOAT
        39 => Some(41), // R32_TYPELESS -> R32_FLOAT
        48 => Some(49), // R8G8_TYPELESS -> R8G8_UNORM
        53 => Some(54), // R16_TYPELESS -> R16_FLOAT
        60 => Some(61), // R8_TYPELESS -> R8_UNORM
        90 => Some(87), // B8G8R8A8_TYPELESS -> B8G8R8A8_UNORM
        92 => Some(88), // B8G8R8X8_TYPELESS -> B8G8R8X8_UNORM
        5 | 19 | 44 | 70 | 73 | 76 | 79 | 82 | 94 | 97 => None,
        _ => Some(format),
    }
}

/// Whether `format` is a typeless one, whose views name another: the title's
/// clear value says nothing of it here.
pub(crate) fn typeless(format: u32) -> bool {
    matches!(
        format,
        1 | 5 | 9 | 15 | 19 | 23 | 27 | 33 | 39 | 44 | 48 | 53 | 60 | 70 | 73 | 76 | 79 | 82 | 90 | 92 | 94 | 97
    )
}

/// The batches [`record_zeroed`] records: the call's entries with each picked
/// entry (one per resource and subresource range) sent to RENDER_TARGET in
/// place, the clears' entries, and the transitions back.
fn zeroed_batch(textures: &[Texture], zeroed: &[usize], scratch: &mut BatchScratch) {
    scratch.split(textures.len(), zeroed.len());
    for &i in zeroed {
        let t = textures[i];
        if scratch.cleared.iter().any(|&c| textures[c].resource == t.resource && textures[c].sub == t.sub) {
            continue;
        }
        // Where the chain ends is where the restore lands.
        let Some(last) = chain_end(textures, i) else { continue };
        scratch.cleared.push(i);
        let fin = textures[last];
        let (after_sync, after_access) = post_zero_after(fin.sync[1], fin.access[1]);
        scratch.then.push(Texture {
            sync: [SYNC_RENDER_TARGET, after_sync],
            access: [ACCESS_RENDER_TARGET, after_access],
            layout: [LAYOUT_RENDER_TARGET, fin.layout[1]],
            resource: t.resource,
            sub: t.sub,
            flags: 0,
        });
        for j in i + 1..=last {
            if textures[j].resource == t.resource && textures[j].sub == t.sub {
                scratch.dropped[j] = true;
            }
        }
    }
    for (i, t) in textures.iter().enumerate() {
        if scratch.dropped[i] {
            continue;
        }
        let mut e = *t;
        if scratch.cleared.contains(&i) {
            e.layout[1] = LAYOUT_RENDER_TARGET;
            e.access[1] = ACCESS_RENDER_TARGET;
            e.sync[1] = SYNC_RENDER_TARGET;
        }
        scratch.first.push(e);
    }
}

/// The batches of a call, kept across calls: only growth allocates.
#[derive(Default)]
struct BatchScratch {
    cleared: Vec<usize>,
    dropped: Vec<bool>,
    then: Vec<Texture>,
    first: Vec<Texture>,
    to_copy: Vec<Texture>,
    from_copy: Vec<Texture>,
    copied_picks: Vec<usize>,
}

impl BatchScratch {
    fn split(&mut self, textures: usize, zeroed: usize) {
        self.cleared.clear();
        self.dropped.clear();
        self.dropped.resize(textures, false);
        self.then.clear();
        self.then.reserve(zeroed);
        self.first.clear();
        self.first.reserve(textures);
    }
}

/// Returns `(SyncAfter, AccessAfter)` for the restore barrier emitted after an
/// injected `ClearRenderTargetView` or `CopyTextureRegion`. When the title's
/// discard barrier had `SyncAfter == SYNC_NONE` (layout-only transition), our
/// injected write still must synchronize against subsequent GPU work so shaders
/// never race with in-flight clear/copy writes.
#[inline]
const fn post_zero_after(sync_after: u32, access_after: u32) -> (u32, u32) {
    if sync_after == SYNC_NONE {
        (SYNC_ALL, ACCESS_COMMON)
    } else {
        (sync_after, access_after)
    }
}

/// The last of the call's entries of picked entry `i`'s resource and range:
/// its layout is the one the title's chain ends in, so the one zeros given
/// at `i` must leave the texture in. `None` where the texture is given none
/// and the entries stand as the title stated them: another entry's range
/// overlaps the picked one without being equal to it ([`zeroed_batch`]), or
/// the chain ends in the undefined layout. There the call has let the
/// texture go, and may have taken another that shares its memory into use:
/// zeros written behind the call would land in that one.
fn chain_end(textures: &[Texture], i: usize) -> Option<usize> {
    let t = textures[i];
    let of = |e: &Texture| e.resource == t.resource;
    if textures.iter().any(|e| of(e) && e.sub != t.sub && subresource_ranges_overlap(t.sub, e.sub)) {
        return None;
    }
    // Never inject clears/copies across an entry participating in a split barrier
    // (`SYNC_SPLIT`): altering intermediate layouts or emitting `-> SYNC_SPLIT`
    // corrupts the title's split-barrier state machine.
    if textures
        .iter()
        .any(|e| of(e) && e.sub == t.sub && (e.sync[0] == SYNC_SPLIT || e.sync[1] == SYNC_SPLIT))
    {
        return None;
    }
    let last = textures.iter().rposition(|e| of(e) && e.sub == t.sub)?;
    (textures[last].layout[1] != LAYOUT_UNDEFINED).then_some(last)
}

/// The barriers around the copies of zeros into the entries `copied`,
/// recorded behind the title's own batch: out of the layout that batch
/// leaves each texture in ([`chain_end`]) to where a copy writes it, and
/// back, one pair per resource and range. The title's discard makes the
/// texture's metadata valid before copies that each write a part of it
/// ([`zero_boxes`]). The first waits for
/// everything: what used the memory last may be any member of the pool.
fn copied_batch(textures: &[Texture], copied: &[usize], scratch: &mut BatchScratch) {
    let (there, back, picks) = (&mut scratch.to_copy, &mut scratch.from_copy, &mut scratch.copied_picks);
    there.clear();
    back.clear();
    picks.clear();
    for &i in copied {
        let Some(last) = chain_end(textures, i) else { continue };
        let t = textures[last];
        if there.iter().any(|e| e.resource == t.resource && e.sub == t.sub) {
            continue;
        }
        picks.push(i);
        let (after_sync, after_access) = post_zero_after(t.sync[1], t.access[1]);
        there.push(Texture {
            sync: [SYNC_ALL, SYNC_COPY],
            access: [after_access, ACCESS_COPY_DEST],
            layout: [t.layout[1], LAYOUT_COPY_DEST],
            flags: 0,
            ..t
        });
        back.push(Texture {
            sync: [SYNC_COPY, after_sync],
            access: [ACCESS_COPY_DEST, after_access],
            layout: [LAYOUT_COPY_DEST, t.layout[1]],
            flags: 0,
            ..t
        });
    }
}

/// Each planned copy follows the last title barrier for its range. A title
/// SyncAfter of NONE is only legal when no later barrier accesses the range.
fn prepare_copy_transitions(first: &mut [Texture], to_copy: &[Texture]) {
    for copy in to_copy {
        if let Some(last) = first.iter_mut().rfind(|t| t.resource == copy.resource && t.sub == copy.sub)
            && last.sync[1] == SYNC_NONE
        {
            (last.sync[1], last.access[1]) = post_zero_after(last.sync[1], last.access[1]);
        }
    }
}

/// Where the title's discard enters with `SYNC_NONE`, emit a companion
/// [`FULL`] global barrier for zero-copy picks and the legacy clear path to
/// drain and flush prior users of the aliased memory. This does not rewrite
/// the title entry.
fn ensure_memory_drain(kept: &mut Vec<Global>, textures: &[Texture], cleared: &[usize], copied_picks: &[usize]) -> bool {
    if cleared.iter().chain(copied_picks).any(|&i| textures[i].sync[0] == SYNC_NONE) {
        kept.clear();
        kept.push(FULL);
        true
    } else {
        false
    }
}

/// Whether two entries' subresource ranges of one resource can name a
/// subresource in common: the whole range meets every range; the single
/// form names one index and ignores the rest of its array
/// ([`subresource_in_range`]), so two singles meet when their indices are
/// equal; a single index cannot be placed against a range of mips and
/// slices without the texture's mip count, so it is always taken to meet
/// it; two ranges meet where their mip spans and slice spans cross.
/// Planes are not told apart (a clear takes plane 0 of each mip and slice
/// it names), so ranges differing only in planes are taken to meet.
fn subresource_ranges_overlap(a: [u32; 6], b: [u32; 6]) -> bool {
    if a == b {
        return true;
    }
    if a[0] == ALL_SUBRESOURCES || b[0] == ALL_SUBRESOURCES {
        return true;
    }
    let a_single = a[1] == 0;
    let b_single = b[1] == 0;
    if a_single && b_single {
        return a[0] == b[0];
    }
    if a_single || b_single {
        return true;
    }
    a[0] < b[0].saturating_add(b[1])
        && b[0] < a[0].saturating_add(a[1])
        && a[2] < b[2].saturating_add(b[3].max(1))
        && b[2] < a[2].saturating_add(a[3].max(1))
}

/// Records a title call's barriers, `globals` and `textures`, with the
/// entries `picks` names given zeros. Those to clear are sent to RENDER_TARGET
/// in place, cleared and taken on to the layout the title named
/// ([`zeroed_batch`]); behind them zeros are copied into those that are no
/// render target ([`copied_batch`]).
pub(super) fn record_zeroed(list: &Recorder, globals: &mut Vec<Global>, textures: &mut [Texture], picks: &Picks) {
    thread_local! {
        static SCRATCH: std::cell::RefCell<BatchScratch> = Default::default();
    }
    static SAID: AtomicBool = AtomicBool::new(false);
    SCRATCH.with_borrow_mut(|scratch| {
        zeroed_batch(textures, &picks.cleared, scratch);
        let zeros = if picks.copied.is_empty() { None } else { zero_texels() };
        if zeros.is_some() {
            copied_batch(textures, &picks.copied, scratch);
        } else {
            scratch.to_copy.clear();
            scratch.from_copy.clear();
            scratch.copied_picks.clear();
        }
        ensure_memory_drain(globals, textures, &scratch.cleared, &scratch.copied_picks);
        prepare_copy_transitions(&mut scratch.first, &scratch.to_copy);
        list.barrier(globals, &scratch.first);
        for &i in &scratch.cleared {
            let at = picks.cleared.iter().position(|&c| c == i);
            clear_range(list, &textures[i], at.map_or([0.0; 4], |at| picks.colours[at]));
        }
        if let Some(zeros) = zeros
            && !scratch.to_copy.is_empty()
        {
            list.barrier(&[], &scratch.to_copy);
            for (t, pick) in scratch.to_copy.iter().zip(&scratch.copied_picks) {
                let from = if picks.loud.contains(pick) { loud_texels().unwrap_or(zeros) } else { zeros };
                copy_zeros(list, t, from);
            }
            scratch.then.append(&mut scratch.from_copy);
        }
        if !scratch.then.is_empty() {
            list.barrier(&[], &scratch.then);
        }
        if !(scratch.cleared.is_empty() && scratch.copied_picks.is_empty()) && !SAID.load(Relaxed) {
            SAID.store(true, Relaxed);
            tracing::info!(
                "alias pool: a texture the title takes into use for its shaders with discard is given zeros, as the \
                 console's discard leaves it (said once)"
            );
        }
    });
}

/// The resource a barrier of the call borrows: the list holds it
/// (`crate::host::HostList::stated`).
fn resource(t: &Texture) -> Option<&ID3D12Resource> {
    // SAFETY: a live resource's pointer, as `title_groups` was given it.
    unsafe { ID3D12Resource::from_raw_borrowed(&t.resource) }
}

/// The bytes of [`zero_texels`].
const ZERO_TEXELS: u64 = 8 << 20;

/// [`ZERO_TEXELS`] bytes of zeros in the card's memory, the source of
/// [`copy_zeros`]: a committed buffer as the system made it, which nothing
/// writes. One that could not be made is asked for again in a later frame.
fn zero_texels() -> Option<&'static ID3D12Resource> {
    static ZEROS: std::sync::OnceLock<ID3D12Resource> = std::sync::OnceLock::new();
    static FAILED: AtomicU64 = AtomicU64::new(u64::MAX);
    if let Some(zeros) = ZEROS.get() {
        return Some(zeros);
    }
    let frame = crate::frame::current();
    if FAILED.load(Relaxed) == frame {
        return None;
    }
    let Some(zeros) = crate::host::host().and_then(|h| h.uav_buffer(crate::hostmem::Pool::Copies, ZERO_TEXELS)) else {
        FAILED.store(frame, Relaxed);
        return None;
    };
    crate::host::name(&zeros, || "zeros for the alias pool's textures".to_owned());
    Some(ZEROS.get_or_init(|| zeros))
}

/// [`ZERO_TEXELS`] bytes of [`LOUD_BITS`] in the PC's memory, for
/// `LEONIDA_DISCARD_ZERO=look`.
fn loud_texels() -> Option<&'static ID3D12Resource> {
    static LOUD_TEXELS: std::sync::OnceLock<Option<ID3D12Resource>> = std::sync::OnceLock::new();
    LOUD_TEXELS
        .get_or_init(|| {
            let (buffer, data) = crate::host::host()?.upload_buffer(crate::hostmem::Pool::Diagnostics, ZERO_TEXELS)?;
            // SAFETY: the buffer's mapping, of that many bytes, which nothing reads yet.
            unsafe { std::slice::from_raw_parts_mut(data.cast::<u32>(), ZERO_TEXELS as usize / 4) }.fill(LOUD_BITS);
            Some(buffer)
        })
        .as_ref()
}

/// The boxes `[y, z, height, depth]` in which a subresource of `height`
/// rows of `pitch` bytes and `depth` slices is filled from a buffer of
/// [`ZERO_TEXELS`] bytes: whole slices, as many as it holds, or rows of one
/// slice. (A 3840x2160 texture of 8 bytes a texel is 63 MB: a buffer as
/// large would take memory from the card the pool is shared to save.)
fn zero_boxes(height: u32, depth: u32, pitch: u32) -> impl Iterator<Item = [u32; 4]> {
    let slice = u64::from(height) * u64::from(pitch);
    let (rows, slices) = if slice <= ZERO_TEXELS {
        (height, ZERO_TEXELS / slice.max(1))
    } else {
        ((ZERO_TEXELS / u64::from(pitch)) as u32, 1)
    };
    (0..depth)
        .step_by(slices as usize)
        .flat_map(move |z| (0..height).step_by(rows as usize).map(move |y| [y, z, rows.min(height - y), depth.min(z + slices as u32) - z]))
}

/// Copies zeros from `zeros` ([`zero_texels`]) into the subresources `t` names.
fn copy_zeros(list: &Recorder, t: &Texture, zeros: &ID3D12Resource) {
    let (Some(host), Some(texture)) = (crate::host::host(), resource(t)) else { return };
    // SAFETY: a plain query on a live resource.
    let desc = unsafe { texture.GetDesc() };
    let (mips, slices) = shape(&desc);
    let (mip_range, slice_range) = clear_ranges(mips, slices, t.sub);
    for index in slice_range.flat_map(|slice| mip_range.clone().map(move |mip| mip + slice * mips)) {
        let mut whole = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        // SAFETY: a plain query of the device for one subresource.
        unsafe { host.device.GetCopyableFootprints(&desc, index, 1, 0, Some(&mut whole), None, None, None) };
        let fp = whole.Footprint;
        if fp.RowPitch == 0 || u64::from(fp.RowPitch) > ZERO_TEXELS {
            continue;
        }
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index },
        };
        for [y, z, height, depth] in zero_boxes(fp.Height, fp.Depth, fp.RowPitch) {
            let from = D3D12_TEXTURE_COPY_LOCATION {
                // SAFETY: as above.
                pResource: unsafe { std::mem::transmute_copy(zeros) },
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Height: height, Depth: depth, ..fp },
                    },
                },
            };
            // SAFETY: an open list, a live texture the list holds and a
            // buffer that is never let go.
            unsafe { list.CopyTextureRegion(&to, 0, y, z, &from, None) };
        }
    }
}

/// The mips and array slices (one for a volume) of a texture.
fn shape(desc: &D3D12_RESOURCE_DESC) -> (u32, u32) {
    let slices = if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(desc.DepthOrArraySize) };
    (u32::from(desc.MipLevels).max(1), slices.max(1))
}

/// Clears the subresources `t` names, in RENDER_TARGET, to `colour`.
fn clear_range(list: &Recorder, t: &Texture, colour: [f32; 4]) {
    let (Some(host), Some(texture)) = (crate::host::host(), resource(t)) else { return };
    // SAFETY: a plain query on a live resource.
    let desc = unsafe { texture.GetDesc() };
    let Some(format) = clear_format(desc.Format.0 as u32) else { return };
    let (mips, slices) = shape(&desc);
    let (mip_range, slice_range) = clear_ranges(mips, slices, t.sub);
    for mip in mip_range {
        for slice in slice_range.clone() {
            let Some(view) = clear_view(&desc, format, mip, slice) else { return };
            if list.note_clear_colour(|| crate::deferrec::ClearColour {
                texture: texture.clone(),
                desc: Some(view),
                colour,
                rects: None,
            }) {
                continue;
            }
            let handle = host.rtv(0, Some(texture), Some(&view));
            // SAFETY: an open list, a fresh view of a live texture.
            unsafe { list.ClearRenderTargetView(handle, &colour, None) };
        }
    }
}

/// The render target view a clear of `mip` and `slice` of a texture takes;
/// none for a buffer, which is no render target.
fn clear_view(desc: &D3D12_RESOURCE_DESC, format: u32, mip: u32, slice: u32) -> Option<D3D12_RENDER_TARGET_VIEW_DESC> {
    let mut view = D3D12_RENDER_TARGET_VIEW_DESC { Format: DXGI_FORMAT(format as i32), ..Default::default() };
    let array = desc.DepthOrArraySize > 1;
    match desc.Dimension {
        D3D12_RESOURCE_DIMENSION_TEXTURE3D => {
            view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE3D;
            view.Anonymous.Texture3D = D3D12_TEX3D_RTV { MipSlice: mip, FirstWSlice: 0, WSize: u32::MAX };
        }
        D3D12_RESOURCE_DIMENSION_TEXTURE2D if array => {
            view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2DARRAY;
            view.Anonymous.Texture2DArray =
                D3D12_TEX2D_ARRAY_RTV { MipSlice: mip, FirstArraySlice: slice, ArraySize: 1, PlaneSlice: 0 };
        }
        D3D12_RESOURCE_DIMENSION_TEXTURE2D => {
            view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE2D;
            view.Anonymous.Texture2D = D3D12_TEX2D_RTV { MipSlice: mip, PlaneSlice: 0 };
        }
        D3D12_RESOURCE_DIMENSION_TEXTURE1D if array => {
            view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1DARRAY;
            view.Anonymous.Texture1DArray = D3D12_TEX1D_ARRAY_RTV { MipSlice: mip, FirstArraySlice: slice, ArraySize: 1 };
        }
        D3D12_RESOURCE_DIMENSION_TEXTURE1D => {
            view.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1D;
            view.Anonymous.Texture1D = D3D12_TEX1D_RTV { MipSlice: mip };
        }
        _ => return None,
    }
    Some(view)
}

/// The plane-0 mips and slices cleared or zero-copied for a barrier's
/// subresource range `sub` of a texture of `mips` levels and `slices` slices:
/// all, one plane-0 subresource by index (`sub[1] == 0`), or an explicit
/// range touching plane 0 (`sub[4] == 0`), cut to the texture's bounds.
fn clear_ranges(mips: u32, slices: u32, sub: [u32; 6]) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
    if mips == 0 || slices == 0 {
        return (0..0, 0..0);
    }
    if sub[0] == ALL_SUBRESOURCES {
        (0..mips, 0..slices)
    } else if sub[1] == 0 {
        let plane0_total = u64::from(mips) * u64::from(slices);
        if u64::from(sub[0]) >= plane0_total {
            return (0..0, 0..0);
        }
        let (mip, slice) = (sub[0] % mips, sub[0] / mips);
        (mip..mip + 1, slice..slice + 1)
    } else if sub[4] > 0 {
        (0..0, 0..0)
    } else {
        // (A count may be `u32::MAX`, all that remain: as `twin_copy_indices`.)
        (sub[0]..sub[0].saturating_add(sub[1]).min(mips), sub[2]..sub[2].saturating_add(sub[3].max(1)).min(slices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the specification asks of a barrier's two sides: no sync goes
    /// with no access, and ALL stands alone.
    fn texture_legal(t: &Texture) -> bool {
        (0..2).all(|i| {
            (t.sync[i] != SYNC_NONE || t.access[i] == ACCESS_NO_ACCESS)
                && (t.sync[i] & SYNC_ALL == 0 || t.sync[i] == SYNC_ALL)
                && (t.layout[i] != LAYOUT_UNDEFINED || t.access[i] == ACCESS_NO_ACCESS)
        })
    }

    #[test]
    fn by_their_kind_only_the_needed_get_zeros_and_a_look_fills_the_rest_loud() {
        use super::Taken::{Cleared, Copied, Kept, Other, Written};
        use DiscardZero::{All, Look, Need};
        let target = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        let written = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        assert_eq!(given(target | written, 26, 1), Some(Cleared));
        assert_eq!(given(written, 41, 1), Some(Copied));
        assert_eq!(given(D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, 39, 1), None);
        assert_eq!(given(target, 26, 4), None);
        let (yes, no) = (|| true, || false);
        // One draws write, needed: `1` leaves it, by its kind it is cleared.
        assert_eq!(by_kind(All, Written, Some(Cleared), yes), (Written, false));
        assert_eq!(by_kind(Need, Written, Some(Cleared), yes), (Cleared, false));
        // One shaders read, not needed: `1` clears it, by its kind it is left.
        assert_eq!(by_kind(All, Cleared, Some(Cleared), no), (Cleared, false));
        assert_eq!(by_kind(Need, Cleared, Some(Cleared), no), (Written, false));
        assert_eq!(by_kind(Look, Copied, Some(Copied), no), (Copied, true));
        assert_eq!(by_kind(Look, Copied, Some(Copied), yes), (Copied, false));
        // Taken without a discard, and one that cannot be given any.
        assert_eq!(by_kind(Look, Kept, Some(Cleared), no), (Kept, false));
        assert_eq!(by_kind(Need, Other, None, yes), (Other, false));
    }

    #[test]
    #[ignore = "needs a D3D12 card"]
    fn discarded_textures_read_as_cleared_on_the_card() {
        discarded_on_the_card(false);
        discarded_on_the_card(true);
    }

    /// On the card: a target and a texture only shaders write, both full of
    /// other bytes, hold the clear value and zeros behind the title's discard, or
    /// what a look fills the second with (`loud`).
    fn discarded_on_the_card(loud: bool) {
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_SAMPLE_DESC};
        let device = &crate::host::host().expect("a D3D12 card").device;
        let buffer = |kind: D3D12_HEAP_TYPE, size: u64| {
            let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: size,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let state = if kind == D3D12_HEAP_TYPE_UPLOAD { D3D12_RESOURCE_STATE_GENERIC_READ } else { D3D12_RESOURCE_STATE_COPY_DEST };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: valid descriptions and out pointer.
            unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.expect("a buffer");
            made.expect("a buffer")
        };
        let device10 = device.cast::<ID3D12Device10>().expect("enhanced barriers");
        let texture = |format, flags| {
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC1 {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 1920,
                Height: 1080,
                DepthOrArraySize: 2,
                MipLevels: 2,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: flags,
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: as above.
            unsafe {
                device10.CreateCommittedResource3(
                    &heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_BARRIER_LAYOUT_COPY_DEST, None, None::<&ID3D12ProtectedResourceSession>, None, &mut made,
                )
            }
            .expect("a texture");
            made.expect("a texture")
        };
        let target = texture(
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        );
        let storage = texture(DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        const SIZE: u64 = 48 << 20;
        let (up, down) = (buffer(D3D12_HEAP_TYPE_UPLOAD, SIZE), buffer(D3D12_HEAP_TYPE_READBACK, 2 * SIZE));
        // SAFETY: plain D3D12 calls on objects made here, which outlive the
        // run waited for below; mapped ranges inside their buffers.
        unsafe {
            let mut bytes = std::ptr::null_mut();
            up.Map(0, None, Some(&mut bytes)).expect("mapped");
            std::ptr::write_bytes(bytes.cast::<u8>(), 0x3c, SIZE as usize);
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("a queue");
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
            let raw: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).expect("a list");
            let list = Recorder::new(raw.clone(), raw.cast().expect("enhanced barriers"));
            let mut rows = Vec::new();
            let copies = |to_buffer: bool, rows: &mut Vec<(usize, u64, usize, usize, usize)>| {
                for (n, texture) in [&target, &storage].into_iter().enumerate() {
                    for index in 0..4 {
                        let (mut place, mut count, mut row) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0, 0);
                        let mut at = 0;
                        for i in 0..=index {
                            let mut total = 0;
                            device.GetCopyableFootprints(
                                &texture.GetDesc(), i, 1, at, Some(&mut place), Some(&mut count), Some(&mut row), Some(&mut total),
                            );
                            at = (place.Offset + total).next_multiple_of(512);
                        }
                        place.Offset += if to_buffer { n as u64 * SIZE } else { 0 };
                        if to_buffer {
                            rows.push((n, place.Offset, count as usize, row as usize, place.Footprint.RowPitch as usize));
                        }
                        let image = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(texture),
                            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: index },
                        };
                        let buffer = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: std::mem::transmute_copy(if to_buffer { &down } else { &up }),
                            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: place },
                        };
                        let (to, from) = if to_buffer { (&buffer, &image) } else { (&image, &buffer) };
                        list.CopyTextureRegion(to, 0, 0, 0, from, None);
                    }
                }
            };
            copies(false, &mut rows);
            let entry = |t: &ID3D12Resource, sync: [u32; 2], access: [u32; 2], layout: [u32; 2], flags| Texture {
                sync, access, layout, resource: t.as_raw(), sub: WHOLE, flags,
            };
            let (none, all) = (SYNC_NONE, SYNC_ALL);
            list.textures(&[&target, &storage].map(|t| {
                entry(t, [SYNC_COPY, none], [ACCESS_COPY_DEST, ACCESS_NO_ACCESS], [LAYOUT_COPY_DEST, LAYOUT_UNDEFINED], 0)
            }));
            let mut textures = [
                entry(&target, [all, all], [ACCESS_NO_ACCESS, ACCESS_SHADER_RESOURCE], [LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE], 1),
                entry(&storage, [all, SYNC_COMPUTE_SHADING], [ACCESS_NO_ACCESS, ACCESS_UNORDERED_ACCESS], [LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS], 1),
            ];
            let picks = Picks { cleared: vec![0], colours: vec![[0.5, 0.0, 0.0, 1.0]], copied: vec![1], loud: loud.then_some(1).into_iter().collect() };
            record_zeroed(&list, &mut Vec::new(), &mut textures, &picks);
            list.textures(&[
                entry(&target, [all, SYNC_COPY], [ACCESS_SHADER_RESOURCE, ACCESS_COPY_SOURCE], [LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE], 0),
                entry(&storage, [all, SYNC_COPY], [ACCESS_UNORDERED_ACCESS, ACCESS_COPY_SOURCE], [LAYOUT_UNORDERED_ACCESS, LAYOUT_COPY_SOURCE], 0),
            ]);
            copies(true, &mut rows);
            raw.Close().expect("a legal list");
            queue.ExecuteCommandLists(&[Some(raw.cast().expect("a command list"))]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            queue.Signal(&fence, 1).expect("a signal");
            let since = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 && since.elapsed().as_secs() < 30 {
                std::thread::yield_now();
            }
            assert_eq!(fence.GetCompletedValue(), 1);
            device.GetDeviceRemovedReason().expect("the device left whole");
            let mut bytes = std::ptr::null_mut();
            down.Map(0, None, Some(&mut bytes)).expect("mapped");
            for (n, at, count, row, pitch) in rows {
                let other = if loud { LOUD_BITS.to_le_bytes() } else { [0; 4] };
                let texel: &[u8] = if n == 0 { &[0, 0x38, 0, 0, 0, 0, 0, 0x3c] } else { &other };
                for y in 0..count {
                    let line = std::slice::from_raw_parts(bytes.cast::<u8>().add(at as usize + y * pitch), row);
                    assert!(line.chunks(texel.len()).all(|t| t == texel), "texture {n}, row {y} at {at}");
                }
            }
        }
    }

    #[test]
    fn only_a_discard_into_a_layout_shaders_use_gives_zeros() {
        let (target, unordered) = (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let of = |to: u32, flags: u32, made, samples| taken([LAYOUT_UNDEFINED, to], flags, made, 26, samples);
        let discard = BARRIER_FLAG_DISCARD;
        for to in [LAYOUT_SHADER_RESOURCE, LAYOUT_UNORDERED_ACCESS, LAYOUT_COMMON, LAYOUT_COMPUTE_UNORDERED_ACCESS] {
            assert_eq!(of(to, discard, target | unordered, 1), Some(Taken::Cleared));
            assert_eq!(of(to, discard, unordered, 1), Some(Taken::Copied));
            assert_eq!(of(to, 0, target, 1), Some(Taken::Kept));
            assert_eq!(of(to, discard, target, 4), Some(Taken::Samples));
            assert_eq!(of(to, discard, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, 1), Some(Taken::Other));
        }
        for to in [LAYOUT_RENDER_TARGET, LAYOUT_COPY_DEST, LAYOUT_COMPUTE_COPY_DEST] {
            assert_eq!(of(to, discard, target | unordered, 1), Some(Taken::Written));
        }
        assert_eq!(of(LAYOUT_UNDEFINED, discard, target, 1), None);
        assert_eq!(taken([LAYOUT_RENDER_TARGET, LAYOUT_SHADER_RESOURCE], discard, target, 26, 1), None);
    }

    fn tex(resource: usize, sub: u32, from: u32, to: u32, flags: u32) -> Texture {
        Texture {
            sync: [from, to],
            access: [from, to],
            layout: [from, to],
            resource: resource as *mut core::ffi::c_void,
            sub: [sub, 0, 0, 0, 0, 0],
            flags,
        }
    }

    /// [`tex`] with a whole subresource range of its own.
    fn ranged(resource: usize, sub: [u32; 6], from: u32, to: u32, flags: u32) -> Texture {
        Texture {
            sync: [from, to],
            access: [from, to],
            layout: [from, to],
            resource: resource as *mut core::ffi::c_void,
            sub,
            flags,
        }
    }

    /// Runs [`zeroed_batch`] on a fresh scratch and hands out copies of its
    /// three outputs, so the assertions read typed values.
    fn batch(textures: &[Texture], zeroed: &[usize]) -> (Vec<Texture>, Vec<Texture>, Vec<usize>) {
        let mut scratch = BatchScratch::default();
        zeroed_batch(textures, zeroed, &mut scratch);
        (scratch.first.clone(), scratch.then.clone(), scratch.cleared.clone())
    }

    /// A resource named again after its discard-into-read entry: cleared
    /// once in RENDER_TARGET, the intermediate entries dropped (they would
    /// transition it out of RENDER_TARGET, from a layout it is not in),
    /// and restored straight to the layout its last entry names.
    /// Unrelated entries pass through untouched; a different subresource
    /// range of the same resource never collapses.
    #[test]
    fn a_resource_named_twice_is_cleared_once_and_restored_to_its_final_layout() {
        let textures = [
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            tex(0x1000, 0, LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
            tex(0x2000, 0, LAYOUT_UNDEFINED, 4, 0),
            tex(0x1000, 0, LAYOUT_COPY_SOURCE, LAYOUT_GENERIC_READ, 0),
            tex(0x1000, 1, LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert_eq!(cleared, [0], "one clear, at the picked entry");
        assert_eq!(first.len(), 3, "both later same-range entries dropped, the rest kept");
        assert_eq!(first[0].layout, [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET]);
        assert_eq!(first[0].access[1], ACCESS_RENDER_TARGET);
        assert_eq!(first[0].sync[1], SYNC_RENDER_TARGET);
        assert_eq!(first[1].resource as usize, 0x2000, "the unrelated entry passes through");
        assert_eq!(first[1].layout, textures[2].layout);
        assert_eq!(first[2].sub, textures[4].sub, "another subresource range is not collapsed");
        assert_eq!(first[2].layout, textures[4].layout);
        assert_eq!(then.len(), 1);
        assert_eq!(then[0].layout, [LAYOUT_RENDER_TARGET, LAYOUT_GENERIC_READ], "restored to the final layout");
        assert_eq!(then[0].sync[1], textures[3].sync[1]);
        assert_eq!(then[0].access[1], textures[3].access[1]);
    }

    /// The common case is unchanged: a picked entry named nowhere else is
    /// retargeted, cleared, and restored to its own layout.
    #[test]
    fn a_resource_named_once_keeps_its_whole_batch() {
        let textures = [
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            tex(0x2000, 0, LAYOUT_UNDEFINED, LAYOUT_COPY_SOURCE, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert_eq!(cleared, [0]);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].layout, [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET]);
        assert_eq!(first[1].layout, textures[1].layout);
        assert_eq!(then.len(), 1);
        assert_eq!(then[0].layout, [LAYOUT_RENDER_TARGET, LAYOUT_SHADER_RESOURCE]);
    }

    /// The overlap predicate: the whole meets every range; two singles meet
    /// only at the same index; a single meets a range without the mip count;
    /// two ranges meet where their mip and slice spans cross.
    #[test]
    fn ranges_overlap_is_whole_and_index_and_span() {
        let whole = WHOLE;
        let s0 = [0, 0, 0, 0, 0, 0];
        let s1 = [1, 0, 0, 0, 0, 0];
        let r12 = [1, 2, 0, 2, 0, 1];
        assert!(subresource_ranges_overlap(whole, s1));
        assert!(subresource_ranges_overlap(s1, whole));
        assert!(!subresource_ranges_overlap(s0, s1), "two different singles are different subresources");
        assert!(subresource_ranges_overlap([0, 0, 0, 1, 0, 1], s0), "singles of one index meet whatever the rest of their arrays carry");
        assert!(!subresource_ranges_overlap(s0, [1, 0, 0, 1, 0, 1]), "singles of distinct indices do not meet");
        assert!(subresource_ranges_overlap(s1, s1));
        assert!(subresource_ranges_overlap(s1, r12), "a single cannot be placed against a range without the mip count");
        assert!(subresource_ranges_overlap(r12, [2, 2, 1, 2, 0, 1]), "mips 1-2 slices 0-1 meet mips 2-3 slices 1-2");
        assert!(!subresource_ranges_overlap(r12, [3, 1, 2, 1, 0, 1]), "mips 1-2 slices 0-1 meet neither mip 3 slice 2");
        assert!(subresource_ranges_overlap(r12, r12));
    }

    /// A whole range picked, named again later by a single subresource: the
    /// ranges overlap without being equal, so the batch stays as the title
    /// stated it — no clear, no rewrite, no restore ([`zeroed_batch`]).
    #[test]
    fn an_overlapping_later_range_leaves_the_batch_as_the_title_stated() {
        let textures = [
            ranged(0x1000, WHOLE, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            tex(0x1000, 0, LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
            tex(0x2000, 0, LAYOUT_UNDEFINED, LAYOUT_COPY_SOURCE, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert!(cleared.is_empty(), "the overlap leaves no clear");
        assert!(then.is_empty(), "the overlap leaves no restore");
        assert_eq!(first.len(), 3);
        for (kept, stated) in first.iter().zip(&textures) {
            assert_eq!(kept.layout, stated.layout, "the batch is as the title stated it");
            assert_eq!(kept.access, stated.access);
            assert_eq!(kept.sync, stated.sync);
            assert_eq!(kept.resource, stated.resource);
            assert_eq!(kept.sub, stated.sub);
        }
    }

    /// Two ranges of one resource that cross — mips 1-2 of slices 0-1 and
    /// mips 2-3 of slices 1-2 meet at mip 2, slice 1 — leave the batch as
    /// the title stated it; ranges that do not cross still collapse into
    /// the picked entry.
    #[test]
    fn crossing_ranges_leave_the_batch_and_disjoint_ones_collapse() {
        let crossing = [2, 2, 1, 2, 0, 1];
        let apart = [3, 1, 2, 1, 0, 1];
        let picked = [1, 2, 0, 2, 0, 1];
        let textures = [
            ranged(0x1000, picked, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            ranged(0x1000, crossing, LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert!(cleared.is_empty(), "the crossing leaves no clear");
        assert!(then.is_empty(), "the crossing leaves no restore");
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].layout, textures[0].layout);
        assert_eq!(first[1].layout, textures[1].layout);
        let textures = [
            ranged(0x1000, picked, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            ranged(0x1000, apart, LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
            ranged(0x1000, picked, LAYOUT_COPY_SOURCE, LAYOUT_GENERIC_READ, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert_eq!(cleared, vec![0], "the disjoint range does not leave the batch");
        assert_eq!(first.len(), 2, "the equal later entry dropped, the disjoint one kept");
        assert_eq!(first[0].layout, [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET]);
        assert_eq!(first[1].sub, apart, "the disjoint range passes through");
        assert_eq!(then.len(), 1);
        assert_eq!(then[0].layout, [LAYOUT_RENDER_TARGET, LAYOUT_GENERIC_READ]);
    }

    /// A single subresource against a later range of mips and slices: the
    /// index cannot be placed against the range without the texture's mip
    /// count, so it is taken to meet it and the batch stays as stated.
    #[test]
    fn a_single_subresource_against_a_later_range_is_taken_to_meet_it() {
        let textures = [
            tex(0x1000, 5, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            ranged(0x1000, [1, 2, 0, 2, 0, 1], LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert!(cleared.is_empty());
        assert!(then.is_empty());
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].layout, textures[0].layout);
        assert_eq!(first[1].layout, textures[1].layout);
    }

    /// The single form names one index and ignores the rest of its array
    /// ([`subresource_in_range`]), so two singles of one resource with
    /// different arrays but the same index meet: the pick is not injected,
    /// the batch stands as the title stated it — no clear, no restore, and
    /// the later entry's shader-read-to-copy-source stands against the
    /// layout the resource is actually in ([`zeroed_batch`]).
    #[test]
    fn two_singles_of_one_index_leave_the_batch_as_the_title_stated() {
        let textures = [
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            ranged(0x1000, [0, 0, 0, 1, 0, 1], LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert!(cleared.is_empty(), "the same-index single leaves no clear");
        assert!(then.is_empty(), "the same-index single leaves no restore");
        assert_eq!(first.len(), 2);
        for (kept, stated) in first.iter().zip(&textures) {
            assert_eq!(kept.layout, stated.layout, "the batch is as the title stated it");
            assert_eq!(kept.access, stated.access);
            assert_eq!(kept.sync, stated.sync);
            assert_eq!(kept.resource, stated.resource);
            assert_eq!(kept.sub, stated.sub);
        }
    }

    /// The boundary: singles of distinct indices are different
    /// subresources, so the pick still collapses — index 0 cleared in
    /// RENDER_TARGET and restored to its own layout, index 1's entry
    /// passing through as stated ([`zeroed_batch`]).
    #[test]
    fn singles_of_distinct_indices_still_collapse() {
        let textures = [
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            ranged(0x1000, [1, 0, 0, 1, 0, 1], LAYOUT_SHADER_RESOURCE, LAYOUT_COPY_SOURCE, 0),
        ];
        let (first, then, cleared) = batch(&textures, &[0]);
        assert_eq!(cleared, [0], "distinct indices do not meet: the pick stands");
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].layout, [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET]);
        assert_eq!(first[1].layout, textures[1].layout);
        assert_eq!(then.len(), 1);
        assert_eq!(then[0].layout, [LAYOUT_RENDER_TARGET, LAYOUT_SHADER_RESOURCE]);
    }

    /// Both overlapping entries picked: a whole range and a single
    /// subresource of one resource, both discarded into a read layout.
    /// The first sees the later overlap and the second sees the earlier
    /// one, so neither is injected — no clear, no restore, and every
    /// barrier stands as the title stated it ([`zeroed_batch`]).
    #[test]
    fn both_overlapping_entries_in_the_set_leave_the_batch_as_the_title_stated() {
        let textures = [
            ranged(0x1000, WHOLE, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
        ];
        let (first, then, cleared) = batch(&textures, &[0, 1]);
        assert!(cleared.is_empty(), "the overlap leaves no clear");
        assert!(then.is_empty(), "the overlap leaves no restore");
        assert_eq!(first.len(), 2);
        for (kept, stated) in first.iter().zip(&textures) {
            assert_eq!(kept.layout, stated.layout, "the batch is as the title stated it");
            assert_eq!(kept.access, stated.access);
            assert_eq!(kept.sync, stated.sync);
            assert_eq!(kept.resource, stated.resource);
            assert_eq!(kept.sub, stated.sub);
        }
    }

    /// A picked entry whose overlapping range comes first and is no
    /// candidate itself: the symmetric check still sees it, so the batch
    /// stays as the title stated it.
    #[test]
    fn an_overlapping_earlier_range_leaves_the_batch_as_the_title_stated() {
        let textures = [
            ranged(0x1000, WHOLE, LAYOUT_UNDEFINED, LAYOUT_COPY_SOURCE, 0),
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
        ];
        let (first, then, cleared) = batch(&textures, &[1]);
        assert!(cleared.is_empty(), "the earlier overlap leaves no clear");
        assert!(then.is_empty(), "the earlier overlap leaves no restore");
        assert_eq!(first.len(), 2);
        for (kept, stated) in first.iter().zip(&textures) {
            assert_eq!(kept.layout, stated.layout, "the batch is as the title stated it");
            assert_eq!(kept.access, stated.access);
            assert_eq!(kept.sync, stated.sync);
            assert_eq!(kept.resource, stated.resource);
            assert_eq!(kept.sub, stated.sub);
        }
    }

    /// A call that takes a texture into use and lets it go again may take
    /// another of the same memory into use behind it: the first is given no
    /// zeros, which would land in the second.
    #[test]
    fn a_texture_the_call_lets_go_again_is_given_no_zeros() {
        let textures = [
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
            tex(0x1000, 0, LAYOUT_SHADER_RESOURCE, LAYOUT_UNDEFINED, 0),
            tex(0x2000, 0, LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS, 1),
        ];
        let (first, then, cleared) = batch(&textures, &[0, 2]);
        assert_eq!(cleared, [2]);
        assert_eq!(first.iter().map(|t| t.layout).collect::<Vec<_>>(), [
            [LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE],
            [LAYOUT_SHADER_RESOURCE, LAYOUT_UNDEFINED],
            [LAYOUT_UNDEFINED, LAYOUT_RENDER_TARGET],
        ]);
        assert_eq!(then.iter().map(|t| t.resource as usize).collect::<Vec<_>>(), [0x2000]);
        let mut scratch = BatchScratch::default();
        copied_batch(&textures, &[0, 2], &mut scratch);
        let (there, back) = (&scratch.to_copy, &scratch.from_copy);
        assert_eq!(there.iter().map(|t| t.resource as usize).collect::<Vec<_>>(), [0x2000]);
        assert_eq!(back.len(), 1);
    }

    /// The copies' barriers leave from and return to where the title's
    /// chain of the texture ends, once for a texture named twice, and wait
    /// for all work ahead; a range that overlaps another gets none.
    #[test]
    fn zeros_are_copied_in_behind_the_titles_batch() {
        let textures = [
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS, 1),
            tex(0x1000, 0, LAYOUT_UNORDERED_ACCESS, LAYOUT_GENERIC_READ, 0),
            tex(0x2000, 0, LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS, 1),
            ranged(0x2000, WHOLE, LAYOUT_UNORDERED_ACCESS, LAYOUT_GENERIC_READ, 0),
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_GENERIC_READ, 1),
        ];
        let mut scratch = BatchScratch::default();
        copied_batch(&textures, &[0, 2, 4], &mut scratch);
        let (there, back) = (&scratch.to_copy, &scratch.from_copy);
        assert_eq!((there.len(), back.len()), (1, 1));
        let (there, back) = (there[0], back[0]);
        assert_eq!((there.resource as usize, back.resource as usize), (0x1000, 0x1000));
        assert_eq!((there.layout, back.layout), ([LAYOUT_GENERIC_READ, LAYOUT_COPY_DEST], [LAYOUT_COPY_DEST, LAYOUT_GENERIC_READ]));
        assert_eq!((there.sync, back.sync), ([SYNC_ALL, SYNC_COPY], [SYNC_COPY, textures[4].sync[1]]));
        assert_eq!((there.access[1], back.access), (ACCESS_COPY_DEST, [ACCESS_COPY_DEST, textures[4].access[1]]));
        assert_eq!((there.flags, back.flags), (0, 0), "the zeros are not discarded");
    }

    #[test]
    fn copy_batches_reuse_capacity_and_forget_previous_ranges() {
        let textures = [
            tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_GENERIC_READ, 1),
            tex(0x2000, 0, LAYOUT_UNDEFINED, LAYOUT_SHADER_RESOURCE, 1),
        ];
        let mut scratch = BatchScratch::default();
        copied_batch(&textures, &[0, 1], &mut scratch);
        let capacity = (scratch.to_copy.capacity(), scratch.from_copy.capacity());
        assert_eq!((scratch.to_copy.len(), scratch.from_copy.len()), (2, 2));
        copied_batch(&textures, &[], &mut scratch);
        assert!(scratch.to_copy.is_empty() && scratch.from_copy.is_empty());
        scratch.then.push(textures[0]);
        copied_batch(&textures, &[1, 1], &mut scratch);
        scratch.then.append(&mut scratch.from_copy);
        assert_eq!(scratch.to_copy.len(), 1);
        assert_eq!(scratch.then.iter().map(|t| t.resource as usize).collect::<Vec<_>>(), [0x1000, 0x2000]);
        assert_eq!((scratch.to_copy.capacity(), scratch.from_copy.capacity()), capacity);
    }

    /// `DZ-1`: an admitted discard-zero pick with `SyncBefore == SYNC_NONE`
    /// keeps its legal `(SYNC_NONE, ACCESS_NO_ACCESS, LAYOUT_UNDEFINED)` pair
    /// on the texture entry and emits a companion `Global::FULL` barrier in
    /// the same `Barrier` call; picks with explicit `SyncBefore != SYNC_NONE`
    /// add no redundant `FULL` drain.
    #[test]
    fn zeros_wait_for_what_used_the_memory_before() {
        let mut entry = tex(0x1000, 0, LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS, 1);
        entry.sync = [SYNC_NONE, SYNC_COMPUTE_SHADING];
        entry.access = [ACCESS_NO_ACCESS, ACCESS_UNORDERED_ACCESS];
        let textures = [entry];
        let mut kept = vec![Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
        }];
        assert!(ensure_memory_drain(&mut kept, &textures, &[0], &[]));
        assert_eq!(kept, vec![FULL]);
        assert_eq!(
            (textures[0].sync[0], textures[0].access[0], textures[0].layout[0]),
            (SYNC_NONE, ACCESS_NO_ACCESS, LAYOUT_UNDEFINED)
        );

        // Explicit title SyncBefore != SYNC_NONE keeps existing globals untouched.
        let mut explicit = entry;
        explicit.sync[0] = SYNC_COMPUTE_SHADING;
        explicit.access[0] = ACCESS_COMMON;
        let textures_explicit = [explicit];
        let narrow = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
        };
        let mut kept_narrow = vec![narrow];
        assert!(!ensure_memory_drain(&mut kept_narrow, &textures_explicit, &[0], &[]));
        assert_eq!(kept_narrow, vec![narrow]);

        // Non-zero plane indices do not alias plane 0 in `clear_ranges`.
        assert_eq!(clear_ranges(4, 3, [12, 0, 0, 0, 0, 0]), (0..0, 0..0));
        assert_eq!(clear_ranges(4, 3, [0, 2, 0, 1, 1, 1]), (0..0, 0..0));
    }

    /// The boxes of a subresource cover each row of each slice once, none
    /// taking more than the buffer of zeros holds.
    #[test]
    fn boxes_of_zeros_cover_a_subresource_once() {
        // 3840x2160 and 160x90x128 of 8 bytes a texel, one row past a
        // buffer, slices larger than it, and a single texel.
        for (height, depth, pitch) in [(2160, 1, 30720), (90, 128, 1280), (1025, 1, 8192), (1100, 3, 8192), (1, 1, 256)] {
            let mut seen = vec![0u8; (height * depth) as usize];
            for [y, z, rows, slices] in zero_boxes(height, depth, pitch) {
                assert!(u64::from(rows) * u64::from(slices) * u64::from(pitch) <= ZERO_TEXELS);
                for z in z..z + slices {
                    for y in y..y + rows {
                        seen[(z * height + y) as usize] += 1;
                    }
                }
            }
            assert!(seen.iter().all(|&n| n == 1), "{height} rows, {depth} slices of {pitch} bytes a row");
        }
        assert_eq!(zero_boxes(2160, 1, 30720).count(), 8);
        assert_eq!(zero_boxes(90, 128, 1280).count(), 2);
    }

    #[test]
    fn clear_format_maps_all_rtv_typeless_formats_and_rejects_non_rtv() {
        for (typeless, concrete) in [
            (1u32, 2u32),
            (9, 10),
            (15, 16),
            (23, 24),
            (27, 28),
            (33, 34),
            (39, 41),
            (48, 49),
            (53, 54),
            (60, 61),
            (90, 87),
            (92, 88),
        ] {
            assert_eq!(clear_format(typeless), Some(concrete), "typeless {typeless}");
            assert_eq!(clear_format(concrete), Some(concrete), "concrete {concrete}");
        }
        // 96-bit RGB, depth-stencil typeless, and BC block-compressed typeless cannot take a colour RTV.
        for non_rtv in [5u32, 19, 44, 70, 73, 76, 79, 82, 94, 97] {
            assert_eq!(clear_format(non_rtv), None, "non-rtv typeless {non_rtv}");
        }
    }

    #[test]
    fn discard_zero_batches_sync_after_none_and_skip_split_barriers() {
        // Layout-only discard (`SyncAfter == SYNC_NONE, AccessAfter == ACCESS_NO_ACCESS`)
        // must still synchronize the injected RTV clear or zero-copy write before later shaders.
        let mut layout_only = tex(0x3000, 0, LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS, 1);
        layout_only.sync = [SYNC_NONE, SYNC_NONE];
        layout_only.access = [ACCESS_NO_ACCESS, ACCESS_NO_ACCESS];

        let (_first, then, cleared) = batch(&[layout_only], &[0]);
        assert_eq!(cleared, [0]);
        assert_eq!(then.len(), 1);
        assert_eq!(then[0].sync, [SYNC_RENDER_TARGET, SYNC_ALL]);
        assert_eq!(then[0].access, [ACCESS_RENDER_TARGET, ACCESS_COMMON]);
        assert!(texture_legal(&then[0]));

        let mut scratch = BatchScratch::default();
        copied_batch(&[layout_only], &[0], &mut scratch);
        assert_eq!(scratch.to_copy.len(), 1);
        assert_eq!(scratch.from_copy.len(), 1);
        let mut first = [layout_only, tex(0x4000, 0, LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS, 1)];
        first[1].sync = layout_only.sync;
        first[1].access = layout_only.access;
        prepare_copy_transitions(&mut first, &scratch.to_copy);
        assert_eq!(first[0].sync, [SYNC_NONE, SYNC_ALL]);
        assert_eq!(first[0].access, [ACCESS_NO_ACCESS, ACCESS_COMMON]);
        assert_eq!(first[0].layout, layout_only.layout);
        assert_eq!(first[0].flags, layout_only.flags);
        assert_eq!(first[1].sync, layout_only.sync, "an unpicked texture keeps the title transition");
        assert_eq!(scratch.to_copy[0].sync, [first[0].sync[1], SYNC_COPY]);
        assert_eq!(scratch.to_copy[0].access, [first[0].access[1], ACCESS_COPY_DEST]);
        assert_eq!(scratch.to_copy[0].layout, [first[0].layout[1], LAYOUT_COPY_DEST]);
        assert_eq!(scratch.from_copy[0].sync, [SYNC_COPY, SYNC_ALL]);
        assert_eq!(scratch.from_copy[0].access, [ACCESS_COPY_DEST, ACCESS_COMMON]);
        assert!(texture_legal(&scratch.to_copy[0]));
        assert!(texture_legal(&scratch.from_copy[0]));

        // Split barrier begin (`SyncAfter == SYNC_SPLIT`) must NEVER be rewritten by zeroed/copied batches.
        let mut split_begin = tex(0x4000, 0, LAYOUT_UNDEFINED, LAYOUT_UNORDERED_ACCESS, 1);
        split_begin.sync = [SYNC_NONE, SYNC_SPLIT];
        split_begin.access = [ACCESS_NO_ACCESS, ACCESS_NO_ACCESS];

        let (split_first, split_then, split_cleared) = batch(&[split_begin], &[0]);
        assert!(split_cleared.is_empty());
        assert!(split_then.is_empty());
        assert_eq!(split_first.len(), 1);
        assert_eq!(split_first[0].sync, split_begin.sync);
        assert_eq!(split_first[0].access, split_begin.access);
        assert_eq!(split_first[0].layout, split_begin.layout);
        assert_eq!(split_first[0].flags, split_begin.flags);

        copied_batch(&[split_begin], &[0], &mut scratch);
        assert!(scratch.to_copy.is_empty());
        assert!(scratch.from_copy.is_empty());
    }

}
