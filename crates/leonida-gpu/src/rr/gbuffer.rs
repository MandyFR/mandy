//! The title's G-buffer, watched while ray reconstruction is asked for
//! ([`super`]): its opaque deferred pass binds six colour targets and depth,
//! `[RGBA8 sRGB, RGBA8, RGBA8, RGBA8, RG16F, RGBA8]`. What the slots hold, as
//! read from the translations of that pass's pixel shaders:
//!
//! - 0: the diffuse albedo, `base * (1 - metalness)`, written sRGB.
//! - 1: smoothness in red; green, blue and alpha a 24-bit octahedral world
//!   normal, 12 bits a side.
//! - 2: the specular albedo, `sqrt(1 - sqrt(1 - F0))` per channel.
//! - 4: motion vectors; 3 and 5 hold nothing the guides need.
//!
//! Only formats and the title's resource addresses are looked at here; the
//! decode pass ([`super::decode`]) reads the texels.
//!
//! It reads them at the upscale, after the title's own passes are done with
//! them, and the title may let one go before that: its memory may be another
//! texture's from there. One with memory of its own is left in its layout
//! ([`keeps_guide_layout`]). One in the alias pool, whose members share their
//! memory, is copied right ahead of the barrier that lets it go, and the
//! decode reads the copy ([`copy_let_go`]). One read all the same after it was
//! let go is found when the list is sent ([`was_read`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::hit::{self, HeldTarget, Target};
use super::pool::{Kind, if_never_sent};
use crate::barriers::Recorder;
use crate::host::HostList;
use crate::object::This;
use crate::resource::HostTexture;

const RGBA8_UNORM: u32 = 28;
const RGBA8_UNORM_SRGB: u32 = 29;
const RG16_FLOAT: u32 = 34;
/// Colour targets of the pass.
const COLOURS: usize = 6;
/// The slot of the motion vectors.
const MOTION: usize = 4;
/// Albedo, normals with smoothness, specular.
const GUIDE_SLOTS: [usize; 3] = [0, 1, 2];
/// Frames a G-buffer seen stays good for (a menu or a load stops binding it).
const FRESH_FRAMES: u64 = 8;
/// The sets of targets the title binds its G-buffer to that are remembered (it has two or three).
const SETS: usize = 8;
/// Frames the largest G-buffer seen is kept over a smaller one of the same
/// formats bound meanwhile (a pass of its own at a lower size).
const REPLACED_AFTER: u64 = 2;

/// Whether a target set (eight colour formats, then 1 where depth is bound)
/// is the G-buffer: RGBA8 (sRGB or not) in slots 0 to 3 and 5, RG16F in
/// slot 4, nothing in 6 and 7, with depth. The title's decals draw into six
/// RGBA8 targets instead.
pub(crate) fn is_gbuffer(formats: &[u32; 9]) -> bool {
    let rgba8 = |f: u32| f == RGBA8_UNORM || f == RGBA8_UNORM_SRGB;
    (0..COLOURS).all(|s| if s == MOTION { formats[s] == RG16_FLOAT } else { rgba8(formats[s]) })
        && formats[COLOURS..8].iter().all(|&f| f == 0)
        && formats[8] != 0
}

/// Who wants the G-buffer: [`FOR_DLSS`], [`FOR_FSR`]. One word, as every bind of targets reads it.
static WATCHING: AtomicU32 = AtomicU32::new(0);
/// Ray reconstruction.
const FOR_DLSS: u32 = 1;
/// AMD's denoiser (`crate::regeneration`).
const FOR_FSR: u32 = 2;

fn watch_for(who: u32, on: bool) {
    if on {
        WATCHING.fetch_or(who, Relaxed);
    } else {
        WATCHING.fetch_and(!who, Relaxed);
    }
}

pub(crate) fn watch(on: bool) {
    watch_for(FOR_DLSS, on);
}

pub(crate) fn watch_for_fsr(on: bool) {
    watch_for(FOR_FSR, on);
    if !watching() {
        clear();
    }
}

/// Whether target binds are to be shown to [`targets_bound`] (`crate::draw`).
#[inline]
pub(crate) fn watching() -> bool {
    WATCHING.load(Relaxed) != 0
}

struct Seen {
    slots: [usize; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    frame: u64,
}

/// The upscale the G-buffer kept was last bound ahead of ([`super::next_upscale`]), 0 without one:
/// read by the title's barriers without a lock.
static BOUND_AT: AtomicU64 = AtomicU64::new(0);
/// The same of each set of targets, the last bound last.
static SETS_BOUND: Mutex<Vec<(Set, u64)>> = Mutex::new(Vec::new());

/// `set` is bound ahead of upscale `at`.
fn bound(sets: &mut Vec<(Set, u64)>, set: Set, at: u64) {
    if let Some(i) = sets.iter().position(|(known, _)| *known == set) {
        sets.remove(i);
    } else if sets.len() == SETS {
        sets.remove(0);
    }
    sets.push((set, at));
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
/// Held by the tests that turn [`watch`] on and off.
#[cfg(test)]
pub(crate) static WATCH_TEST_LOCK: Mutex<()> = Mutex::new(());
static SMALLER_PASSED: AtomicU64 = AtomicU64::new(0);

/// Smaller G-buffer binds passed over since the last ask.
#[cfg(feature = "diagnostics")]
pub(crate) fn smaller_passed() -> u64 {
    SMALLER_PASSED.swap(0, Relaxed)
}

/// A near-miss requires all G-buffer bindings except one unexpected colour format, excluding
/// ordinary passes such as decals, single-target draws, and passes with extra colour targets.
fn near_gbuffer(formats: &[u32; 9]) -> bool {
    if formats[MOTION] != RG16_FLOAT || formats[8] == 0 || formats[6] != 0 || formats[7] != 0 {
        return false;
    }
    let mut mismatch = false;
    for slot in [0, 1, 2, 3, 5] {
        let format = formats[slot];
        if format == 0 {
            return false;
        }
        if !matches!(format, RGBA8_UNORM | RGBA8_UNORM_SRGB) {
            if mismatch {
                return false;
            }
            mismatch = true;
        }
    }
    mismatch
}

fn say_almost_gbuffer_rejected_with(said: &AtomicBool, formats: &[u32; 9]) {
    if !said.swap(true, Relaxed) {
        tracing::info!(
            ?formats,
            "DLSS Ray Reconstruction: near-G-buffer target rejected by its formats (said once)"
        );
    }
}

fn say_almost_gbuffer_rejected(formats: &[u32; 9]) {
    static SAID: AtomicBool = AtomicBool::new(false);
    say_almost_gbuffer_rejected_with(&SAID, formats);
}

/// Targets were bound: `formats` as [`is_gbuffer`] takes them, `slots` the
/// title's resources in the colour slots (0 where none).
pub(crate) fn targets_bound(formats: &[u32; 9], slots: &[usize; 8]) {
    if !watching() {
        return;
    }
    if !is_gbuffer(formats) {
        if near_gbuffer(formats) {
            say_almost_gbuffer_rejected(formats);
        }
        return;
    }
    let Some(first) = crate::resource::host_resource(slots[0] as This) else {
        return;
    };
    // SAFETY: a live host texture.
    let desc = unsafe { first.GetDesc() };
    let seen = Seen {
        slots: GUIDE_SLOTS.map(|s| slots[s]),
        albedo_srgb: formats[0] == RGBA8_UNORM_SRGB,
        size: [desc.Width as u32, desc.Height],
        frame: crate::frame::current(),
    };
    let mut kept = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if kept.is_none() {
        tracing::info!(size = ?seen.size, "DLSS Ray Reconstruction: the title's G-buffer found");
    }
    if let Some(k) = kept.as_ref()
        && (seen.size[0] < k.size[0] || seen.size[1] < k.size[1])
        && seen.frame.saturating_sub(k.frame) < REPLACED_AFTER
    {
        SMALLER_PASSED.fetch_add(1, Relaxed);
        return;
    }
    let at = super::next_upscale();
    BOUND_AT.store(at, Relaxed);
    {
        let mut sets = SETS_BOUND.lock().unwrap_or_else(|e| e.into_inner());
        bound(&mut sets, Set { slots: seen.slots, size: seen.size }, at);
        show(&SHOWN, &sets, at);
    }
    *kept = Some(seen);
}

/// Forgets the G-buffer seen (turned off, or the title remade its targets).
pub(crate) fn clear() {
    let mut kept = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    show(&SHOWN, &[], 0);
    BOUND_AT.store(0, Relaxed);
    *kept = None;
    drop(kept);
    try_again();
    release();
}

/// A G-buffer: the title's resources of its guides, and its size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Set {
    slots: [usize; 3],
    size: [u32; 2],
}

/// A G-buffer whose guides an upscale reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Targets {
    of: Set,
    /// The upscale's number.
    upscale: u64,
}

/// What a guide's host layout says of reading it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Use {
    /// A shader reads it as it is.
    Ready,
    /// Its texels are there, in a layout shaders do not read (a target's): a barrier takes it to one.
    Move,
    /// UNDEFINED: the title let it go, and nothing says what it holds.
    Lost,
}

fn use_of(layout: u32) -> Use {
    match layout {
        UNDEFINED => Use::Lost,
        layout if crate::barriers::shader_reads(layout) => Use::Ready,
        _ => Use::Move,
    }
}

const LOST: &str = "the title lets a G-buffer guide go before the upscaler reads it";
const OF_BEFORE: &str = "the title drew no G-buffer for these frames and let the last one go";
const NOT_READABLE: &str = "a G-buffer guide is in a layout shaders do not read";

/// A G-buffer one of whose guides was read in a layout no shader may read it in.
struct Verdict {
    of: Set,
    why: &'static str,
    /// Not read before this upscale.
    until: u64,
    /// How often it was found so in a row, less one.
    again: usize,
}

/// Upscales a G-buffer found so is not read for, the first time and the times after; then for good.
/// Once may be a frame like no other (a load, a cut to another place), and the title goes on with
/// the same targets for minutes.
const NOT_READ_FOR: [u64; 4] = [64, 256, 1024, u64::MAX];

/// Upscales a G-buffer never found so before is read all the same: it is known behind the picture
/// it was read for, and one alone is over by then. Super Resolution in its place for 64 upscales
/// is a feature made anew (some 30 ms and more) and a picture with no history, twice.
const LET_PASS: u32 = 2;
/// Found so again this many upscales later at most, it counts with the times before (the title has two
/// or three G-buffers, each read in its turn).
const IN_A_ROW: u64 = 8;

/// A G-buffer found so and let pass: the upscale it last was, and how often in a row.
struct Passed {
    of: Set,
    at: u64,
    times: u32,
}

/// Those found so for good ([`Verdict`]), and those let pass.
struct Verdicts(Vec<Verdict>, Vec<Passed>);

impl Verdicts {
    /// Whether `of`, found so ahead of upscale `now`, is let pass this time.
    fn passes(&mut self, of: &Set, now: u64) -> bool {
        self.1.retain(|p| now.saturating_sub(p.at) <= IN_A_ROW);
        let Some(passed) = self.1.iter_mut().find(|p| p.of == *of) else {
            self.1.push(Passed { of: *of, at: now, times: 1 });
            return true;
        };
        // (Its other guides, of the same picture.)
        if passed.at != now {
            passed.at = now;
            passed.times += 1;
        }
        passed.times <= LET_PASS
    }

    /// A guide of `of` was read in host layout `layout`, by a list sent now, ahead of upscale `now`:
    /// what is to be said, and for how many upscales it is not read from here (0: let pass).
    fn read(&mut self, of: &Set, layout: u32, now: u64) -> Option<(&'static str, u64)> {
        let known = self.0.iter().position(|v| v.of == *of);
        let why = match use_of(layout) {
            Use::Ready => {
                // Readable for a while since: as if never found so.
                if let Some(i) = known
                    && now > self.0[i].until.saturating_add(NOT_READ_FOR[0])
                {
                    self.0.swap_remove(i);
                }
                return None;
            }
            Use::Lost => LOST,
            Use::Move => NOT_READABLE,
        };
        let again = match known {
            // Of a frame that was recorded before this was known.
            Some(i) if now < self.0[i].until => return None,
            Some(i) => self.0.remove(i).again + 1,
            None if self.passes(of, now) => return Some((why, 0)),
            None => 0,
        };
        let wait = NOT_READ_FOR[again.min(NOT_READ_FOR.len() - 1)];
        if self.0.len() == SETS {
            self.0.remove(0);
        }
        self.0.push(Verdict { of: *of, why, until: now.saturating_add(wait), again });
        Some((why, wait))
    }

    /// Why the guides of `of` are not to be read for upscale `now`, if so.
    fn allow(&self, of: &Set, now: u64) -> Result<(), &'static str> {
        match self.0.iter().find(|v| v.of == *of && now < v.until) {
            Some(verdict) => Err(verdict.why),
            None => Ok(()),
        }
    }
}

static VERDICTS: Mutex<Verdicts> = Mutex::new(Verdicts(Vec::new(), Vec::new()));

fn verdicts() -> std::sync::MutexGuard<'static, Verdicts> {
    VERDICTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The guides of every G-buffer are looked at anew: turned on again, or the title made its
/// upscaler's context (its targets are others from then on, maybe at the same addresses).
pub(crate) fn try_again() {
    *verdicts() = Verdicts(Vec::new(), Vec::new());
}

/// Whether `of` was bound for the upscale that reads it, by the time its list is sent: every list
/// ahead of it is recorded by then, whatever thread did.
fn was_bound(sets: &[(Set, u64)], reading: &Targets) -> bool {
    sets.iter().any(|(set, at)| *set == reading.of && *at >= reading.upscale)
}

/// A list submitted now read a guide of `reading` in host layout `layout`. One no shader may read
/// it in, more than [`LET_PASS`] times in a row: Super Resolution for the next upscales of this
/// G-buffer ([`NOT_READ_FOR`]), but for those whose guides were copied in time. Not where the title had drawn none for the upscale: the
/// guides of the frame before were read then, which it had let go as it does.
pub(crate) fn was_read(reading: &Targets, layout: u32) {
    static SAID: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&layout) {
        said.push(layout);
        let undefined = layout == UNDEFINED;
        tracing::info!(
            layout = layout as i32,
            undefined,
            readable = use_of(layout) == Use::Ready,
            "DLSS Ray Reconstruction: a guide was read in this host layout (D3D12_BARRIER_LAYOUT; each said once)"
        );
    }
    drop(said);
    if use_of(layout) == Use::Lost && !was_bound(&SETS_BOUND.lock().unwrap_or_else(|e| e.into_inner()), reading) {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        static SAID_AT: AtomicU64 = AtomicU64::new(0);
        if let Some(guides) = count_said(&COUNT, &SAID_AT) {
            tracing::info!(guides, "DLSS Ray Reconstruction: read of a frame the title drew no G-buffer for, the last one's, let go");
        }
        return;
    }
    let found = verdicts().read(&reading.of, layout, super::next_upscale());
    if let Some((why, 0)) = found {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        static SAID_AT: AtomicU64 = AtomicU64::new(0);
        if let Some(guides) = count_said(&COUNT, &SAID_AT) {
            tracing::info!(
                guides,
                layout = layout as i32,
                "DLSS Ray Reconstruction: {why}; not more than {LET_PASS} upscales in a row: it goes on"
            );
        }
        return;
    }
    if let Some((why, wait)) = found {
        let upscales = if wait == u64::MAX { "all, until the title makes its targets anew".to_owned() } else { wait.to_string() };
        tracing::warn!(
            layout = layout as i32,
            upscales,
            reading = reading.upscale,
            guides = ?reading.of.slots,
            let_go = ?LET_GO.each_ref().map(|slot| slot.each_ref().map(|v| v.load(Relaxed))),
            "DLSS Ray Reconstruction: {why}; DLSS Super Resolution for this G-buffer's next upscales"
        );
    }
}

/// `LEONIDA_RR_GUIDE_COPY`: on unless `0` (also `off`, `false`, `no`).
fn copies_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_RR_GUIDE_COPY");
        tracing::info!(
            on,
            source = crate::perf_flags::source(set),
            "DLSS Ray Reconstruction: guide targets the title lets go ahead of the upscale copied first (LEONIDA_RR_GUIDE_COPY)"
        );
        on
    })
}

/// Whether a guide target let go now is still to be read: its G-buffer was bound ahead of the next
/// upscale (`bound_at`, `next`), and not of one already recorded.
fn too_soon(bound_at: u64, next: u64) -> bool {
    bound_at == next
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum CopyRefusal { Host, Dimension, Mips, Layers, Samples, Format, Width, Target }

impl CopyRefusal {
    fn bit(self) -> u32 { 1 << self as u32 }
    fn text(self) -> &'static str {
        match self {
            Self::Host => "host is unavailable",
            Self::Dimension => "dimension differs from TEXTURE2D",
            Self::Mips => "mip_levels differs from 1",
            Self::Layers => "array_layers differs from 1",
            Self::Samples => "samples differs from 1",
            Self::Format => "format differs from 27, 28, or 29",
            Self::Width => "width is outside 0..=u32::MAX",
            Self::Target => "copy target unavailable",
        }
    }
}

static COPY_REFUSALS_SAID: AtomicU32 = AtomicU32::new(0);

fn say_copy_refusal(
    said: &AtomicU32, why: CopyRefusal, slot: usize, resource: usize, desc: Option<&D3D12_RESOURCE_DESC>,
    bound_at: u64, next: u64,
) {
    became(slot, resource, why as u64 + 1);
    if !tracing::enabled!(tracing::Level::WARN) { return; }
    let bit = why.bit();
    if said.fetch_or(bit, Relaxed) & bit == 0 {
        tracing::warn!(
            reason = why.text(), slot, resource, dimension = ?desc.map(|d| d.Dimension.0),
            format = ?desc.map(|d| d.Format.0), width = ?desc.map(|d| d.Width),
            mip_levels = ?desc.map(|d| d.MipLevels), array_layers = ?desc.map(|d| d.DepthOrArraySize),
            samples = ?desc.map(|d| d.SampleDesc.Count),
            expected_dimension = 3, expected_formats = "27,28,29", expected_mip_levels = 1,
            expected_width_max = u32::MAX, expected_array_layers = 1, expected_samples = 1, bound_at, next,
            "DLSS Ray Reconstruction: guide copy not made"
        );
    }
}

/// [`too_soon`] of a G-buffer bound ahead of upscale `bound_at` ([`guide_slot`]), where ray reconstruction
/// is to read it. (Asked where [`keeps_guide_layout`] said no.)
pub(crate) fn let_go_too_soon(bound_at: u64) -> bool {
    too_soon(bound_at, super::next_upscale())
        && super::wanted()
        && crate::dlss::upscaler() == crate::dlss::DLSS
        && copies_on()
}

/// A guide copied ahead of the barrier that let it go.
struct Copied<T> {
    /// The upscale it was copied ahead of.
    at: u64,
    /// The title's resource it is of.
    resource: usize,
    of: T,
}

impl<T> Copied<T> {
    /// Whether it is what `resource` held for upscale `now`.
    fn stands_for(&self, resource: usize, now: u64) -> bool {
        self.at == now && self.resource == resource
    }
}

type CopiedGuides = [Option<Copied<Arc<Target>>>; 3];
static COPIED: Mutex<CopiedGuides> = Mutex::new([const { None }; 3]);
/// Their textures: one a guide for all frames, as the copy and the decode that reads it run on one
/// queue in the order the title sends them in.
static TEXTURES: [HeldTarget; 3] = [const { Mutex::new(None) }; 3];

fn copied() -> std::sync::MutexGuard<'static, CopiedGuides> {
    COPIED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The copies' textures go, once the lists that name them have run.
pub(super) fn release() {
    let old = std::mem::take(&mut *copied());
    drop(old);
    for texture in &TEXTURES {
        let old = texture.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(old);
    }
}

/// The title's next barrier on `list` takes guide `slot` (`resource`, with host texture `texture`)
/// out of host layout `layout` and lets it go, and the upscale that reads it is still to come: its
/// texels are copied ahead of that barrier.
pub(crate) fn copy_let_go(list: &HostList, slot: usize, resource: usize, texture: &Arc<HostTexture>, layout: u32) {
    let Some(host) = crate::host::host() else {
        say_copy_refusal(&COPY_REFUSALS_SAID, CopyRefusal::Host, slot, resource, None, BOUND_AT.load(Relaxed), super::next_upscale());
        return;
    };
    // SAFETY: a live texture's description.
    let desc = unsafe { texture.texture.GetDesc() };
    let why = if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D { Some(CopyRefusal::Dimension) }
        else if desc.MipLevels != 1 { Some(CopyRefusal::Mips) }
        else if desc.DepthOrArraySize != 1 { Some(CopyRefusal::Layers) }
        else if desc.SampleDesc.Count != 1 { Some(CopyRefusal::Samples) }
        else if !matches!(desc.Format, DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB) { Some(CopyRefusal::Format) }
        else { None };
    let Ok(width) = u32::try_from(desc.Width) else {
        say_copy_refusal(&COPY_REFUSALS_SAID, CopyRefusal::Width, slot, resource, Some(&desc), BOUND_AT.load(Relaxed), super::next_upscale());
        return;
    };
    if let Some(why) = why {
        say_copy_refusal(&COPY_REFUSALS_SAID, why, slot, resource, Some(&desc), BOUND_AT.load(Relaxed), super::next_upscale());
        return;
    }
    // (Of no kind of colour: the decode's view says which, as it does of the title's.)
    let kind = Kind { size: [width, desc.Height], format: DXGI_FORMAT_R8G8B8A8_TYPELESS };
    let Some(ours) = hit::target(&TEXTURES[slot], &host.device, kind, D3D12_RESOURCE_FLAG_NONE) else {
        say_copy_refusal(&COPY_REFUSALS_SAID, CopyRefusal::Target, slot, resource, Some(&desc), BOUND_AT.load(Relaxed), super::next_upscale());
        return;
    };
    list.hold(Box::new(ours.clone()));
    list.hold(Box::new(texture.clone()));
    record_copy(&list.list, &ours.texture, &texture.texture, layout);
    let at = super::next_upscale();
    copied()[slot] = Some(Copied { at, resource, of: ours });
    became(slot, resource, WAS_COPIED);
    if_never_sent(list, move || {
        copied()[slot].take_if(|c| c.stands_for(resource, at));
    });
    static COUNT: AtomicU64 = AtomicU64::new(0);
    static SAID_AT: AtomicU64 = AtomicU64::new(0);
    if let Some(copies) = count_said(&COUNT, &SAID_AT) {
        tracing::info!(
            slot,
            copies,
            "DLSS Ray Reconstruction: the title let a guide target go before the guides were read; copied first (LEONIDA_RR_GUIDE_COPY=0 turns this off)"
        );
    }
}

/// The copy itself, of `theirs` in host layout `layout` into `ours` in the state it rests in.
fn record_copy(list: &Recorder, ours: &ID3D12Resource, theirs: &ID3D12Resource, layout: u32) {
    use super::decode::READ;
    use crate::barriers::{ACCESS_COPY_SOURCE, WHOLE, around, record_textures};
    let [to, back] = around(theirs, WHOLE, layout, ACCESS_COPY_SOURCE);
    let whole = super::water::whole;
    // SAFETY: an open list; both textures live (the list holds them), of one size and one family of
    // formats; the title's goes from the layout its barrier says it is in to a copy source and
    // back, ours from its rest to a copy destination and back.
    unsafe {
        list.ResourceBarrier(&[crate::host::transition(ours, READ, D3D12_RESOURCE_STATE_COPY_DEST)]);
        record_textures(list, std::slice::from_ref(&to));
        list.CopyTextureRegion(&whole(ours), 0, 0, 0, &whole(theirs), None);
        record_textures(list, std::slice::from_ref(&back));
        list.ResourceBarrier(&[crate::host::transition(ours, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
    }
}

/// A G-buffer bound lately, for who has no lock: the title resources of its guide slots (0: none),
/// and the upscale it was last bound ahead of.
struct Shown {
    targets: [AtomicUsize; 3],
    at: AtomicU64,
}

/// Those of [`SETS_BOUND`] bound in the last [`FRESH_FRAMES`] upscales, read by every texture barrier
/// entry that lets one go ([`guide_slot`]). All of them and not the last one alone: the title records
/// on several threads, and may have bound the next frame's G-buffer when the barrier that lets this
/// frame's go is recorded. That one was then let go like any other texture, ahead of the upscale that
/// read it.
static SHOWN: [Shown; SETS] =
    [const { Shown { targets: [const { AtomicUsize::new(0) }; 3], at: AtomicU64::new(0) } }; SETS];

/// Shows `sets` in `shown`, as of upscale `now`.
fn show(shown: &[Shown; SETS], sets: &[(Set, u64)], now: u64) {
    let mut fresh = sets.iter().filter(|(_, at)| now.saturating_sub(*at) <= FRESH_FRAMES);
    for row in shown {
        let (slots, at) = fresh.next().map_or(([0; 3], 0), |(set, at)| (set.slots, *at));
        row.at.store(at, Relaxed);
        for (target, resource) in row.targets.iter().zip(slots) {
            target.store(resource, Relaxed);
        }
    }
}

/// The guide slot (0 albedo, 1 normals, 2 specular) title resource `resource` is in, in a G-buffer
/// bound lately, while binds are watched; and the upscale that one was last bound ahead of.
pub(crate) fn guide_slot(resource: usize) -> Option<(usize, u64)> {
    if resource == 0 || !watching() {
        return None;
    }
    let (slot, at) = slot_in(&SHOWN, resource)?;
    for (kept, now) in LET_GO[slot].iter().zip([resource as u64, at, super::next_upscale(), 0]) {
        kept.store(now, Relaxed);
    }
    Some((slot, at))
}

/// The last barrier that let each guide slot go: its title resource, the upscale it was bound ahead of and the
/// next one then (a copy is made only where these two are the same), and what became of it: 0 nothing, a [`CopyRefusal`]
/// from 1, or [`WAS_COPIED`] or [`WAS_KEPT`]. Said where ray reconstruction loses a guide.
static LET_GO: [[AtomicU64; 4]; 3] = [const { [const { AtomicU64::new(0) }; 4] }; 3];
const WAS_COPIED: u64 = 100;
const WAS_KEPT: u64 = 200;

/// Notes what became of `resource`, unless another was let go from its slot since.
fn became(slot: usize, resource: usize, what: u64) {
    if LET_GO[slot][0].load(Relaxed) == resource as u64 {
        LET_GO[slot][3].store(what, Relaxed);
    }
}

fn slot_in(shown: &[Shown; SETS], resource: usize) -> Option<(usize, u64)> {
    shown.iter().find_map(|row| {
        let slot = row.targets.iter().position(|target| target.load(Relaxed) == resource)?;
        Some((slot, row.at.load(Relaxed)))
    })
}

/// The undefined layout of a texture barrier entry, and its discard flag.
const UNDEFINED: u32 = u32::MAX;
const DISCARD: u32 = 1;

/// Whether a title texture barrier entry (`layout` before and after, its
/// `flags`) that takes a guide target out of use is given to the host as
/// leaving the texture where a shader reads it (its layout, or a readable one
/// out of a target's: `crate::barriers`).
///
/// The guide decode (`super::decode`) reads these targets at the title's
/// upscaler dispatch, after the title's own passes are done with them. Where
/// the title takes one to the undefined layout before that dispatch, the
/// texture may lose what it holds (a driver may drop its compression data)
/// and ray reconstruction is guided by what is left. Kept only where nothing else can have written the memory since:
/// no discard flag, out of a defined layout, and a texture with memory of
/// its own (not in the alias pool's heap, `pooled`, nor placed over
/// another, `aliased`).
pub(crate) fn keeps_guide_layout(layout: [u32; 2], flags: u32, pooled: bool, aliased: bool) -> bool {
    layout[0] != UNDEFINED && layout[1] == UNDEFINED && flags & DISCARD == 0 && !pooled && !aliased && switch_on()
}

/// `LEONIDA_RR_GUIDE_LAYOUT`: on unless `0` (also `off`, `false`, `no`).
fn switch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_RR_GUIDE_LAYOUT");
        tracing::info!(
            on,
            source = crate::perf_flags::source(set),
            "DLSS Ray Reconstruction: guide targets kept in their layout when the title lets them go (LEONIDA_RR_GUIDE_LAYOUT)"
        );
        on
    })
}

/// Counts one more in `count`; at most once a minute by `said_at`, how many since the last time.
fn count_said(count: &AtomicU64, said_at: &AtomicU64) -> Option<u64> {
    let n = count.fetch_add(1, Relaxed) + 1;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    // From 1: 0 stands for never said.
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
    let last = said_at.load(Relaxed);
    (said_now(last, now) && said_at.compare_exchange(last, now, Relaxed, Relaxed).is_ok()).then(|| {
        count.fetch_sub(n, Relaxed);
        n
    })
}

/// A guide target's entry was kept ([`keeps_guide_layout`]): counted, and
/// said at most once a minute with the count since the last line.
pub(crate) fn guide_layout_kept(slot: usize) {
    LET_GO[slot][3].store(WAS_KEPT, Relaxed);
    static KEPT: AtomicU64 = AtomicU64::new(0);
    static SAID_AT: AtomicU64 = AtomicU64::new(0);
    if let Some(kept) = count_said(&KEPT, &SAID_AT) {
        tracing::info!(
            slot,
            kept,
            "DLSS Ray Reconstruction: the title let a guide target go before the guides were read; kept in its layout (LEONIDA_RR_GUIDE_LAYOUT=0 turns this off)"
        );
    }
}

/// Whether a line last said at second `last` (0: never) is said again at
/// second `now`: the first time, then at most once a minute.
pub(super) fn said_now(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= 60
}

/// Whether a G-buffer seen at frame `seen` of `size` can guide a `render`
/// frame at frame `now`.
fn usable(seen: u64, now: u64, size: [u32; 2], render: [u32; 2]) -> Result<(), &'static str> {
    if now.saturating_sub(seen) > FRESH_FRAMES {
        return Err("no G-buffer bound in the last frames");
    }
    if size[0] < render[0] || size[1] < render[1] {
        return Err("the G-buffer is smaller than the scene");
    }
    Ok(())
}

/// Whether each guide's texture covers the render rectangle.
pub(crate) fn guides_cover(sizes: [Option<[u64; 2]>; 3], render: [u32; 2]) -> bool {
    sizes.into_iter().all(|s| s.is_some_and(|[w, h]| w >= u64::from(render[0]) && h >= u64::from(render[1])))
}

/// The G-buffer targets the guides come from.
pub(crate) struct Guides {
    /// Title resources: albedo, normals with smoothness, specular.
    targets: [This; 3],
    /// Our copies of those the title let go ahead of this upscale, read in their place.
    copies: [Option<Arc<Target>>; 3],
    /// The albedo target was bound sRGB.
    pub(crate) albedo_srgb: bool,
    reading: Targets,
    /// The title bound none for this upscale nor for the one before.
    of_before: bool,
}

impl Guides {
    /// Guide `slot` for a list that reads it next: our copy, else the title's host texture.
    pub(crate) fn texture(&self, list: &HostList, slot: usize) -> Option<ID3D12Resource> {
        match &self.copies[slot] {
            Some(copy) => {
                list.hold(Box::new(copy.clone()));
                Some(copy.texture.clone())
            }
            None => crate::dlss::input_resource(list, self.targets[slot]).cloned(),
        }
    }

    /// The barriers that take the guides to a layout the decode reads them in, and back, for a list
    /// that reads them next. By the list's own barriers where they name a guide; one they do not
    /// name is looked at when the list is submitted ([`was_read`]), and is taken as readable, as
    /// the title's other inputs of its upscaler are. One of frames before that the lists sent so
    /// far let go is not: nothing brings it back.
    pub(crate) fn made_readable(&self, list: &crate::host::HostList) -> Result<[Vec<crate::barriers::Texture>; 2], &'static str> {
        let (mut there, mut back) = (Vec::new(), Vec::new());
        for (&target, _) in self.targets.iter().zip(&self.copies).filter(|(_, copied)| copied.is_none()) {
            let copy = crate::resource::host_copy(target).ok_or("a G-buffer guide has no host copy")?;
            let Some(layout) = list.layout_of_its_own(&copy) else {
                if self.of_before && list.layout_of_now(&copy, 0) == Some(UNDEFINED) {
                    return Err(OF_BEFORE);
                }
                list.reads_guide(copy, self.reading);
                continue;
            };
            match use_of(layout) {
                Use::Ready => {}
                Use::Lost => return Err(LOST),
                Use::Move => {
                    use crate::barriers::{ACCESS_SHADER_RESOURCE, WHOLE, around};
                    let [to, from] = around(&copy.texture, WHOLE, layout, ACCESS_SHADER_RESOURCE);
                    there.push(to);
                    back.push(from);
                    list.hold(Box::new(copy));
                }
            }
        }
        Ok([there, back])
    }
}

/// The guides for upscale `now` of a `render`-sized frame, or why there are none.
pub(crate) fn guides(render: [u32; 2], now: u64) -> Result<Guides, &'static str> {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.as_ref().ok_or("no G-buffer bound yet")?;
    usable(seen.frame, crate::frame::current(), seen.size, render)?;
    let targets = seen.slots.map(|s| s as This);
    // The title may have let a target go since it was seen.
    if targets.iter().any(|&t| !crate::resource::is_resource(t)) {
        return Err("a G-buffer target is gone");
    }
    let of = Set { slots: seen.slots, size: seen.size };
    let copies = {
        let copied = copied();
        std::array::from_fn(|i| copied[i].as_ref().filter(|c| c.stands_for(seen.slots[i], now)).map(|c| c.of.clone()))
    };
    if copies.iter().any(Option::is_none) {
        verdicts().allow(&of, now)?;
    }
    // (One upscale of room: the list that binds it may be recorded behind the one that reads it.)
    let of_before = BOUND_AT.load(Relaxed) + 1 < now;
    Ok(Guides { targets, copies, albedo_srgb: seen.albedo_srgb, reading: Targets { of, upscale: now }, of_before })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn captured_info(run: impl FnOnce()) -> String {
        use std::io::Write;
        #[derive(Clone)]
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let output = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .with_writer({
                let output = output.clone();
                move || Capture(output.clone())
            })
            .finish();
        tracing::subscriber::with_default(subscriber, run);
        String::from_utf8(output.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn a_guide_copy_refusal_warns_once_with_observed_and_expected_values() {
        use std::io::Write;
        #[derive(Clone)]
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
        }
        let output = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt().with_max_level(tracing::Level::WARN)
            .with_ansi(false).with_writer({ let output = output.clone(); move || Capture(output.clone()) }).finish();
        let said = AtomicU32::new(0);
        LET_GO[1][0].store(42, Relaxed);
        let desc = D3D12_RESOURCE_DESC { Format: DXGI_FORMAT_R8G8B8A8_UNORM, MipLevels: 2, DepthOrArraySize: 1, ..Default::default() };
        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..2 { say_copy_refusal(&said, CopyRefusal::Mips, 1, 42, Some(&desc), 7, 8); }
        });
        let output = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert_eq!(output.matches("guide copy not made").count(), 1, "{output}");
        became(1, 43, WAS_COPIED);
        assert_eq!(LET_GO[1][3].load(Relaxed), CopyRefusal::Mips as u64 + 1, "another resource's end is not this one's");
        assert!(output.contains("mip_levels=Some(2)") && output.contains("mip_levels differs from 1"), "{output}");
    }

    #[test]
    fn the_gbuffer_is_found_by_its_formats() {
        let mut f = [29, 28, 28, 28, 34, 28, 0, 0, 1];
        assert!(is_gbuffer(&f));
        f[0] = 28;
        assert!(is_gbuffer(&f));
        // No depth, a seventh target, motion vectors elsewhere, no RG16F, the lit scene: not it.
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 0, 0, 0]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 28, 0, 1]));
        assert!(!is_gbuffer(&[28, 28, 28, 28, 28, 34, 0, 0, 1]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 28, 28, 0, 0, 1]));
        assert!(!is_gbuffer(&[10, 42, 0, 0, 0, 0, 0, 0, 1]));
    }

    #[test]
    fn a_real_gbuffer_is_not_a_near_miss_but_a_one_format_change_is() {
        let gbuffer = [29, 28, 28, 28, 34, 28, 0, 0, 1];
        assert!(!near_gbuffer(&gbuffer));
        assert!(!near_gbuffer(&[28, 28, 28, 28, 34, 28, 0, 0, 1]));
        assert!(!near_gbuffer(&[29, 28, 28, 28, 28, 28, 0, 0, 1]));
        assert!(!near_gbuffer(&[10, 42, 0, 0, 0, 0, 0, 0, 1]));
        assert!(!near_gbuffer(&[29, 28, 28, 28, 34, 28, 28, 0, 1]));
        let mut one_format_changed = gbuffer;
        one_format_changed[2] = 42;
        assert!(near_gbuffer(&one_format_changed));
    }

    #[test]
    fn normal_gbuffer_and_ordinary_passes_are_silent() {
        let gbuffer = [29, 28, 28, 28, 34, 28, 0, 0, 1];
        let rejected_said = AtomicBool::new(false);
        let output = captured_info(|| {
            if near_gbuffer(&gbuffer) {
                say_almost_gbuffer_rejected_with(&rejected_said, &gbuffer);
            }
            for ordinary in [
                [29, 28, 28, 28, 28, 28, 0, 0, 1],
                [10, 42, 0, 0, 0, 0, 0, 0, 1],
                [29, 28, 28, 28, 34, 28, 28, 0, 1],
            ] {
                if near_gbuffer(&ordinary) {
                    say_almost_gbuffer_rejected_with(&rejected_said, &ordinary);
                }
            }
        });
        assert!(output.is_empty(), "{output}");
        assert!(!rejected_said.load(Relaxed));
    }

    #[test]
    fn a_near_gbuffer_is_said_once_by_the_bind_itself() {
        let _held = WATCH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut miss = [29, 28, 28, 28, 34, 28, 0, 0, 1];
        miss[2] = 42;
        let binds = || (0..3).for_each(|_| targets_bound(&miss, &[0; 8]));
        watch(false);
        let unwatched = captured_info(binds);
        watch(true);
        let watched = captured_info(binds);
        watch(false);
        assert!(unwatched.is_empty(), "{unwatched}");
        assert_eq!(watched.matches("near-G-buffer target rejected").count(), 1, "{watched}");
    }

    #[test]
    fn a_gbuffer_guides_while_fresh_and_large_enough() {
        assert!(usable(100, 100, [1707, 960], [1707, 960]).is_ok());
        assert!(usable(100, 100 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_ok());
        assert!(usable(100, 101 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_err());
        assert!(usable(100, 100, [1280, 720], [1707, 960]).is_err());
    }

    #[test]
    fn only_a_guide_with_memory_of_its_own_keeps_its_layout_when_let_go() {
        let undefined = u32::MAX;
        // Shader resource or render target, to the undefined layout: kept.
        assert!(keeps_guide_layout([6, undefined], 0, false, false));
        assert!(keeps_guide_layout([2, undefined], 0, false, false));
        // With the discard flag, in the alias pool, placed over another: not.
        assert!(!keeps_guide_layout([6, undefined], 1, false, false));
        assert!(!keeps_guide_layout([6, undefined], 0, true, false));
        assert!(!keeps_guide_layout([6, undefined], 0, false, true));
        // Out of the undefined layout, or to a defined one: not.
        assert!(!keeps_guide_layout([undefined, undefined], 0, false, false));
        assert!(!keeps_guide_layout([undefined, 2], 0, false, false));
        assert!(!keeps_guide_layout([2, 6], 0, false, false));
    }

    #[test]
    fn each_layout_of_a_guide_is_read_moved_or_left() {
        // COMMON, GENERIC_READ, SHADER_RESOURCE and the direct queue's of these.
        for layout in [0, 1, 6, 18, 19, 21] {
            assert_eq!(use_of(layout), Use::Ready, "{layout}");
        }
        // Targets, unordered access, copies and resolves: their texels are there.
        for layout in [2, 3, 7, 8, 9, 10] {
            assert_eq!(use_of(layout), Use::Move, "{layout}");
        }
        assert_eq!(use_of(UNDEFINED), Use::Lost);
    }

    const SET: Set = Set { slots: [0x10, 0x20, 0x30], size: [2560, 1440] };

    #[test]
    fn a_gbuffer_read_undefined_is_left_a_while_and_then_tried_again() {
        let mut verdicts = known_so();
        assert_eq!(verdicts.read(&SET, 6, 10), None);
        assert_eq!(verdicts.allow(&SET, 10), Ok(()), "readable");
        assert_eq!(verdicts.read(&SET, UNDEFINED, 10), Some((LOST, 64)));
        // Its other guides, and the frames recorded before it was known, change nothing.
        assert_eq!(verdicts.read(&SET, UNDEFINED, 10), None);
        assert_eq!(verdicts.read(&SET, 2, 12), None);
        assert_eq!(verdicts.read(&SET, 6, 12), None);
        assert_eq!((verdicts.allow(&SET, 73), verdicts.allow(&SET, 74)), (Err(LOST), Ok(())));
        // The title's other set of targets is another matter.
        assert_eq!(verdicts.allow(&Set { size: [1920, 1080], ..SET }, 11), Ok(()));
        // Again and again: longer each time, then for good.
        assert_eq!(verdicts.read(&SET, 2, 74), Some((NOT_READABLE, 256)));
        assert_eq!(verdicts.read(&SET, UNDEFINED, 330), Some((LOST, 1024)));
        assert_eq!(verdicts.read(&SET, UNDEFINED, 1354), Some((LOST, u64::MAX)));
        assert_eq!(verdicts.allow(&SET, u64::MAX - 1), Err(LOST));
    }

    #[test]
    fn a_gbuffer_that_is_readable_again_starts_over() {
        let mut verdicts = known_so();
        verdicts.read(&SET, UNDEFINED, 10);
        verdicts.read(&SET, 6, 74);
        assert_eq!(verdicts.read(&SET, UNDEFINED, 80), Some((LOST, 256)), "too soon to tell");
        verdicts.read(&SET, 6, 336 + 64);
        assert_eq!(verdicts.0.len(), 1);
        verdicts.read(&SET, 6, 336 + 65);
        assert_eq!(verdicts.read(&SET, UNDEFINED, 5000), Some((LOST, 0)), "a frame like no other, minutes later");
        // More sets than the title has: the oldest leaves.
        for i in 0..20 {
            for now in 5000..5003 {
                verdicts.read(&Set { slots: [i, 1, 1], ..SET }, UNDEFINED, now);
            }
        }
        assert_eq!(verdicts.0.len(), SETS);
    }

    /// [`Verdicts`] that let nothing more pass for [`SET`].
    fn known_so() -> Verdicts {
        Verdicts(Vec::new(), vec![Passed { of: SET, at: 9, times: LET_PASS }])
    }

    /// A guide let go once, or for two pictures, is no reason for another upscaler: it is found behind
    /// the picture, and the next one has its own.
    #[test]
    fn a_guide_let_go_once_changes_nothing() {
        let mut verdicts = Verdicts(Vec::new(), Vec::new());
        assert_eq!(verdicts.read(&SET, UNDEFINED, 10), Some((LOST, 0)));
        assert_eq!(verdicts.read(&SET, UNDEFINED, 10), Some((LOST, 0)), "another guide of the same picture");
        assert_eq!(verdicts.allow(&SET, 11), Ok(()));
        // The title's two G-buffers in turn: every other upscale is this one's.
        assert_eq!(verdicts.read(&SET, UNDEFINED, 12), Some((LOST, 0)));
        assert_eq!(verdicts.read(&SET, UNDEFINED, 14), Some((LOST, 64)), "it lasts");
        assert_eq!(verdicts.allow(&SET, 15), Err(LOST));
        // Now and then is not in a row.
        let mut verdicts = Verdicts(Vec::new(), Vec::new());
        for now in (10..2000).step_by(1 + IN_A_ROW as usize) {
            assert_eq!(verdicts.read(&SET, UNDEFINED, now), Some((LOST, 0)), "{now}");
        }
    }

    /// The next frame's G-buffer is bound on one thread before the barrier that lets this frame's go is
    /// recorded on another: both are known, each with its own upscale.
    #[test]
    fn the_guides_of_the_frame_before_are_known_behind_the_next_one_s_binding() {
        let shown = [const { Shown { targets: [const { AtomicUsize::new(0) }; 3], at: AtomicU64::new(0) } }; SETS];
        let other = Set { slots: [0x40, 0x50, 0x60], ..SET };
        let mut sets = Vec::new();
        bound(&mut sets, SET, 7);
        show(&shown, &sets, 7);
        bound(&mut sets, other, 8);
        show(&shown, &sets, 8);
        assert_eq!((slot_in(&shown, 0x20), slot_in(&shown, 0x60)), (Some((1, 7)), Some((2, 8))));
        assert_eq!(slot_in(&shown, 0x70), None);
        // Copied for the upscale to come alone, and not once more behind its own.
        assert!(too_soon(8, 8) && !too_soon(7, 8));
        // One the title has not bound for a while says nothing any more.
        bound(&mut sets, other, 8 + FRESH_FRAMES);
        show(&shown, &sets, 8 + FRESH_FRAMES);
        assert_eq!((slot_in(&shown, 0x20), slot_in(&shown, 0x60)), (None, Some((2, 8 + FRESH_FRAMES))));
        show(&shown, &[], 0);
        assert_eq!(slot_in(&shown, 0x60), None);
    }

    #[test]
    fn a_frame_without_a_gbuffer_says_nothing_of_the_last_one_s_targets() {
        let other = Set { slots: [1, 2, 3], ..SET };
        let mut sets = Vec::new();
        bound(&mut sets, SET, 7);
        bound(&mut sets, other, 8);
        let at = |upscale| Targets { of: SET, upscale };
        assert!(was_bound(&sets, &at(7)));
        assert!(was_bound(&sets, &at(6)), "recorded behind the list that reads it");
        assert!(!was_bound(&sets, &at(8)), "the other set was bound for that one");
        bound(&mut sets, SET, 8);
        assert!(was_bound(&sets, &at(8)) && sets.len() == 2);
        for i in 0..20 {
            bound(&mut sets, Set { slots: [i; 3], ..SET }, 9);
        }
        assert_eq!(sets.len(), SETS);
        assert!(!was_bound(&sets, &at(8)), "the oldest left");
    }

    #[test]
    fn a_copy_stands_for_its_own_target_and_upscale_alone() {
        let copy = Copied { at: 7, resource: 0x20, of: () };
        assert!(copy.stands_for(0x20, 7));
        assert!(!copy.stands_for(0x20, 8), "the next upscale has its own");
        assert!(!copy.stands_for(0x20, 6));
        assert!(!copy.stands_for(0x30, 7), "the title's other set");
    }

    /// The title's target in each layout it may be let go out of: the copy has its texels though it
    /// is written over right behind it, as its memory is, and the target is in its layout again.
    #[test]
    fn on_the_software_adapter_a_copy_keeps_the_texels_of_a_target_let_go() {
        use super::super::software::warp;
        use windows::core::Interface;
        const SIZE: [u32; 2] = [32, 16];
        let texels = |of: u8| (0..SIZE[0] * SIZE[1]).flat_map(|i| [i as u8, of, (i >> 8) as u8, 255]).collect::<Vec<u8>>();
        const SHADER_RESOURCE: u32 = 6;
        // With GENERIC_READ, COMMON and COPY_DEST, whose texels are there as a target's are.
        for layout in [SHADER_RESOURCE, 1, 0, 8] {
            let Some(mut gpu) = warp() else {
                eprintln!("no WARP adapter: not tested");
                return;
            };
            let Ok(list7) = gpu.list.cast::<ID3D12GraphicsCommandList7>() else {
                eprintln!("no enhanced barriers on the WARP adapter: not tested");
                return;
            };
            let theirs = gpu.input(SIZE, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &texels(1));
            let other = gpu.input(SIZE, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &texels(2));
            let kind = Kind { size: SIZE, format: DXGI_FORMAT_R8G8B8A8_TYPELESS };
            let ours = hit::texture(&gpu.device, kind, D3D12_RESOURCE_FLAG_NONE, super::super::decode::READ).unwrap();
            let list = Recorder::new(gpu.list.clone(), list7);
            use crate::barriers::{ACCESS_COPY_DEST, WHOLE, around, record_textures};
            // From one layout to another, by way of a copy's.
            let taken = |from: u32, to: u32| {
                let ([out, _], [_, into]) =
                    (around(&theirs, WHOLE, from, ACCESS_COPY_DEST), around(&theirs, WHOLE, to, ACCESS_COPY_DEST));
                record_textures(&list, std::slice::from_ref(&out));
                record_textures(&list, std::slice::from_ref(&into));
            };
            taken(SHADER_RESOURCE, layout);
            record_copy(&list, &ours, &theirs, layout);
            let [to, back] = around(&theirs, WHOLE, layout, ACCESS_COPY_DEST);
            record_textures(&list, std::slice::from_ref(&to));
            // SAFETY: an open list of ours; live textures of one size.
            unsafe {
                let moved = |a, b| list.ResourceBarrier(&[crate::host::transition(&other, a, b)]);
                moved(super::super::decode::READ, D3D12_RESOURCE_STATE_COPY_SOURCE);
                list.CopyTextureRegion(&super::super::water::whole(&theirs), 0, 0, 0, &super::super::water::whole(&other), None);
            }
            record_textures(&list, std::slice::from_ref(&back));
            taken(layout, SHADER_RESOURCE);
            drop(list);
            let [kept, after] = gpu.bytes([(&ours, super::super::decode::READ), (&theirs, super::super::decode::READ)], SIZE, 4);
            assert_eq!(kept, texels(1), "layout {layout}");
            assert_eq!(after, texels(2), "layout {layout}: its memory is another's");
        }
    }

    #[test]
    fn a_guide_is_let_go_too_soon_only_between_its_binding_and_the_upscale() {
        let bound_at = super::super::next_upscale();
        assert!(too_soon(bound_at, super::super::next_upscale()), "the upscale is still to come");
        assert_eq!(super::super::begin_upscale(), bound_at, "it is the one the G-buffer was bound ahead of");
        assert!(!too_soon(bound_at, super::super::next_upscale()), "it is recorded: what the title does behind it is no concern");
        assert!(!too_soon(0, super::super::next_upscale()), "no G-buffer");
        assert!(!let_go_too_soon(super::super::next_upscale()), "nor where ray reconstruction is not asked for");
    }

    #[test]
    fn guide_slots_follow_the_gbuffer_kept_while_watched() {
        let _held = WATCH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        show(&SHOWN, &[(Set { slots: [0x1000, 0x2000, 0x3000], ..SET }, 5)], 5);
        watch(false);
        assert_eq!(guide_slot(0x2000), None, "not watched: no guide");
        watch(true);
        assert_eq!(guide_slot(0x1000), Some((0, 5)));
        assert_eq!(guide_slot(0x3000), Some((2, 5)));
        assert_eq!(guide_slot(0x4000), None);
        assert_eq!(guide_slot(0), None);
        clear();
        assert_eq!(guide_slot(0x1000), None, "cleared: no guide");
        watch(false);
    }

    #[test]
    fn the_kept_line_is_said_first_then_once_a_minute() {
        assert!(said_now(0, 1));
        assert!(!said_now(10, 69));
        assert!(said_now(10, 70));
        assert!(!said_now(70, 70));
    }

    #[test]
    fn every_guide_covers_both_sides() {
        let render = [2560, 1440];
        let full = Some([2560, 1440]);
        assert!(guides_cover([full; 3], render));
        assert!(!guides_cover([full, Some([2559, 1440]), full], render));
        assert!(!guides_cover([full, full, Some([2560, 1439])], render));
        assert!(!guides_cover([full, full, None], render));
    }
}
