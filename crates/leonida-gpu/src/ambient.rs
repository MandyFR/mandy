//! With ray tracing off (`crate::rtmode`), an estimate of the light the title's rays would have found.
//!
//! The title lights what no lamp and no sun reaches by rays alone. Where they find nothing it is left with the sky's light
//! outdoors, black rooms, a veil of sky in the air of a room, white specks on dust, and the sky on every shiny floor. Right
//! behind six of its programs, passes of ours put an estimate in the place of what those rays gave:
//! - **the light the visible surfaces send out**, which the title keeps for itself ([`Role::Radiance`]), is taken in 64x36
//!   cells, each put where its light is, with a slow mean of the last seconds;
//! - **the indirect light** ([`Role::Resolve`]): every point of the picture gets the mean of the cells, each by the share of
//!   its surroundings it covers, by its facing, shaded in creases;
//! - **the air, and particles and glass** ([`Role::Air`], [`Role::Glass`]) get no more than the light around them;
//! - **the reflections whose rays found nothing** ([`Role::Reflections`]) get the light around, no brighter than the sky
//!   they had. What the screen shows is reflected as before;
//! - **the light the title measures at a few places** ([`Role::Measured`]), by which it lights a phone's screen and turns
//!   lamps on, is no less than so many times the light around, by the hour of its day ([`part_measured`]).
//!
//! What it is not: what is off the screen lights nothing, no one bounce is followed, and a mirror stays a picture of the sky.
//!
//! The programs are known by their hash, as everywhere in the layer, and where each has its images was read in the title's
//! programs (the resolve's in `shaders/replace/screen_probes_resolve.hlsli`) or is as other ports measured it. Where one is
//! not as known, that part stays as the title has it, and the log says so once.
//!
//! Nothing here is made, asked or recorded with ray tracing on: one relaxed load a dispatch. Off, two buffers of 6.6 MB
//! on the card in all, and the passes, made on a thread of their own. `LEONIDA_RT_ESTIMATE` is the share of the estimate the
//! indirect light gets (0.8), `0`: the title's picture without rays, as it is.
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::descriptor::View;
use crate::host::HostList;
use crate::object::This;
use crate::resource::HostTexture;
use crate::rr::decode::{self, Pass};

mod hour;
pub(crate) use hour::said as time_of_day;
pub use hour::title_clock_at;

/// The title's programs a pass follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// Keeps the light the visible surfaces send out.
    Radiance,
    /// Resolves the indirect light of its probes over the frames: six programs.
    Resolve,
    /// Adds the lamps' light to what the air scatters: the last that writes that volume.
    Air,
    /// Filters the light particles and see-through surfaces get, a volume too: the last that writes it.
    Glass,
    /// Gives the reflections' rays that found nothing the sky.
    Reflections,
    /// Measures the light at places of the title's choosing.
    Measured,
}

const ROLES: [Role; 6] = [Role::Radiance, Role::Resolve, Role::Air, Role::Glass, Role::Reflections, Role::Measured];

const PROGRAMS: [(&str, Role); 11] = [
    ("e6d8226a6870f577", Role::Radiance),
    ("2fc5d11ece80c884", Role::Resolve),
    ("34fb51b8a0312e82", Role::Resolve),
    ("5053352ac4370ca1", Role::Resolve),
    ("2bed88a03a2f5558", Role::Resolve),
    ("cf76630573822d04", Role::Resolve),
    ("3b4f6eb5edb79848", Role::Resolve),
    ("b7de1a805fbbac3c", Role::Air),
    ("0b922bb75dab88ed", Role::Glass),
    ("06bb6e728c7c99bf", Role::Reflections),
    ("b957ea3d24638c72", Role::Measured),
];

impl Role {
    pub(crate) fn of(hash: &str) -> Option<Role> {
        PROGRAMS.iter().find(|p| p.0 == hash).map(|p| p.1)
    }
}

/// Views of the title's: a root table, and the dwords into it.
type Place = (usize, u64);
/// Where the light of the surfaces is, that of the air and that of particles and glass; the reflections' of rays that found
/// nothing.
const RADIANCE: Place = (1, 16);
const AIR: Place = (1, 32);
const GLASS: Place = (1, 24);
const REFLECTED: Place = (1, 104);
/// The buffer of the light measured at places, how many of them there are being the program's first root constant.
pub(crate) const MEASURED: Place = (1, 24);
/// The resolve's depth, and its two outputs: its light packed in 32 bits, or as it is.
const DEPTH: Place = (0, 688);
const RESOLVED: [Place; 2] = [(1, 184), (1, 176)];
/// The resolve's constants, which say which of the two it writes, and how many of their bytes are read.
pub(crate) const FRAME: (Place, u32) = ((1, 224), 48);

/// The reflections' program is run for the scene, for glass, then for water, by its first root constant: water keeps the
/// sky.
const LAYERS: std::ops::RangeInclusive<u32> = 0..=1;

/// The share of the estimate, of `LEONIDA_RT_ESTIMATE`: none for 0 or off.
fn share_of(value: Option<&str>) -> Option<f32> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Some(SHARE) };
    match value.parse::<f32>() {
        Ok(share) if share.is_finite() => (share > 0.0).then_some(share.min(4.0)),
        _ => leonida_core::switch::value_on("LEONIDA_RT_ESTIMATE", Some(value.as_ref())).then_some(SHARE),
    }
}

const SHARE: f32 = 0.8;
/// The most of the light around a reflection may have.
const REFLECTED_SHARE: f32 = 0.5;

/// The bytes of one place's light, and by how much more than the light around it is lit: with less a phone's screen is dark.
const MEASURED_BYTES: u64 = 56;
const MEASURED_TIMES: f32 = 3.0;
/// The part of the light around that such a place has at night. Not all of it: lamps of the title go by the same places, and
/// are off where it is light. The light around is the picture's mean, with the lamps in it, so at night a lamp put itself out
/// by it (on at 0.15 of it, off at a third, on a terrace).
const AT_NIGHT: f32 = 0.125;

/// And by day, when lamps are off anyway: a place out of doors has the sun and the sky, which the light around, sent out by
/// what they fall on, is a small part of. With 1 a phone's screen had an eighth to a thirteenth of its brightness with rays.
const BY_DAY: f32 = 10.0;

/// How many times the light around a place has at the least at this hour: [`BY_DAY`], and [`AT_NIGHT`] while lamps are on.
/// In the hour between it goes by the same factor each minute, so that it is still low when they come on. (Without an hour
/// it is night.)
fn part_measured(hour: Option<f32>) -> f32 {
    let day = hour.map_or(0.0, |h| (h - 6.0).min(20.0 - h).clamp(0.0, 1.0));
    AT_NIGHT * (BY_DAY / AT_NIGHT).powf(day)
}

/// For how long what the pass gave a place before the hour lowered it is told from the title's own light: the title mixes it
/// into what it measures next, so that lamps stayed off for more than 25 seconds when the clock went from noon to the night.
const PAST_FOR: Duration = Duration::from_secs(1);

/// The greatest [`part_measured`] of the last one to two [`PAST_FOR`].
struct Past {
    since: Option<Instant>,
    before: f32,
    most: f32,
}

static PAST: Mutex<Past> = Mutex::new(Past::NONE);

impl Past {
    const NONE: Past = Past { since: None, before: 0.0, most: 0.0 };

    /// The part is `part` at `at`: up to how many times the light around may be of an earlier one, nothing where none was
    /// greater. Twice as far over it as that was, for the light around goes down after a jump of the clock too, but slowly.
    fn over(&mut self, part: f32, at: Instant) -> f32 {
        if self.since.is_none_or(|since| at.duration_since(since) >= PAST_FOR) {
            *self = Past { since: Some(at), before: self.most, most: part };
        }
        self.most = self.most.max(part);
        let over = self.before.max(self.most) - part;
        if over > 0.0 { part + 2.0 * over } else { 0.0 }
    }
}

static ARMED: AtomicBool = AtomicBool::new(false);
/// The share, as its bits.
static GIVEN: AtomicU32 = AtomicU32::new(0);

/// Ray tracing is off (`crate::rtmode`).
pub(crate) fn arm() {
    let Some(share) = share_of(std::env::var("LEONIDA_RT_ESTIMATE").ok().as_deref()) else {
        tracing::info!("ray tracing off: no estimate of the indirect light either (LEONIDA_RT_ESTIMATE)");
        return;
    };
    GIVEN.store(share.to_bits(), Relaxed);
    ARMED.store(true, Relaxed);
}

/// Whether a dispatch of the title's is looked at at all.
#[inline]
pub(crate) fn armed() -> bool {
    ARMED.load(Relaxed)
}

// ---- the passes ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Keep,
    Mean,
    Place,
    Gather,
    GatherMore,
    Raise,
    Air,
    Mirrored,
    Measured,
}

const PASSES: [(Of, &str); 9] = [
    (Of::Keep, "KEEP"),
    (Of::Mean, "MEAN"),
    (Of::Place, "PLACE"),
    (Of::Gather, "GATHER"),
    (Of::GatherMore, "GATHER_MORE"),
    (Of::Raise, "RAISE"),
    (Of::Air, "AIR"),
    (Of::Mirrored, "MIRRORED"),
    (Of::Measured, "MEASURED"),
];

const SOURCE: &str = include_str!("ambient.hlsl");

const CELLS: u64 = 64 * 36;
const POINTS: u64 = 160 * 90;
/// The bytes of the two buffers, by the places in `ambient.hlsl`.
const CELL_BYTES: u64 = (CELLS + 1 + CELLS + CELLS + 75 * CELLS + 1 + CELLS) * 16;
const POINT_BYTES: u64 = (POINTS * 3 + 1 + POINTS * 9 + POINTS + 1 + POINTS * 3) * 16;

/// The root constants of `ambient.hlsl`.
const WORDS: usize = 12;
const PACKED: u32 = 1;
const PLAIN: u32 = 2;
const KNOWN: u32 = 4;

/// Views in a heap of a pass: a texture and a buffer it reads, two textures it writes; null ones where it has none.
const VIEWS: u32 = 4;

struct Passes {
    all: [Pass; PASSES.len()],
    cells: ID3D12Resource,
    points: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Passes {}
// SAFETY: as above.
unsafe impl Sync for Passes {}

impl Passes {
    fn of(&self, of: Of) -> &Pass {
        &self.all[PASSES.iter().position(|p| p.0 == of).expect("one of them")]
    }
}

/// Every pass, made on `device`, with its two buffers, all zeros, of `buffer`.
fn make(device: &ID3D12Device, buffer: impl Fn(u64) -> Option<ID3D12Resource>) -> Result<Passes, String> {
    let made = PASSES.iter().map(|&(of, name)| {
        let source = format!("#define {name}\n{SOURCE}");
        let code = crate::host::compile(&source, windows::core::s!("main"), windows::core::s!("cs_5_1")).map_err(|e| format!("{of:?}: {e}"))?;
        decode::build(device, &code).map_err(|e| format!("{of:?}: {e}"))
    });
    let made: Vec<Pass> = made.collect::<Result<_, String>>()?;
    let buffer = |bytes| buffer(bytes).ok_or_else(|| "no buffer for it".to_owned());
    Ok(Passes {
        all: made.try_into().unwrap_or_else(|_| unreachable!("one for each")),
        cells: buffer(CELL_BYTES)?,
        points: buffer(POINT_BYTES)?,
    })
}

/// The passes once made: on a thread of their own from the first ask on, as a driver with nothing kept can take long; the
/// title's light stands until then.
fn passes() -> Option<&'static Passes> {
    static MADE: OnceLock<Option<Passes>> = OnceLock::new();
    static STARTED: AtomicBool = AtomicBool::new(false);
    if let Some(made) = MADE.get() {
        return made.as_ref();
    }
    if !STARTED.swap(true, Relaxed) {
        let spawned = std::thread::Builder::new().name("leonida-ambient".into()).spawn(|| {
            let made = crate::host::host().ok_or_else(|| "no host device".to_owned()).and_then(|host| {
                // (Committed, so zeros.)
                make(&host.device, |bytes| host.uav_buffer(crate::hostmem::Pool::Bind, bytes))
            });
            match &made {
                Ok(_) => tracing::info!("ray tracing off: the passes that estimate the indirect light are made"),
                Err(e) => tracing::warn!("ray tracing off: no estimate of the indirect light, rooms stay dark: {e}"),
            }
            let _ = MADE.set(made.ok());
        });
        if spawned.is_err() {
            let _ = MADE.set(None);
        }
    }
    None
}

struct Ring {
    heaps: Mutex<decode::Heaps>,
    next: AtomicUsize,
}

/// One a role: each runs a few times a frame at most.
static RINGS: [Ring; ROLES.len()] =
    [const { Ring { heaps: Mutex::new(decode::Heaps::new()), next: AtomicUsize::new(0) } }; ROLES.len()];

// ---- what a dispatch had ----

/// What `crate::draw` tells of a dispatch of the title's that just ran.
pub(crate) struct Ran<'a> {
    /// Its views by place, followed to the texture made for them where the title placed one.
    pub(crate) views: &'a dyn Fn(Place) -> Option<View>,
    /// Where the card reads its constants ([`FRAME`]): the resolve's alone.
    pub(crate) frame: Option<(ID3D12Resource, u64)>,
    /// Its first root constant, if it has any.
    pub(crate) first: Option<u32>,
    /// Where the card wrote the light of its places ([`MEASURED`]), and how many bytes there are: the measuring one's alone.
    pub(crate) places: Option<(ID3D12Resource, u64, u64)>,
}

/// A texture of the title's, and the format it is seen in here.
struct Bound {
    copy: Arc<HostTexture>,
    format: DXGI_FORMAT,
    size: [u32; 3],
    volume: bool,
}

impl Bound {
    /// The whole texture `resource` is made as on the host.
    fn of(resource: usize, format: impl FnOnce(DXGI_FORMAT) -> Option<DXGI_FORMAT>) -> Option<Bound> {
        if resource == 0 {
            return None;
        }
        let copy = crate::resource::host_copy(resource as This)?;
        // SAFETY: a live texture's description.
        let desc = unsafe { copy.texture.GetDesc() };
        let volume = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        if desc.SampleDesc.Count != 1 || !(volume || desc.DepthOrArraySize == 1 && desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D) {
            return None;
        }
        let format = format(desc.Format)?;
        Some(Bound { copy, format, size: [desc.Width as u32, desc.Height, u32::from(desc.DepthOrArraySize)], volume })
    }

    /// What the program wrote at `place`, where it is light as `format` tells it, in a `volume` or not.
    fn written(ran: &Ran<'_>, place: Place, volume: bool, format: impl FnOnce(DXGI_FORMAT) -> Option<DXGI_FORMAT>) -> Option<Bound> {
        let Some(View::Unordered(resource, 0, words)) = (ran.views)(place) else { return None };
        // (Its first level: the words are D3D12's description.)
        if words.as_ref().is_some_and(|d| d[2] != 0) {
            return None;
        }
        Bound::of(resource, format).filter(|b| b.volume == volume && b.writable())
    }

    fn seen(&self) -> Seen<'_> {
        (&self.copy.texture, self.format, self.volume)
    }

    fn writable(&self) -> bool {
        // SAFETY: a live texture's description.
        unsafe { self.copy.texture.GetDesc() }.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
    }
}

/// How light is seen in a texture made as `made`, if it holds any.
fn plain(made: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match made {
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_TYPELESS => Some(DXGI_FORMAT_R16G16B16A16_FLOAT),
        DXGI_FORMAT_R11G11B10_FLOAT => Some(DXGI_FORMAT_R11G11B10_FLOAT),
        _ => None,
    }
}

fn packed(made: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    matches!(made, DXGI_FORMAT_R32_UINT | DXGI_FORMAT_R32_TYPELESS).then_some(DXGI_FORMAT_R32_UINT)
}

/// The resolve's depth, the scene's.
fn depth(ran: &Ran<'_>) -> Result<Bound, &'static str> {
    let Some(View::Shader(resource, words)) = (ran.views)(DEPTH) else { return Err("its depth is not bound") };
    // (A view of the stencil's plane is no depth: the plane is the description's seventh word.)
    if words.as_ref().is_some_and(|d| d[1] != D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32 || d[6] != 0) {
        return Err("its depth is not seen as known");
    }
    let resource = crate::resource::alias_of(resource as This).map_or(resource, |r| r as usize);
    Bound::of(resource, crate::rr::hit::depth_view_format).ok_or("its depth cannot be read")
}

/// A texture, the format it is seen in, and whether it is a volume.
type Seen<'a> = (&'a ID3D12Resource, DXGI_FORMAT, bool);

/// What one role's passes read and write.
struct Run<'a> {
    depth: Option<Seen<'a>>,
    frame: Option<(&'a ID3D12Resource, u64)>,
    writes: [Option<Seen<'a>>; 2],
    /// The light of places, written in a buffer, from this byte on: in the place of our points.
    places: Option<(&'a ID3D12Resource, u64)>,
    words: [u32; WORDS],
    /// Each with its groups.
    passes: &'a [(Of, [u32; 3])],
}

impl Run<'_> {
    /// What the third buffer of the passes is: the light of places, else our `points`.
    fn third(&self, points: &ID3D12Resource) -> u64 {
        // SAFETY: live buffers' addresses.
        unsafe { self.places.map_or_else(|| points.GetGPUVirtualAddress(), |(buffer, at)| buffer.GetGPUVirtualAddress() + at) }
    }
}

/// The constants of the pass over `count` places' light at `hour`, `past` the parts before.
fn words_measured(share: f32, count: u32, hour: Option<f32>, past: &mut Past, at: Instant) -> [u32; WORDS] {
    let mut words = words(share * MEASURED_TIMES, [count, 1, 1], 0);
    let part = part_measured(hour);
    words[8] = part.to_bits();
    words[10] = past.over(part, at).to_bits();
    words
}

fn words(share: f32, size: [u32; 3], bound: u32) -> [u32; WORDS] {
    let floats = |v: f32| v.to_bits();
    [
        floats(share),
        // The creases' shade, and how far in metres.
        floats(1.0),
        floats(0.6),
        // The title's camera: depth 1 at 0.1 m, and half its usual field of view.
        floats(0.1),
        floats(0.45),
        size[0],
        size[1],
        floats(0.04),
        floats(1.0),
        bound,
        0,
        0,
    ]
}

/// Behind the program of `role` that just ran on `list`: what it wrote is bounded or replaced. Whether anything was
/// recorded: the list's heaps, root signature and pipeline are ours then.
pub(crate) fn after(list: &HostList, role: Role, ran: &Ran<'_>) -> bool {
    let Some(passes) = passes() else { return false };
    crate::cardzones::own(list, "layer: the light without rays");
    let done = recorded(list, passes, role, ran);
    told(role, done);
    done.is_ok()
}

fn recorded(list: &HostList, passes: &Passes, role: Role, ran: &Ran<'_>) -> Result<(), &'static str> {
    let share = f32::from_bits(GIVEN.load(Relaxed));
    let over = |size: [u32; 3], group: [u32; 3]| std::array::from_fn(|i| size[i].div_ceil(group[i]));
    match role {
        Role::Radiance => {
            let light = Bound::written(ran, RADIANCE, false, plain).ok_or("the surfaces' light is not where it is known")?;
            let run = Run {
                depth: None,
                frame: None,
                writes: [Some(light.seen()), None],
                places: None,
                words: words(share, light.size, 0),
                passes: &[(Of::Keep, [64, 36, 1]), (Of::Mean, [1, 1, 1])],
            };
            record(list, passes, role, &run)?;
            list.hold(Box::new(light.copy));
        }
        Role::Resolve => {
            let depth = depth(ran)?;
            // Two places, and the title writes one: packed in the first, as it is in the second. (Where the second is made to
            // hold packed light it is taken for that.)
            let [first, second] = RESOLVED;
            let as_packed = Bound::written(ran, first, false, packed).or_else(|| Bound::written(ran, second, false, packed));
            let as_it_is = Bound::written(ran, second, false, plain);
            let size = as_packed.as_ref().or(as_it_is.as_ref()).ok_or("its light is not where it is known")?.size;
            if depth.size != size || as_it_is.as_ref().is_some_and(|b| b.size != size) {
                return Err("its depth and its light are of two sizes");
            }
            let bound = u32::from(as_packed.is_some()) * PACKED
                | u32::from(as_it_is.is_some()) * PLAIN
                | u32::from(ran.frame.is_some()) * KNOWN;
            let run = Run {
                depth: Some(depth.seen()),
                frame: ran.frame.as_ref().map(|(buffer, at)| (buffer, *at)),
                writes: [&as_packed, &as_it_is].map(|b| b.as_ref().map(Bound::seen)),
                places: None,
                words: words(share, size, bound),
                passes: &[
                    (Of::Place, [8, 9, 1]),
                    (Of::Gather, [5, 90, 1]),
                    (Of::GatherMore, [450, 1, 1]),
                    (Of::Raise, over(size, [8, 8, 1])),
                ],
            };
            record(list, passes, role, &run)?;
            if let Some((buffer, _)) = &ran.frame {
                list.keep(buffer);
            }
            for held in [Some(depth), as_packed, as_it_is].into_iter().flatten() {
                list.hold(Box::new(held.copy));
            }
        }
        Role::Air | Role::Glass => {
            let place = if role == Role::Air { AIR } else { GLASS };
            let light = Bound::written(ran, place, true, plain).ok_or("its volume of light is not where it is known")?;
            let run = Run {
                depth: None,
                frame: None,
                writes: [Some(light.seen()), None],
                places: None,
                words: words(share, light.size, 0),
                passes: &[(Of::Air, over(light.size, [8, 8, 2]))],
            };
            record(list, passes, role, &run)?;
            list.hold(Box::new(light.copy));
        }
        Role::Reflections => {
            if !ran.first.is_some_and(|layer| LAYERS.contains(&layer)) {
                return Err("");
            }
            let light = Bound::written(ran, REFLECTED, false, plain).ok_or("the reflections are not where they are known")?;
            let run = Run {
                depth: None,
                frame: None,
                writes: [Some(light.seen()), None],
                places: None,
                words: words(REFLECTED_SHARE, light.size, 0),
                passes: &[(Of::Mirrored, over(light.size, [8, 8, 1]))],
            };
            record(list, passes, role, &run)?;
            list.hold(Box::new(light.copy));
        }
        Role::Measured => {
            let (buffer, at, bytes) = ran.places.as_ref().ok_or("the light of its places is not where it is known")?;
            let held = (bytes / MEASURED_BYTES).min(32 * u64::from(D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION)) as u32;
            let count = ran.first.ok_or("how many places it measures is not known")?.min(held);
            if count == 0 || !at.is_multiple_of(4) {
                return Err("");
            }
            let run = Run {
                depth: None,
                frame: None,
                writes: [None, None],
                places: Some((buffer, *at)),
                words: words_measured(share, count, hour::now(), &mut PAST.lock().unwrap_or_else(|e| e.into_inner()), Instant::now()),
                passes: &[(Of::Measured, [count.div_ceil(32), 1, 1])],
            };
            record(list, passes, role, &run)?;
            list.keep(buffer);
        }
    }
    Ok(())
}

/// Writes the views of `run` into `heap`.
fn describe(device: &ID3D12Device, heap: &ID3D12DescriptorHeap, run: &Run<'_>) {
    // SAFETY: views of live textures and a live buffer, null ones for none, at the places of a heap of ours.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
        let seen = decode::srv(run.depth.map_or(DXGI_FORMAT_R32_FLOAT, |d| d.1));
        device.CreateShaderResourceView(run.depth.map(|d| d.0), Some(&seen), at(0));
        let frame = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    FirstElement: run.frame.map_or(0, |f| f.1 / 4),
                    NumElements: FRAME.1 / 4,
                    Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                    ..Default::default()
                },
            },
        };
        device.CreateShaderResourceView(run.frame.map(|f| f.0), Some(&frame), at(1));
        for (i, write) in run.writes.iter().enumerate() {
            let desc = match write {
                Some((_, format, true)) => volume(*format),
                Some((_, format, false)) => decode::uav(*format),
                None => decode::uav(DXGI_FORMAT_R11G11B10_FLOAT),
            };
            device.CreateUnorderedAccessView(write.map(|b| b.0), None::<&ID3D12Resource>, Some(&desc), at(2 + i));
        }
    }
}

/// An unordered access view of a whole volume of `format`.
fn volume(format: DXGI_FORMAT) -> D3D12_UNORDERED_ACCESS_VIEW_DESC {
    D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE3D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture3D: D3D12_TEX3D_UAV { MipSlice: 0, FirstWSlice: 0, WSize: u32::MAX },
        },
    }
}

/// Records `run`, a wait for the one before it ahead of each of its passes. An error comes before anything is recorded.
fn record(list: &HostList, passes: &Passes, role: Role, run: &Run<'_>) -> Result<(), &'static str> {
    let host = crate::host::host().ok_or("no host device")?;
    let ring = &RINGS[role as usize];
    let heap = decode::take_heap(&host.device, &ring.heaps, &ring.next, VIEWS)?;
    describe(&host.device, &heap, run);
    // (Behind the title's writes, whatever they were, and ahead of what reads ours.)
    crate::barriers::full(list, "the light without rays, before its passes");
    let l = &list.list;
    let between = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; views of live resources, which the list holds (the caller), in a heap no frame in flight reads
    // (taken in turn); textures the title's program has just used the same way, so in a layout for it; buffers of ours in
    // unordered access for good.
    unsafe {
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        for (i, &(of, [x, y, z])) in run.passes.iter().enumerate() {
            if i > 0 {
                l.ResourceBarrier(std::slice::from_ref(&between));
            }
            let pass = passes.of(of);
            l.SetComputeRootSignature(&pass.root);
            l.SetPipelineState(&pass.pso);
            l.SetComputeRoot32BitConstants(0, WORDS as u32, run.words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
            l.SetComputeRootUnorderedAccessView(2, passes.cells.GetGPUVirtualAddress());
            l.SetComputeRootUnorderedAccessView(3, run.third(&passes.points));
            l.Dispatch(x, y, z);
        }
    }
    crate::barriers::full(list, "the light without rays, behind its passes");
    list.keep(&heap);
    Ok(())
}

/// The first of each role that ran, and the first that did not, with why (none for one that is not for us).
fn told(role: Role, done: Result<(), &'static str>) {
    static SAID: [[AtomicBool; 2]; ROLES.len()] = [const { [const { AtomicBool::new(false) }; 2] }; ROLES.len()];
    if done == Err("") || SAID[role as usize][usize::from(done.is_err())].swap(true, Relaxed) {
        return;
    }
    match done {
        Ok(()) => tracing::info!(?role, "ray tracing off: an estimate stands in for what its rays gave"),
        Err(why) => tracing::warn!(?role, "ray tracing off: this light stays as the title has it: {why}"),
    }
}

#[cfg(test)]
mod tests;
