//! Light by rays of our own in place of some of the engine's (`path_tracing`), with DLSS Ray Reconstruction: an experiment.
//!
//! * `lite`: a surface gets less light from around where something stands close to it, and Ray Reconstruction hears how far away mirrored things are
//!   where the engine does not know.
//! * `full`: the sun's shadows too, from rays that go through leaves and fences as they are cut out and with the clouds' shadow, and light that what
//!   stands around sends on.
//!
//! The engine lights its picture from textures: one with the light from other surfaces, one with the sun's shadow. `engine/path_tracing` gives it two
//! of ours, and asks here for them to be filled right before ([`light`]). What cannot be traced is the engine's own, brought over ([`carry_over`]). A
//! change counts from the engine's next reset on ([`on_reset`]), which makes the two textures; but the program is only changed for all this at a start,
//! and only with the option on. Without it none of this runs, and each place that asks whether it does reads one word.
//!
//! From an earlier port (origin: NOTICE.md). `docs/PC_RENDER.md` has the rest.
mod camera;
mod config;
mod gpu;
mod slots;
mod sun;
#[cfg(test)]
mod tests;

use super::{
    frames, hooks,
    recorder::{Recorder, Renderer},
    records::Says,
    resources::{self, What},
    rr,
    textures::Tex,
    upscaler,
};
use crate::engine::path_tracing as title;
use camera::{Frame, Lens};
pub(crate) use config::Mode;
use config::{Params, Plain};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{
        AtomicBool, AtomicU8, AtomicU32, AtomicU64,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
};
pub(super) use sun::capture;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

fn held<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a program makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Sun,
    Indirect,
    Guide,
}

impl Lane {
    fn format(self) -> DXGI_FORMAT {
        match self {
            Self::Sun => DXGI_FORMAT_R8_UNORM,
            Self::Indirect => DXGI_FORMAT_R16G16B16A16_FLOAT,
            Self::Guide => DXGI_FORMAT_R16_FLOAT,
        }
    }
}

// ---- Whether it runs -----------------------------------------------------------------------------------------------------------------------

/// Why it does not run though the player wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// No ray tracing: the card has none, or it is off.
    Rays,
    /// Another upscaler than DLSS, or DLSS without Ray Reconstruction.
    RayReconstruction,
    /// It was off at the start.
    Restart,
    /// The program is not as it was expected.
    Program,
}

/// Why one picture was not traced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Why {
    Off,
    List,
    Texture,
    Size,
    Format,
    Camera,
    Scene,
    Sun,
    Card,
}

/// The mode that runs is in the lowest two bits.
const MODE: u8 = 3;
/// The player's choice is to be taken up at the next reset, which is asked for.
const PENDING: u8 = 4;
/// It waits for Ray Reconstruction.
const WAITING: u8 = 8;
/// The card is not through yet with what an earlier epoch made.
const DRAINING: u8 = 16;

static STATE: AtomicU8 = AtomicU8::new(0);
static ASKED: AtomicU8 = AtomicU8::new(0);
static HELD: Mutex<Option<Held>> = Mutex::new(None);
/// The program was to be changed at this start; and it was.
static TRIED: AtomicBool = AtomicBool::new(false);
static IN_PLACE: AtomicBool = AtomicBool::new(false);
/// What was made for a picture counts in its epoch alone.
static EPOCH: AtomicU64 = AtomicU64::new(1);

fn running() -> Mode {
    Mode::of(STATE.load(Relaxed) & MODE)
}

/// Whether it runs.
#[inline]
pub(crate) fn on() -> bool {
    STATE.load(Relaxed) & MODE != 0
}

pub(crate) fn epoch() -> u64 {
    EPOCH.load(Acquire)
}

/// What the player wants.
pub(crate) fn asked() -> Mode {
    Mode::of(ASKED.load(Relaxed))
}

/// Why it does not run (`None`: it does, or nobody wants it, or it is about to).
pub(crate) fn why_not() -> Option<Held> {
    if asked() == Mode::Off || on() || STATE.load(Relaxed) & PENDING != 0 { None } else { *held(&HELD) }
}

/// The same in the player's language. (That it needs Ray Reconstruction the menu says by itself.)
pub(crate) fn status() -> Option<String> {
    let key = match why_not()? {
        Held::Rays => "status.path_tracing_no_rays",
        Held::Restart => "status.path_tracing_restart",
        Held::Program => "status.path_tracing_changed",
        Held::RayReconstruction => return None,
    };
    Some(leonida_native_usual::words(key).to_owned())
}

/// The player's choice.
pub(crate) fn ask(mode: Mode) {
    if ASKED.swap(mode as u8, Relaxed) == mode as u8 {
        return;
    }
    // (The program can only be changed before it runs: without that a reset would be for nothing.)
    if hooks::renderer().is_some() && !IN_PLACE.load(Acquire) {
        *held(&HELD) = Some(not_in_place(TRIED.load(Acquire)));
    } else {
        STATE.fetch_or(PENDING, Release);
    }
}

fn not_in_place(tried: bool) -> Held {
    if tried { Held::Program } else { Held::Restart }
}

/// What runs from a reset on.
fn chosen(asked: Mode, rays: bool, in_place: Result<(), Held>, reconstructs: bool) -> Result<Mode, Held> {
    if asked == Mode::Off {
        return Ok(Mode::Off);
    }
    if !rays {
        return Err(Held::Rays);
    }
    in_place?;
    if reconstructs { Ok(asked) } else { Err(Held::RayReconstruction) }
}

fn reconstructs() -> bool {
    rr::on() && upscaler::who() == upscaler::Who::Dlss
}

/// The program's part, if the player wants it at this start.
///
/// # Safety
/// The program of this build is mapped at `base`, nothing of it runs yet, and [`hooks::install`] has not been called.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    if asked() != Mode::Off && super::light::rays() {
        TRIED.store(true, Release);
        // SAFETY: by contract.
        if unsafe { title::install(base) }? {
            IN_PLACE.store(true, Release);
        }
    }
    if STATE.load(Relaxed) & PENDING != 0 {
        on_reset(reconstructs());
    }
    Ok(())
}

/// The engine is about to make all its textures anew: the player's choice counts from here on. `reconstructs`: with DLSS Ray Reconstruction.
pub(super) fn on_reset(reconstructs: bool) {
    let was = STATE.load(Acquire);
    if was == 0 && asked() == Mode::Off {
        return;
    }
    STATE.fetch_and(!MODE, AcqRel);
    reset();
    let in_place = IN_PLACE.load(Acquire).then_some(()).ok_or_else(|| not_in_place(TRIED.load(Acquire)));
    let next = chosen(asked(), super::light::rays(), in_place, reconstructs);
    match next {
        Ok(mode) if mode != Mode::of(was & MODE) => tracing::info!("path tracing: {mode:?} from now on"),
        Err(why) if *held(&HELD) != Some(why) => tracing::warn!("path tracing: {:?} is wanted and does not run: {why:?}", asked()),
        _ => {}
    }
    *held(&HELD) = next.err();
    let draining = if was & (MODE | DRAINING) != 0 { DRAINING } else { 0 };
    let state = match next {
        Ok(mode) => mode as u8,
        Err(Held::RayReconstruction) => WAITING,
        Err(_) => 0,
    };
    STATE.store(state | draining, Release);
}

/// Whether the engine is to make its textures anew for it.
#[inline]
pub(super) fn waits() -> bool {
    let state = STATE.load(Relaxed);
    state & PENDING != 0 || state & (WAITING | MODE) != 0 && (state & WAITING != 0) == reconstructs()
}

/// The end of a frame.
#[inline]
pub(super) fn frame(r: &Renderer) {
    if STATE.load(Relaxed) & (MODE | DRAINING) != 0 && gpu::retire(r) {
        STATE.fetch_and(!DRAINING, Release);
    }
}

/// Nothing that was made so far counts any more: the engine's textures go.
pub(crate) fn reset() {
    EPOCH.fetch_add(1, AcqRel);
    forget_pictures();
    sun::forget();
}

/// The first time a picture (or a part of it) stays the engine's for this reason, the log says so.
fn kept(why: &'static str) {
    static SAID: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let mut said = held(&SAID);
    if !said.contains(&why) {
        said.push(why);
        tracing::warn!("path tracing: {why}");
    }
}

fn refused(what: &str, why: Why) {
    static SAID: AtomicU32 = AtomicU32::new(0);
    let bit = 1 << why as u32;
    if SAID.fetch_or(bit, Relaxed) & bit == 0 {
        tracing::warn!("path tracing: a picture keeps the engine's {what}: {why:?}");
    }
}

// ---- What the engine's side asks -----------------------------------------------------------------------------------------------------------

/// What the frame's passes want of the engine.
pub(crate) fn wants() -> title::Wants {
    let mode = running();
    if mode == Mode::Off {
        return title::Wants::default();
    }
    let p = Params::now(mode);
    title::Wants { lighting: [p.indirect, p.sun], hits: p.sun, exposure: p.bounces() }
}

/// The light from other surfaces, the sun's shadow: whether they are traced under this light.
pub(crate) fn lighting(key: Option<title::KeyLight>) -> [bool; 2] {
    let mode = running();
    if mode == Mode::Off {
        return [false; 2];
    }
    let p = Params::now(mode);
    [p.indirect, p.sun && !key.is_some_and(|k| is_dark(&k))]
}

/// No light of the sun's falls anywhere: its shadow is the engine's (which is the moon's at night).
fn is_dark(key: &title::KeyLight) -> bool {
    !key.is_sun || key.direction[2] <= 0.0 || key.radiance.iter().all(|&v| v <= 1e-4)
}

/// The sun's own inputs are wanted.
fn sun_wanted() -> bool {
    running() == Mode::Full
}

/// The sun's rays need every plant, moving with the wind.
pub(crate) fn wants_plants() -> bool {
    sun_wanted() && Params::now(Mode::Full).plants
}

/// The scene of a picture, as it was when it was lit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SceneHandle {
    roots: [u64; 2],
    near_radius: f32,
    epoch: u64,
    /// What was built there: another build is another scene.
    builds: [u64; 2],
}

fn scene(s: &title::Scene) -> Option<SceneHandle> {
    let ([a, b], [c, d]) = (s.roots, s.handles);
    if !s.near_radius.is_finite() || s.near_radius <= 0.0 || s.roots.contains(&0) || a == b || c == d {
        return None;
    }
    let r = hooks::renderer()?;
    let mut builds = [0; 2];
    for (i, root) in s.roots.into_iter().enumerate() {
        if hooks::structure_at(s.handles[i])? != root {
            return None;
        }
        builds[i] = r.built(root)?.1;
    }
    Some(SceneHandle { roots: s.roots, near_radius: s.near_radius, epoch: epoch(), builds })
}

/// The pictures that were lit: their depth, in which frame, and the scene. The guide is of the same scene.
static LIT: Mutex<[Option<(u32, u64, SceneHandle)>; 2]> = Mutex::new([None; 2]);

/// No picture was lit.
pub(crate) fn forget_pictures() {
    *held(&LIT) = [None; 2];
}

fn lit_now(depth: u32) -> Option<SceneHandle> {
    let mut lit = held(&LIT);
    let there = lit.iter_mut().find(|l| l.is_some_and(|(id, frame, scene)| id == depth && frame == frames::now() && scene.epoch == epoch()))?;
    there.take().map(|l| l.2)
}

/// A texture of the engine's by its object, or by where it lies.
fn texture(r: &Renderer, object: usize, written: bool, size: [u32; 2]) -> Result<Arc<Tex>, Why> {
    if object == 0 {
        return Err(Why::Texture);
    }
    let beside = || match resources::what(object) {
        Some(What::Texture { address, .. }) if address != 0 => r.textures.get(r.textures.target_at(address).or_else(|| r.textures.copied_at(address))?),
        _ => None,
    };
    let tex = r.texture(object, written).or_else(beside).ok_or(Why::Texture)?;
    if gpu::fits(&tex.resource, size) { Ok(tex) } else { Err(Why::Size) }
}

/// The format of the engine's view `handle`, which is to be one of this texture.
fn format_of(r: &Renderer, handle: u64, object: usize, tex: &Tex) -> Result<DXGI_FORMAT, Why> {
    hooks::view_place(handle).ok_or(Why::Format)?;
    // SAFETY: a record of the engine's heap that it has just handed to its own programs.
    let (format, unordered) = match unsafe { r.views.read(handle) } {
        Some(Says::Shader { resource, desc }) if resource.object == object => (desc.map_or(0, |d| d[0]), false),
        Some(Says::Unordered { resource, desc }) if resource.object == object => (desc.map_or(0, |d| d[0]), true),
        Some(Says::Placed { unordered, resource, desc }) if resource[0] != D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32 => {
            let address = r.space.title_address(u64::from(desc[10]) | u64::from(desc[11]) << 32);
            let there = r.textures.target_at(address).or_else(|| r.textures.copied_at(address));
            if there != Some(object) && there.and_then(|o| r.textures.get(o)).is_none_or(|t| t.id != tex.id) {
                return Err(Why::Format);
            }
            (desc[0], unordered)
        }
        _ => return Err(Why::Format),
    };
    tex.view_format(format, unordered, 0).map(|f| DXGI_FORMAT(f as i32)).ok_or(Why::Format)
}

/// Fills a target of ours in a list of our own, which runs behind what the engine has recorded into `list` so far.
fn record(list: usize, input: &title::Lighting, traced: bool) -> Result<(), Why> {
    let mode = running();
    if mode == Mode::Off {
        return Err(Why::Off);
    }
    let mut done = Err(Why::List);
    hooks::recording(list, |rec| done = fill(rec, input, traced, Params::now(mode)));
    done
}

fn fill(rec: &mut Recorder, input: &title::Lighting, traced: bool, mut params: Params) -> Result<(), Why> {
    let title::Lighting { frame: at, ids, views, is_sun } = input;
    let size = at.size;
    if size.iter().any(|n| !(11..=16384).contains(n)) {
        return Err(Why::Size);
    }
    let lane = if *is_sun { Lane::Sun } else { Lane::Indirect };
    let r = rec.renderer();
    let stock = texture(&r, ids[2], true, size)?;
    let out = texture(&r, ids[3], true, size)?;
    let stock_format = format_of(&r, views[0], ids[2], &stock)?;
    // (The engine has its light in a smaller format too; the shadow in one only.)
    let known = stock_format == lane.format() || !is_sun && stock_format == DXGI_FORMAT_R9G9B9E5_SHAREDEXP;
    if format_of(&r, views[1], ids[3], &out)? != lane.format() || !known || stock.id == out.id {
        return Err(Why::Format);
    }
    if !traced && stock_format == lane.format() {
        // SAFETY: called by the engine while it records; two textures of one size and kind, both at home.
        let copied = unsafe { rec.aside(&[stock.clone(), out.clone()], |list| list.CopyResource(&out.resource, &stock.resource)) };
        return copied.then_some(()).ok_or(Why::List);
    }
    let scene = at.scene.as_ref().and_then(scene).ok_or(Why::Scene)?;
    let depth = texture(&r, ids[0], false, size)?;
    let normal = texture(&r, ids[1], false, size)?;
    let mut used = vec![depth.clone(), normal.clone(), stock.clone(), out.clone()];
    if (1..4).any(|i| used[..i].iter().any(|t| t.id == used[i].id)) {
        return Err(Why::Texture);
    }
    let depth_view = gpu::depth_view(DXGI_FORMAT(depth.format as i32)).ok_or(Why::Format)?;
    let normal_view = DXGI_FORMAT_R8G8B8A8_UNORM;
    if normal.view_format(normal_view.0 as u32, false, 0) != Some(normal_view.0 as u32) {
        return Err(Why::Format);
    }
    let key = at.key.filter(|k| (0.98..1.02).contains(&k.direction.iter().map(|n| n * n).sum::<f32>()));
    let lens = if traced {
        if *is_sun && key.is_none() {
            return Err(Why::Sun);
        }
        Lens::of_title(&at.camera, size, at.jitter).ok_or(Why::Camera)?
    } else {
        // (Nothing is traced: the program only writes the light in the other format.)
        (params.indirect_plain, params.bounce_strength) = (Plain::One, 0.0);
        Lens { rays: [[0.0; 3]; 3], depth: [1.0; 3], inv_size: size.map(|n| 1.0 / n as f32), jitter: [0.0; 2], depth_inverted: true }
    };
    let frame = Frame {
        lane,
        lens,
        size,
        to_sun: key.filter(|_| traced).map_or([0.0; 3], |k| k.direction),
        sun_color: key.filter(|k| traced && k.radiance.iter().all(|x| x.is_finite() && *x >= 0.0)).map_or([0.0; 3], |k| k.radiance),
        bound: camera::FAR_BOUND | if *is_sun { 0 } else { camera::STEADY_SAMPLES },
        index: at.serial as u32,
        params: &params,
        near_radius: scene.near_radius,
        traced,
    };
    let live = if traced && (*is_sun || params.bounces()) {
        gpu::Live { sun: sun::for_depth(&r, depth.id, &mut used), hits: at.hits, exposure: at.exposure }
    } else {
        gpu::Live::default()
    };
    let reads = [(&depth.resource, depth_view), (&normal.resource, normal_view), (&stock.resource, stock_format)];
    let mut done = Err(Why::List);
    // SAFETY: as above; all the engine's textures in it are at home in the list.
    unsafe {
        rec.aside(&used, |list| {
            use super::passes::{Is, turn};
            used[4..].iter().for_each(|t| turn(list, &t.resource, Is::Home, Is::Read));
            done = gpu::record(&r, list, &frame, reads, &out.resource, &scene, &live);
            used[4..].iter().for_each(|t| turn(list, &t.resource, Is::Read, Is::Home));
        })
    };
    done?;
    if traced {
        static SAID: AtomicU8 = AtomicU8::new(0);
        let bit = 1 << u8::from(*is_sun);
        if SAID.fetch_or(bit, Relaxed) & bit == 0 {
            tracing::info!("path tracing: the first {} by rays, {}x{}", if *is_sun { "shadow of the sun" } else { "light from around" }, size[0], size[1]);
        }
        if let Some(lit) = held(&LIT).get_mut(at.viewport as usize) {
            *lit = Some((depth.id, frames::now(), scene));
        }
    }
    Ok(())
}

/// Fills a target with traced light. `false`: it was not written.
pub(crate) fn light(list: usize, input: &title::Lighting) -> bool {
    record(list, input, true).map_err(|why| refused(if input.is_sun { "shadow of the sun" } else { "light from around" }, why)).is_ok()
}

/// Fills a target with what the engine has.
pub(crate) fn carry_over(list: usize, input: &title::Lighting) -> bool {
    record(list, input, false).is_ok()
}

// ---- Ray Reconstruction's guide ------------------------------------------------------------------------------------------------------------

/// The guides of a picture, all at home.
pub(super) struct Guide<'a> {
    /// The number of the depth texture ([`Tex::id`]).
    pub(super) depth: u32,
    /// The depth, the way surfaces face with their roughness, and how far away what they mirror is: that one is filled where it says nothing.
    pub(super) reads: [(&'a ID3D12Resource, DXGI_FORMAT); 3],
    /// From the world to the camera (which looks against z) and from there to the picture, not moved.
    pub(super) camera: [[[f32; 4]; 4]; 2],
    pub(super) size: [u32; 2],
    /// By how much the picture is moved, in points.
    pub(super) jitter: [f32; 2],
    pub(super) inverted: bool,
}

/// Finds out how far away what a smooth surface mirrors is, where the engine's rays say nothing, in the scene this picture was lit with.
pub(super) fn guide(list: &ID3D12GraphicsCommandList7, g: &Guide) {
    let mode = running();
    let Some(scene) = lit_now(g.depth).filter(|_| mode != Mode::Off) else { return };
    let params = Params::now(mode);
    let [mut world, mut clip] = g.camera;
    // (Ours looks along z.)
    world.iter_mut().for_each(|row| row[2] = -row[2]);
    clip[2] = clip[2].map(|v| -v);
    let done = (|| {
        let r = hooks::renderer().ok_or(Why::List)?;
        let lens = Lens::of_matrices(&[world, clip], g.size, g.jitter, g.inverted).ok_or(Why::Camera)?;
        let frame = Frame {
            lane: Lane::Guide,
            lens,
            size: g.size,
            to_sun: [0.0; 3],
            sun_color: [0.0; 3],
            bound: camera::FAR_BOUND | camera::STOCK_HITS,
            index: frames::now() as u32,
            params: &params,
            near_radius: scene.near_radius,
            traced: true,
        };
        gpu::record(r, list, &frame, g.reads, g.reads[2].0, &scene, &gpu::Live::default())
    })();
    if let Err(why) = done {
        refused("distances to what is mirrored", why);
    }
}
