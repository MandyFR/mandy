//! How far the title's reflected rays went, for DLSS Ray Reconstruction (`DLSSD.SpecularHitDistance`,
//! a `R16F` texture at the render size, in metres): what is seen in a mirror moves with its own
//! depth, not with the mirror's, and only this distance tells it. On by default
//! (`LEONIDA_RR_HIT_DISTANCE`), and with no effect while ray reconstruction is not asked for and
//! usable ([`super::wanted`]).
//!
//! The title keeps the distances for a moment only, up to the programs that gather its reflections
//! over time ([`Source::of`]): one of the opaque scene, two of the water, of which a frame has one.
//! All three read them through the view 16 dwords into their second root table ([`VIEW`]). [`keep`]
//! copies them into a texture of ours on the list that dispatches the program, right before the
//! dispatch, and the decode pass ([`super::decode`]) and the water's overlay write them into the
//! texture NGX reads. Nothing of the title's shaders, pipelines or denoisers changes.
//!
//! # What a distance is
//!
//! Read from the programs that store and load them:
//! - The scene's texture holds what the reflections' spatial filter leaves: the distance in red,
//!   10000 where neither the ray nor those beside it found anything. The filter turns its sign
//!   where it gathered light, and the program behind it takes its absolute value: the sign says
//!   nothing of the distance.
//! - The water's holds what its rays left: below zero where a ray found nothing (its reader puts
//!   10000 there), zero where none was sent.
//!
//! # How much of the texture is filled
//!
//! All of the screen's size or half of it, by the title's settings; a constant buffer 1032 dwords
//! into the first root table ([`CONSTANTS`]) has both sizes, the scene's and the water's apart
//! ([`Source::sizes`]). Shaders of the title's may write that buffer: title memory then holds what
//! an older frame left at its address. [`filled_size`] reads it where the program itself does, on
//! the card, without waiting for it: the bytes land once the list has run, and their answer stands
//! for the frames that follow ([`READ_FRAMES`]), for a texture of the same size, until the title
//! makes its targets anew ([`rebuilt`]).
//!
//! # Which frame a copy is of
//!
//! The number of the upscale it is recorded ahead of ([`super::next_upscale`]). The title records
//! on several threads: the reflections of the frame after may be recorded before an upscale looks
//! for its own, or its own after it. So two frames' copies are kept, neither passes for the
//! other's, and an upscale without one takes the last before it, [`super::FRESH_UPSCALES`] at most
//! ([`recent`]): the rays go about as far from one frame to the next.
//!
//! What is left out: a texture that is in no layout a shader reads by what the layer knows of it,
//! and a size that cannot be told.
//!
//! Adapted from GPL-3.0 ports (see docs/credits.md).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::pool::{Kind, Pool, Slot, if_never_sent};
use crate::host::HostList;
use crate::object::This;

/// Where the programs read their distances: root table 1, 16 dwords in.
pub(crate) const VIEW: (usize, u64) = (1, 16);
/// Their constants with the reflections' sizes: root table 0, 1032 dwords in.
pub(crate) const CONSTANTS: (usize, u64) = (0, 1032);
/// The bytes of one view descriptor record of the title's heaps.
const RECORD_BYTES: u64 = 32;
/// The dwords of those constants that are read.
const WORDS: usize = 24;
/// Upscales a size read from the card stays good for: it changes with the title's settings alone.
const READ_FRAMES: u64 = 8;
/// The copies' state between lists: a shader's read outside the pixel stage.
pub(super) const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
/// The state of the texture NGX reads between passes and when it is handed over.
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0,
);
/// Seconds between two lines about frames that lack the distance.
const SAID_EVERY_SECS: u64 = 10;

/// Whose reflections a program of the title's gathers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Scene,
    Water,
    /// The water's older program: what the other left for the frame stands.
    WaterFallback,
}

impl Source {
    /// By the program's fingerprint.
    pub(crate) fn of(program: &str) -> Option<Source> {
        match program {
            // CS_TemporalResolve2_Opaque_FrameStatistics
            "71883e40620a567a" => Some(Source::Scene),
            // CS_TemporalResolve2_Water
            "9a33a94e28209a2f" => Some(Source::Water),
            // CS_TemporalResolveWater
            "441c0b3940ddfa2d" => Some(Source::WaterFallback),
            _ => None,
        }
    }

    /// The scene's 0, the water's 1.
    fn index(self) -> usize {
        usize::from(self != Source::Scene)
    }

    /// The dwords of the constants its two sizes start at, each two floats: of what the rays
    /// filled, and of the screen they are for.
    fn sizes(self) -> [usize; 2] {
        if self == Source::Scene { [0, 12] } else { [8, 20] }
    }
}

/// `LEONIDA_RR_HIT_DISTANCE`: on unless `0`, `off`, `false` or `no`. Read once.
pub(super) fn switch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::switch(std::env::var("LEONIDA_RR_HIT_DISTANCE").ok().as_deref(), true))
}

/// Ray reconstruction is asked for with the switch on: [`crate::draw`] looks the programs up from
/// then on, and the evaluations set the distance (null where a frame has none).
static ARMED: AtomicBool = AtomicBool::new(false);

/// Whether `crate::draw` and `crate::dlss` have anything to do here: one relaxed load, false for
/// all of a run with the switch off or without ray reconstruction.
#[inline(always)]
pub(crate) fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// Ray reconstruction was asked for (`on`) or not any more, or failed: armed only with the switch
/// on; what is held goes when it is not.
pub(super) fn arm(on: bool) {
    if on && switch_on() {
        if !ARMED.swap(true, Relaxed) {
            tracing::info!(
                "DLSS Ray Reconstruction: how far the reflections' rays went is asked for, given where the title's \
                 programs leave it (LEONIDA_RR_HIT_DISTANCE)"
            );
        }
    } else if ARMED.swap(false, Relaxed) {
        release();
    }
}

/// The format the copy of a source of `format` has, its distance in red, and its bytes a texel.
fn copy_format(format: DXGI_FORMAT) -> Option<(DXGI_FORMAT, u64)> {
    match format {
        DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => Some((DXGI_FORMAT_R16G16B16A16_FLOAT, 8)),
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT => Some((DXGI_FORMAT_R32_FLOAT, 4)),
        DXGI_FORMAT_R16G16_TYPELESS | DXGI_FORMAT_R16G16_FLOAT => Some((DXGI_FORMAT_R16G16_FLOAT, 4)),
        DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_R16_FLOAT => Some((DXGI_FORMAT_R16_FLOAT, 2)),
        _ => None,
    }
}

/// The format a compute shader reads the title's depth through, if it can.
pub(super) fn depth_view_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match crate::mvfg::read_format(format) {
        read @ (DXGI_FORMAT_R32_FLOAT
        | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
        | DXGI_FORMAT_R24_UNORM_X8_TYPELESS
        | DXGI_FORMAT_R16_UNORM) => Some(read),
        _ => None,
    }
}

/// The handle of the record `dwords` dwords into the table at `base`, if it and the whole record lie in
/// the heap `[heap_start, heap_end)` and on a record boundary.
pub(crate) fn checked_handle(base: u64, dwords: u64, heap_start: u64, heap_end: u64) -> Option<u64> {
    if heap_start == 0 || heap_end <= heap_start || base < heap_start || base >= heap_end {
        return None;
    }
    if !(base - heap_start).is_multiple_of(RECORD_BYTES) {
        return None;
    }
    let offset = dwords.checked_mul(4)?;
    if !offset.is_multiple_of(RECORD_BYTES) {
        return None;
    }
    let handle = base.checked_add(offset)?;
    let end = handle.checked_add(RECORD_BYTES)?;
    (end <= heap_end).then_some(handle)
}

/// Whether reflections of size `filled` are those of a frame rendered at `render`: all of it or
/// half of it (a pixel of room each way, for the rounding).
pub(crate) fn plausible(filled: [u32; 2], render: [u32; 2]) -> bool {
    let near = |a: u32, r: u32| a.abs_diff(r) <= 1;
    let half = |a: u32, r: u32| (u64::from(a) * 2).abs_diff(u64::from(r)) <= 2;
    render.iter().all(|&r| r > 0)
        && ((0..2).all(|i| filled[i] >= 1 && near(filled[i], render[i]))
            || (0..2).all(|i| filled[i] >= 1 && half(filled[i], render[i])))
}

/// The size the title's constants `words` say the rays of `source` filled of a texture of
/// `texture` texels. None where the two sizes in them do not go together or do not fit it: they
/// are not this frame's constants then, and a wrong size would stretch the distances.
fn size_in(words: &[u32], source: Source, texture: [u32; 2]) -> Option<[u32; 2]> {
    let [filled, screen] = source.sizes().map(|at| -> Option<[u32; 2]> {
        let side = |i: usize| {
            let v = f32::from_bits(*words.get(at + i)?);
            (1.0..=16384.0).contains(&v).then(|| v.round() as u32)
        };
        Some([side(0)?, side(1)?])
    });
    let filled = filled?;
    ((0..2).all(|i| filled[i] <= texture[i]) && plausible(filled, screen?)).then_some(filled)
}

/// A size read back from the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Read {
    /// The upscale it was read ahead of.
    at: u64,
    texture: [u32; 2],
    size: [u32; 2],
}

impl Read {
    /// Whether it stands for a texture of `texture` texels at upscale `now`.
    fn good(&self, now: u64, texture: [u32; 2]) -> bool {
        self.texture == texture && self.at.abs_diff(now) <= READ_FRAMES
    }
}

/// The scene's size and the water's, and how often the title's targets were made anew: a read
/// begun before that says nothing of what the rays fill after it.
struct Sizes {
    read: [Option<Read>; 2],
    turn: u64,
}

impl Sizes {
    /// `read`, begun at turn `turn`, landed: kept unless a later one is there, or the targets
    /// were made anew since.
    fn landed(&mut self, source: Source, turn: u64, read: Read) {
        let kept = &mut self.read[source.index()];
        if turn == self.turn && kept.is_none_or(|old| old.at <= read.at) {
            *kept = Some(read);
        }
    }

    fn rebuilt(&mut self) {
        self.turn += 1;
        self.read = [None; 2];
    }
}

static SIZES: Mutex<Sizes> = Mutex::new(Sizes { read: [None; 2], turn: 0 });

fn sizes() -> std::sync::MutexGuard<'static, Sizes> {
    SIZES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The scene's and the water's size last read back ([`super::check`]).
pub(super) fn sizes_read() -> [Option<[u32; 2]>; 2] {
    sizes().read.map(|read| read.map(|read| read.size))
}

/// Constants on their way from the card, held by the list that copies them: they are there once
/// it has run, and still zeros if it never did.
struct Landing {
    source: Source,
    at: u64,
    turn: u64,
    texture: [u32; 2],
    /// On the heap: the bytes land through a pointer to them while the list holds this.
    words: Vec<u32>,
    _buffer: Arc<ID3D12Resource>,
}

impl Drop for Landing {
    fn drop(&mut self) {
        if let Some(size) = size_in(&self.words, self.source, self.texture) {
            sizes().landed(self.source, self.turn, Read { at: self.at, texture: self.texture, size });
        }
    }
}

/// A buffer the constants come back in that no list names.
fn landing_buffer() -> Option<Arc<ID3D12Resource>> {
    const MOST: usize = 16;
    static BUFFERS: Mutex<Vec<Arc<ID3D12Resource>>> = Mutex::new(Vec::new());
    let mut buffers = BUFFERS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(free) = buffers.iter_mut().position(|b| Arc::get_mut(b).is_some()) {
        return Some(buffers[free].clone());
    }
    if buffers.len() >= MOST {
        return None;
    }
    let made = Arc::new(crate::host::host()?.read_back_buffer(crate::hostmem::Pool::ReadBack, (WORDS * 4) as u64)?);
    buffers.push(made.clone());
    Some(made)
}

/// Where a program reads the constants its view names.
enum Constants {
    /// Title memory has them.
    Title,
    /// This host copy, on the card.
    Card(Arc<crate::shadow::Shadow>),
    /// On the card, in no copy that can be told (a write on its way goes elsewhere).
    Unknown,
}

/// Where that is for `[address, address + len)`, as `crate::draw`'s `table_constants` finds it for
/// the program's own view of them.
fn constants_of(address: u64, len: u64) -> Constants {
    if let Some(fed) = crate::heapfeed::copy_holding(address, len) {
        return Constants::Card(fed.clone());
    }
    let (at, bytes) = (address as usize, len as usize);
    let Some(end) = at.checked_add(bytes) else { return Constants::Unknown };
    let in_flight = crate::host::late() && crate::host::flights_write(at, end);
    if !in_flight
        && !crate::regions::touches_taken(at, bytes)
        && !crate::regions::owned(at, bytes)
        && !crate::pieces::holds(address, len)
    {
        return Constants::Title;
    }
    match crate::shadow::find(address, len) {
        Some(copy) if !in_flight || crate::host::flights_write_only(&copy, at, end) => Constants::Card(copy),
        _ => Constants::Unknown,
    }
}

/// The size the rays of `source` filled of a texture of `texture` texels, by the title's constants
/// at `address` (`len` bytes): from title memory where they are there; else they are read back
/// from the card behind `list`, and the last size that came back stands for this frame.
fn filled_size(
    list: &HostList,
    source: Source,
    at: u64,
    turn: u64,
    texture: [u32; 2],
    (address, len): (u64, u32),
) -> Option<[u32; 2]> {
    use crate::askwhy::{Ask, Who};
    const LEN: usize = WORDS * 4;
    let len = u64::from(len);
    if address == 0 || len < LEN as u64 {
        return None;
    }
    let copy = match constants_of(address, len) {
        Constants::Title => {
            let mut bytes = [0u8; LEN];
            if !crate::host::read_into(address as *const u8, &mut bytes) {
                return None;
            }
            let word = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
            return size_in(&std::array::from_fn::<_, WORDS, _>(|i| word(i * 4)), source, texture);
        }
        Constants::Card(copy) => Some(copy),
        Constants::Unknown => None,
    };
    if let Some(copy) = copy
        && let Some(offset) = copy.offset_in(address)
        && copy.left(address) >= LEN as u64
        && let Some(buffer) = landing_buffer()
    {
        copy.refresh(list, address, len, Ask::sized(Who::TableCbv, len));
        crate::barriers::wait_ahead_of_copy(list);
        // SAFETY: an open list; both ranges lie in live buffers, which the list holds.
        unsafe { list.list.CopyBufferRegion(&buffer, 0, &copy.buffer, offset, LEN as u64) };
        crate::barriers::wait_behind_copy(list);
        list.hold(Box::new(copy));
        let back = ID3D12Resource::clone(&buffer);
        let mut landing = Box::new(Landing { source, at, turn, texture, words: vec![0; WORDS], _buffer: buffer });
        // (The vector never moves its words, and the list holds it past the landing.)
        let into = landing.words.as_mut_ptr().cast();
        list.hold(landing);
        list.defer_read_back(back, into, [LEN, 1, LEN]);
    }
    sizes().read[source.index()].filter(|r| r.good(at, texture)).map(|r| r.size)
}

/// A copy recorded ahead of an upscale.
struct Entry<T> {
    at: u64,
    source: Source,
    of: T,
}

/// Of the last two frames that have one.
type Recent<T> = [Option<Entry<T>>; 2];

/// Where a copy of `source` for upscale `at` goes: in its frame's place, else in the older's. None:
/// it is of a frame before both, or its frame has the water's better one.
fn place_for<T>(entries: &Recent<T>, at: u64, source: Source) -> Option<usize> {
    let stamp = |i: usize| entries[i].as_ref().map(|e| e.at);
    if let Some(i) = (0..2).find(|&i| stamp(i) == Some(at)) {
        let better = entries[i].as_ref().is_some_and(|e| e.source == Source::Water) && source == Source::WaterFallback;
        return (!better).then_some(i);
    }
    // (None is before any number.)
    let older = usize::from(stamp(1) < stamp(0));
    (stamp(older) < Some(at)).then_some(older)
}

/// The copy for upscale `now`: its own, else the last before it, [`super::FRESH_UPSCALES`] at most.
fn recent<T>(entries: &Recent<T>, now: u64) -> Option<&Entry<T>> {
    entries
        .iter()
        .flatten()
        .filter(|e| now.checked_sub(e.at).is_some_and(|age| age <= super::FRESH_UPSCALES))
        .max_by_key(|e| e.at)
}

pub(super) type Copied = Arc<Slot<ID3D12Resource>>;

struct Copies {
    /// Copies for an upscale before this one are of another scene ([`cut`]).
    first: u64,
    pools: [Pool<ID3D12Resource>; 2],
    recent: [Recent<Copied>; 2],
}

static COPIES: Mutex<Copies> =
    Mutex::new(Copies { first: 0, pools: [const { Pool::new() }; 2], recent: [const { [const { None }; 2] }; 2] });
/// Whether a copy or the texture NGX reads is held: [`idle`] looks no further than this.
static HOLDING: AtomicBool = AtomicBool::new(false);

/// (Taken before [`SIZES`] where both are.)
fn copies() -> std::sync::MutexGuard<'static, Copies> {
    COPIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why a dispatch left no copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotCopied {
    /// Its texture is not one the copy knows, or not in a layout a shader reads.
    Texture(&'static str),
    /// The size the rays filled is not told, or not yet.
    Size,
    /// Every texture of ours is named by a list still to run, or none can be made.
    Busy,
}

/// What of the title's a copy is taken of.
struct Found {
    copy: Arc<crate::resource::HostTexture>,
    layout: u32,
    size: [u32; 2],
    format: DXGI_FORMAT,
    texel: u64,
}

/// The title texture `resource` a program about to run on `list` reads its distances from.
fn look(list: &HostList, resource: usize) -> Result<Found, &'static str> {
    let copy = crate::resource::host_copy(resource as This).ok_or("the texture has no host copy")?;
    // The program reads it through a shader's view right behind this. By this list's own barriers,
    // else by the lists sent so far: a layout no shader reads is not the one it is in, and a
    // barrier out of it would tell the card what is not so.
    let layout = list
        .layout_of_its_own(&copy)
        .or_else(|| list.layout_of_now(&copy, 0))
        .filter(|&layout| crate::barriers::shader_reads(layout))
        .ok_or("the texture's layout is not known, or not one a shader reads")?;
    // SAFETY: a live texture's description.
    let desc = unsafe { copy.texture.GetDesc() };
    let plain = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.MipLevels == 1
        && desc.DepthOrArraySize == 1
        && desc.SampleDesc.Count == 1;
    let (format, texel) =
        copy_format(desc.Format).filter(|_| plain).ok_or("the texture is not one distances are looked for in")?;
    let size = [u32::try_from(desc.Width).map_err(|_| "the texture is too wide")?, desc.Height];
    Ok(Found { copy, layout, size, format, texel })
}

/// A program of the title's that reads its rays' distances is bound for a dispatch on `list`:
/// copies them from the texture `resource`, by the `constants` (title address and bytes) that say
/// how much of it the rays filled. Where it cannot, the last frame's copy stands.
pub(crate) fn keep(list: &HostList, source: Source, resource: Option<usize>, constants: Option<(u64, u32)>) {
    // (Under another upscaler no evaluation takes it, and [`release`] let the textures go.)
    if !super::wanted() || crate::dlss::upscaler() != crate::dlss::DLSS {
        return;
    }
    // Before the first dispatch of the upscaler there is no frame to guide.
    let Some(render) = crate::dlss::last_render_size() else { return };
    if let Err(why) = copy(list, source, resource, constants, render) {
        not_copied(source, why);
    }
}

/// Copies not made since the start, by [`NotCopied`].
static NOT_COPIED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// [`NOT_COPIED`]: for the texture's sake, the size's, and for want of one of ours.
pub(super) fn not_copied_so_far() -> [u64; 3] {
    std::array::from_fn(|i| NOT_COPIED[i].load(Relaxed))
}

/// Counts a dispatch that left no copy, and says each reason once.
fn not_copied(source: Source, why: NotCopied) {
    let (i, why) = match why {
        NotCopied::Texture(why) => (0, why),
        NotCopied::Size => (1, "the title's constants do not tell how much of the texture the rays filled (yet)"),
        NotCopied::Busy => (2, "no texture of ours is free for a copy"),
    };
    NOT_COPIED[i].fetch_add(1, Relaxed);
    static SAID: Mutex<Vec<(Source, &'static str)>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&(source, why)) {
        said.push((source, why));
        tracing::info!(?source, "DLSS Ray Reconstruction: the distances of a frame's rays are not copied: {why} (said once)");
    }
}

fn copy(
    list: &HostList,
    source: Source,
    resource: Option<usize>,
    constants: Option<(u64, u32)>,
    render: [u32; 2],
) -> Result<(), NotCopied> {
    let (at, turn) = (super::next_upscale(), sizes().turn);
    let resource = resource.ok_or(NotCopied::Texture("its view cannot be told"))?;
    let found = look(list, resource).map_err(NotCopied::Texture)?;
    // (Before the lock: bringing the constants up to date takes others.)
    let size = constants
        .and_then(|constants| filled_size(list, source, at, turn, found.size, constants))
        // A texture no bigger than half the screen is the reflections' own, and all of it filled.
        .or_else(|| (0..2).all(|i| found.size[i] <= render[i].div_ceil(2)).then_some(found.size))
        .ok_or(NotCopied::Size)?;
    // (A mirror's or a portrait's: it must not take the place of the scene's own.)
    if !plausible(size, render) {
        return Err(NotCopied::Texture("they are of a view of another size than the scene's"));
    }
    let host = crate::host::host().ok_or(NotCopied::Texture("no host device"))?;
    let i = source.index();
    let mut copies = copies();
    // (The title made its targets anew meanwhile, or cut to another scene.)
    if turn != sizes().turn || at < copies.first {
        return Ok(());
    }
    let Some(place) = place_for(&copies.recent[i], at, source) else { return Ok(()) };
    let kind = Kind { size, format: found.format };
    let bytes = u64::from(size[0]) * u64::from(size[1]) * found.texel;
    // The copy whose place it takes is written over if nothing but the pool names it besides; else
    // it stands until there is another.
    let old = copies.recent[i][place].take();
    let slot = match &old {
        Some(old) if old.of.kind == kind && Arc::strong_count(&old.of) == 2 => {
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            Some(old.of.clone())
        }
        _ => copies.pools[i].take(kind, bytes, || {
            HOLDING.store(true, Relaxed);
            texture(&host.device, kind, D3D12_RESOURCE_FLAG_NONE, REST)
        }),
    };
    let Some(slot) = slot else {
        copies.recent[i][place] = old;
        return Err(NotCopied::Busy);
    };
    drop(old);
    record(list, &found, &slot);
    copies.recent[i][place] = Some(Entry { at, source, of: slot.clone() });
    drop(copies);
    // A list given up before it is sent leaves an older frame's distances in the copy.
    let of = Arc::downgrade(&slot);
    if_never_sent(list, move || forget(&mut self::copies().recent[i], at, &of));
    Ok(())
}

/// The copy `of` for upscale `at` was never made.
fn forget<T>(entries: &mut Recent<Arc<T>>, at: u64, of: &Weak<T>) {
    for entry in entries {
        entry.take_if(|e| e.at == at && std::ptr::eq(Arc::as_ptr(&e.of), of.as_ptr()));
    }
}

/// Records the copy of the filled part of `found` into `slot`, which `list` holds from here.
fn record(list: &HostList, found: &Found, slot: &Copied) {
    list.hold(Box::new(slot.clone()));
    list.hold(Box::new(found.copy.clone()));
    let ours = &slot.of;
    let [to, back] = crate::barriers::around(
        &found.copy.texture,
        crate::barriers::WHOLE,
        found.layout,
        crate::barriers::ACCESS_COPY_SOURCE,
    );
    let [right, bottom] = slot.kind.size;
    let region = D3D12_BOX { left: 0, top: 0, front: 0, right, bottom, back: 1 };
    let whole = super::water::whole;
    // SAFETY: an open list; both textures live (the list holds them); the source goes to a copy
    // source layout and back to the layout it was in, ours from its rest state to a copy
    // destination and back; the region lies inside both.
    unsafe {
        list.list.ResourceBarrier(&[crate::host::transition(ours, REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
        crate::barriers::record_textures(&list.list, std::slice::from_ref(&to));
        list.list.CopyTextureRegion(&whole(ours), 0, 0, 0, &whole(&found.copy.texture), Some(&region));
        crate::barriers::record_textures(&list.list, std::slice::from_ref(&back));
        list.list.ResourceBarrier(&[crate::host::transition(ours, D3D12_RESOURCE_STATE_COPY_DEST, REST)]);
    }
}

/// A texture of ours, made in `state`.
pub(super) fn texture(
    device: &ID3D12Device,
    Kind { size, format }: Kind,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.ok()?;
    let made = made?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Some(made)
}

/// A texture of ours that a pass or a copy writes for the upscale behind it, on the same queue: one
/// for every frame of its size, shared by the lists that name it, in [`READ`] between passes.
pub(crate) struct Target {
    pub(crate) texture: ID3D12Resource,
    kind: Kind,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Target {}
// SAFETY: as above.
unsafe impl Sync for Target {}

pub(super) type HeldTarget = Mutex<Option<Arc<Target>>>;

/// The texture in `held` for `kind`, made (again) if there is none like it.
pub(super) fn target(
    held: &HeldTarget,
    device: &ID3D12Device,
    kind: Kind,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<Arc<Target>> {
    let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(have) = held.as_ref().filter(|t| t.kind == kind) {
        return Some(have.clone());
    }
    let texture = texture(device, kind, flags, READ)?;
    crate::residency::set_resource(device, &texture, crate::residency::Priority::Critical);
    let made = Arc::new(Target { texture, kind });
    // (The old one goes once the lists that named it have run.)
    *held = Some(made.clone());
    Some(made)
}

static OUTPUT: HeldTarget = Mutex::new(None);

/// The distance texture for a `size` frame.
pub(super) fn output(device: &ID3D12Device, size: [u32; 2]) -> Result<Arc<Target>, &'static str> {
    HOLDING.store(true, Relaxed);
    target(&OUTPUT, device, Kind { size, format: DXGI_FORMAT_R16_FLOAT }, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
        .ok_or("no texture for the rays' distances")
}

/// The copies an upscale is given, each with the number of the upscale it was made ahead of.
#[derive(Default, Clone)]
pub(crate) struct Given {
    scene: Option<(u64, Copied)>,
    water: Option<(u64, Copied)>,
}

impl Given {
    /// Of the raw reflections ([`super::raw`]), which leave the distances themselves.
    pub(super) fn of(scene: Option<(u64, Copied)>, water: Option<(u64, Copied)>) -> Self {
        Given { scene, water }
    }

    pub(super) fn any(&self) -> bool {
        self.scene.is_some() || self.water.is_some()
    }

    pub(super) fn scene(&self) -> Option<&Copied> {
        self.scene.as_ref().map(|c| &c.1)
    }

    pub(super) fn water(&self) -> Option<&Copied> {
        self.water.as_ref().map(|c| &c.1)
    }

    /// The upscales the scene's and the water's were made ahead of.
    pub(super) fn made_at(&self) -> [Option<u64>; 2] {
        [&self.scene, &self.water].map(|c| c.as_ref().map(|c| c.0))
    }
}

/// The distances for upscale `now` of a `render` frame: nothing (and no work) with the switch
/// off. Says why there are none, at changes. A frame without goes without.
pub(crate) fn for_upscale(now: u64, render: [u32; 2]) -> Given {
    if !armed() {
        return Given::default();
    }
    if let Some(given) = super::raw::given(now, render) {
        if given.scene.is_none() {
            lacks("the raw reflections left none of it");
        }
        return given;
    }
    let copies = copies();
    let [scene, water] = copies.recent.each_ref().map(|entries| {
        recent(entries, now).filter(|e| plausible(e.of.kind.size, render)).map(|e| (e.at, e.of.clone()))
    });
    let any = copies.recent[0].iter().any(Option::is_some);
    drop(copies);
    if scene.is_none() {
        lacks(if any {
            "the last copies are too old, or neither of the render size nor of half of it"
        } else {
            "the title's reflections left none to copy"
        });
    }
    Given { scene, water }
}

/// Upscale `now` begins another scene: what was copied for the ones before it is not its own.
pub(crate) fn cut(now: u64) {
    if !armed() {
        return;
    }
    let mut copies = copies();
    copies.first = now;
    let gone: Vec<_> = copies.recent.iter_mut().flatten().filter_map(|e| e.take_if(|e| e.at < now)).collect();
    drop(copies);
    drop(gone);
}

/// What was said last about whether evaluations have the distance, and when.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Said {
    Nothing,
    Given,
    Lacks(&'static str),
}

static SAID: Mutex<Said> = Mutex::new(Said::Nothing);
static SAID_AT: AtomicU64 = AtomicU64::new(0);

/// Whether a line last said at second `last` (0: never) is said again at second `now`.
fn said_now(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= SAID_EVERY_SECS
}

fn seconds() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    // From 1: 0 stands for never said.
    START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1
}

/// The frame has no distance, `why`: said when that is a change (the distance was there, or the
/// reason is another), at most every few seconds.
pub(super) fn lacks(why: &'static str) {
    let was = std::mem::replace(&mut *SAID.lock().unwrap_or_else(|e| e.into_inner()), Said::Lacks(why));
    if was == Said::Lacks(why) {
        return;
    }
    let (last, now) = (SAID_AT.load(Relaxed), seconds());
    if said_now(last, now) && SAID_AT.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
        tracing::info!("DLSS Ray Reconstruction: no distance of the scene's reflections for the frames that lack one ({why})");
    }
}

static WITH: AtomicU64 = AtomicU64::new(0);
static WITHOUT: AtomicU64 = AtomicU64::new(0);

/// An evaluation of ray reconstruction went through, with the distances of `given`: none where
/// they were not written for NGX.
pub(crate) fn evaluated(given: &Given) {
    if !armed() {
        return;
    }
    if !given.any() {
        WITHOUT.fetch_add(1, Relaxed);
        return;
    }
    WITH.fetch_add(1, Relaxed);
    if given.scene.is_some() {
        *SAID.lock().unwrap_or_else(|e| e.into_inner()) = Said::Given;
    }
    static FIRST: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
    for (said, (of, copied)) in FIRST.iter().zip([("scene", given.scene()), ("water", given.water())]) {
        if let Some(copied) = copied
            && !said.swap(true, Relaxed)
        {
            let Kind { size, format } = copied.kind;
            tracing::info!(
                size = format_args!("{}x{}", size[0], size[1]),
                format = format.0,
                "DLSS Ray Reconstruction: how far the reflections' rays went is given, of the {of} (LEONIDA_RR_HIT_DISTANCE)"
            );
        }
    }
}

/// Evaluations with and without the distance since the last call (the report's).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn take_counts() -> (u64, u64) {
    (WITH.swap(0, Relaxed), WITHOUT.swap(0, Relaxed))
}

/// Ray reconstruction is not asked for or not usable any more (checked at every dispatch the title
/// makes without it): what is held goes, to be made again at the size of a later frame.
#[inline]
pub(crate) fn idle() {
    if HOLDING.load(Relaxed) {
        release();
    }
}

/// The title makes its targets anew: neither what was copied nor the sizes read, those on their
/// way among them, say anything of what its rays fill from here.
pub(super) fn rebuilt() {
    sizes().rebuilt();
    idle();
}

/// Lets go of the copies: the raw reflections leave the distances themselves ([`super::raw`]).
pub(super) fn release_copies() {
    let old = {
        let copies = &mut *copies();
        (std::mem::take(&mut copies.recent), copies.pools.each_mut().map(Pool::clear))
    };
    drop(old);
}

/// Lets go of the copies, the distance texture and what was said. A list that names one holds its
/// own share, so a texture goes once the lists that name it have run.
pub(super) fn release() {
    release_copies();
    drop(OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).take());
    HOLDING.store(false, Relaxed);
    *SAID.lock().unwrap_or_else(|e| e.into_inner()) = Said::Nothing;
}

#[cfg(test)]
mod tests {
    use super::super::FRESH_UPSCALES;
    use super::*;

    #[test]
    fn it_is_on_with_ray_reconstruction_and_off_without_it_or_when_told() {
        assert!(super::super::switch(None, true));
        for off in ["0", "off", "false", "no"] {
            assert!(!super::super::switch(Some(off), true), "{off}");
        }
        if std::env::var_os("LEONIDA_RR_HIT_DISTANCE").is_none() {
            let _held = super::super::gbuffer::WATCH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            assert!(!armed(), "nothing is looked at before ray reconstruction is asked for");
            assert!(!for_upscale(1, [1920, 1080]).any());
            assert!(!HOLDING.load(Relaxed));
            arm(true);
            assert!(armed());
            arm(false);
            assert!(!armed());
        }
    }

    #[test]
    fn the_programs_views_are_at_their_places() {
        // Root table 1, 64 bytes in; root table 0, 4128 bytes in; both on a record.
        assert_eq!((VIEW.0, VIEW.1 * 4), (1, 0x40));
        assert_eq!((CONSTANTS.0, CONSTANTS.1 * 4), (0, 0x1020));
        assert_eq!(VIEW.1 * 4 % RECORD_BYTES, 0);
        assert_eq!(CONSTANTS.1 * 4 % RECORD_BYTES, 0);
        assert_eq!(Source::of("71883e40620a567a"), Some(Source::Scene));
        assert_eq!(Source::of("9a33a94e28209a2f"), Some(Source::Water));
        assert_eq!(Source::of("441c0b3940ddfa2d"), Some(Source::WaterFallback));
        assert_eq!(Source::of("63381c3250b287fa"), None);
    }

    #[test]
    fn a_record_outside_its_heap_or_off_a_boundary_is_not_followed() {
        let (start, end) = (0x1000, 0x1000 + 32 * 100);
        assert_eq!(checked_handle(start, 16, start, end), Some(start + 64));
        assert_eq!(checked_handle(start + 32 * 3, 1032, start, end), None, "past the end");
        assert_eq!(checked_handle(start + 32 * 98, 16, start, end), None, "the record would end past the heap");
        assert_eq!(checked_handle(start + 32 * 97, 16, start, end), Some(start + 32 * 99), "the last record of the heap");
        assert_eq!(checked_handle(start + 5, 16, start, end), None, "a table off a record");
        assert_eq!(checked_handle(start, 15, start, end), None, "an offset off a record");
        assert_eq!(checked_handle(start - 32, 16, start, end), None, "a table before the heap");
        assert_eq!(checked_handle(end, 0, start, end), None, "a table past the heap");
        assert_eq!(checked_handle(start, 16, 0, end), None, "no heap");
        assert_eq!(checked_handle(start, 16, end, start), None, "an empty heap");
        assert_eq!(checked_handle(u64::MAX - 8, 1 << 62, 1, u64::MAX), None, "an overflow");
    }

    /// The title's constants with the scene's reflections `scene` for `screen`, and the water's.
    fn words(scene: [f32; 2], screen: [f32; 2], water: [f32; 2], water_screen: [f32; 2]) -> [u32; WORDS] {
        let mut words = [0; WORDS];
        for (at, size) in [(0, scene), (12, screen), (8, water), (20, water_screen)] {
            words[at..at + 2].copy_from_slice(&size.map(f32::to_bits));
        }
        words
    }

    #[test]
    fn the_filled_size_is_each_source_s_own_and_only_one_that_fits() {
        let screen = [1920.0, 1080.0];
        // The scene's at half the screen's size and the water's at all of it, in textures of the screen's.
        let w = words([960.0, 540.0], screen, screen, screen);
        assert_eq!(size_in(&w, Source::Scene, [1920, 1080]), Some([960, 540]));
        for water in [Source::Water, Source::WaterFallback] {
            assert_eq!(size_in(&w, water, [1920, 1080]), Some([1920, 1080]));
            assert_eq!(size_in(&w, water, [960, 540]), None, "more than the texture has");
        }
        // Odd sizes, rounded up or down.
        for half in [[854.0, 480.0], [853.0, 480.0]] {
            let size = half.map(|v: f32| v as u32);
            assert_eq!(size_in(&words(half, [1707.0, 960.0], half, screen), Source::Scene, [1712, 960]), Some(size));
        }
        // What an older frame or another use of the memory left there: refused, never a guess.
        for bad in [
            [f32::NAN, 540.0],
            [960.0, f32::INFINITY],
            [0.0, 540.0],
            [0.4, 540.0],
            [-960.0, 540.0],
            [640.0, 360.0],
            [960.0, 1080.0],
        ] {
            assert_eq!(size_in(&words(bad, screen, bad, screen), Source::Scene, [1920, 1080]), None, "{bad:?}");
        }
        assert_eq!(size_in(&words([960.0, 540.0], [0.0; 2], screen, screen), Source::Scene, [1920, 1080]), None, "no screen");
        assert_eq!(size_in(&[0; WORDS], Source::Scene, [1920, 1080]), None, "a list that never ran");
        assert_eq!(size_in(&w[..8], Source::Water, [1920, 1080]), None, "too few");
    }

    #[test]
    fn only_the_render_size_or_half_of_it_fits_a_frame() {
        let render = [1707, 960];
        assert!(plausible([1707, 960], render));
        assert!(plausible([854, 480], render), "half, rounded up");
        assert!(plausible([853, 480], render), "half, rounded down");
        assert!(plausible([1706, 959], render), "a pixel off");
        // One axis of each, a quarter, another size, nothing.
        assert!(!plausible([1707, 480], render));
        assert!(!plausible([427, 240], render));
        assert!(!plausible([1280, 720], render));
        assert!(!plausible([0, 0], render));
        assert!(!plausible([1, 1], [0, 0]));
    }

    #[test]
    fn a_size_read_stands_for_its_own_texture_a_few_frames_and_until_the_targets_are_new() {
        let read = |at| Read { at, texture: [1712, 960], size: [856, 480] };
        assert!(read(100).good(100, [1712, 960]) && read(100).good(108, [1712, 960]));
        assert!(read(100).good(99, [1712, 960]), "a list recorded ahead of the one it came back with");
        assert!(!read(100).good(109, [1712, 960]), "too old");
        assert!(!read(100).good(100, [1280, 720]), "another texture");
        let mut sizes = Sizes { read: [None; 2], turn: 0 };
        // One that lands late does not take the place of a later one, nor of the other source's.
        for (at, stands) in [(5, 5), (4, 5), (6, 6)] {
            sizes.landed(Source::Scene, 0, read(at));
            assert_eq!(sizes.read, [Some(read(stands)), None]);
        }
        sizes.landed(Source::WaterFallback, 0, read(3));
        assert_eq!(sizes.read[1], Some(read(3)));
        // Begun before the targets were made anew: nothing, whenever it lands.
        sizes.rebuilt();
        sizes.landed(Source::Scene, 0, read(7));
        assert_eq!(sizes.read, [None; 2]);
        sizes.landed(Source::Scene, 1, read(8));
        assert_eq!(sizes.read[0], Some(read(8)));
    }

    #[test]
    fn the_depth_is_read_through_its_data_and_other_formats_are_refused() {
        for (format, read) in [
            (DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_FLOAT),
            (DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_R32_FLOAT),
            (DXGI_FORMAT_R32G8X24_TYPELESS, DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
            (DXGI_FORMAT_R24G8_TYPELESS, DXGI_FORMAT_R24_UNORM_X8_TYPELESS),
            (DXGI_FORMAT_D16_UNORM, DXGI_FORMAT_R16_UNORM),
        ] {
            assert_eq!(depth_view_format(format), Some(read), "{format:?}");
        }
        assert_eq!(depth_view_format(DXGI_FORMAT_R8G8B8A8_UNORM), None);
        assert_eq!(depth_view_format(DXGI_FORMAT_R16G16B16A16_FLOAT), None);
    }

    #[test]
    fn only_textures_with_a_float_in_red_are_copied() {
        assert_eq!(copy_format(DXGI_FORMAT_R16G16B16A16_TYPELESS), Some((DXGI_FORMAT_R16G16B16A16_FLOAT, 8)));
        assert_eq!(copy_format(DXGI_FORMAT_R16G16_FLOAT), Some((DXGI_FORMAT_R16G16_FLOAT, 4)));
        assert_eq!(copy_format(DXGI_FORMAT_R16_FLOAT), Some((DXGI_FORMAT_R16_FLOAT, 2)));
        for other in [DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32G32_UINT, DXGI_FORMAT_R11G11B10_FLOAT] {
            assert_eq!(copy_format(other), None, "{other:?}");
        }
    }

    fn entry(at: u64, source: Source) -> Option<Entry<u64>> {
        Some(Entry { at, source, of: at })
    }

    fn at(entries: &Recent<u64>, now: u64) -> Option<u64> {
        recent(entries, now).map(|e| e.of)
    }

    #[test]
    fn an_upscale_takes_its_own_copy_or_the_last_before_it_and_never_a_later_one() {
        let entries = [entry(11, Source::Scene), None];
        assert_eq!(at(&entries, 10), None, "recorded ahead of its frame's turn");
        for now in 11..=11 + FRESH_UPSCALES {
            assert_eq!(at(&entries, now), Some(11), "{now}");
        }
        assert_eq!(at(&entries, 12 + FRESH_UPSCALES), None, "too old");
        let entries = [entry(12, Source::Scene), entry(11, Source::Scene)];
        assert_eq!((at(&entries, 11), at(&entries, 12)), (Some(11), Some(12)));
    }

    #[test]
    fn the_next_frame_s_copy_leaves_this_one_s_whatever_the_order_they_are_recorded_in() {
        for order in [[11, 12], [12, 11]] {
            let mut entries = [entry(9, Source::Water), entry(10, Source::Water)];
            for now in order {
                let place = place_for(&entries, now, Source::Water).unwrap();
                entries[place] = entry(now, Source::Water);
            }
            assert_eq!((at(&entries, 11), at(&entries, 12)), (Some(11), Some(12)), "{order:?}");
            assert_eq!(place_for(&entries, 10, Source::Water), None, "of a frame before both");
        }
    }

    #[test]
    fn the_water_s_older_program_does_not_take_the_place_of_the_other_s() {
        let entries = [entry(5, Source::Water), entry(4, Source::WaterFallback)];
        assert_eq!(place_for(&entries, 5, Source::WaterFallback), None);
        assert_eq!(place_for(&entries, 5, Source::Water), Some(0));
        assert_eq!(place_for(&entries, 4, Source::WaterFallback), Some(1));
        assert_eq!(place_for(&entries, 6, Source::WaterFallback), Some(1), "the older of the two");
    }

    #[test]
    fn a_copy_never_made_is_forgotten_and_the_one_before_it_stands() {
        let (seven, eight) = (Arc::new(7u64), Arc::new(8u64));
        let made = |at, of: &Arc<u64>| Some(Entry { at, source: Source::Scene, of: of.clone() });
        let mut entries: Recent<Arc<u64>> = [made(7, &seven), made(8, &eight)];
        // The same texture, taken for another upscale since: not that copy.
        forget(&mut entries, 9, &Arc::downgrade(&eight));
        forget(&mut entries, 8, &Arc::downgrade(&seven));
        assert_eq!(recent(&entries, 8).map(|e| *e.of), Some(8));
        forget(&mut entries, 8, &Arc::downgrade(&eight));
        assert_eq!(recent(&entries, 8).map(|e| *e.of), Some(7));
        assert_eq!(place_for(&entries, 9, Source::Scene), Some(1), "the free place goes first");
    }

    #[test]
    fn a_said_line_is_said_the_first_time_then_every_few_seconds() {
        assert!(said_now(0, 1));
        assert!(!said_now(5, 5 + SAID_EVERY_SECS - 1));
        assert!(said_now(5, 5 + SAID_EVERY_SECS));
    }
}
