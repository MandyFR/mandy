//! AMD FSR Ray Regeneration in front of FSR's upscaler: AMD's network that takes the noise out of ray-traced light, on
//! the cards it exists for, Radeon RX 9000 (RDNA 4), and on no other. Experimental: off until the player turns it on
//! (`fsr_rr`, `LEONIDA_FSR_RR`).
//!
//! AMD's denoiser takes the light of the surfaces without their colours, and the title hands its upscaler a finished
//! picture. So a pass of ours ([`pass`]) takes that picture apart with the surfaces that ray reconstruction finds
//! ([`crate::rr`]), the denoiser runs on the two halves, and a second pass brings back into the title's picture what it
//! changed: only the brightness, only on a pixel that stands out from neighbours of the same surface, and never by more
//! than those say. What the title's own filters did stays.
//!
//! A frame without all of that goes to FSR as it always did. What fails is said once, and FSR alone answers for the rest
//! of the run. Without the option, or on another card, nothing here is made, watched or recorded.
//!
//! From another port of the title (GPL-3.0-or-later), checked against AMD's `ffx_denoiser.h` and `denoising.md`. No one
//! here has seen it run: there is no such card among ours.

mod pass;
mod sdk;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;

/// Asked for: [`UNSET`] until the settings say ([`ask`]), then 0 or 1.
static ASKED: AtomicU32 = AtomicU32::new(UNSET);
const UNSET: u32 = u32::MAX;
/// The denoiser's version on this card, or why there is none. Empty until FSR's runtime is loaded.
static OFFERED: OnceLock<Result<String, &'static str>> = OnceLock::new();
/// It failed: FSR alone for the rest of the run, and why.
static BROKEN: Mutex<Option<String>> = Mutex::new(None);
/// Asked for, offered and not broken: the only word FSR's dispatch reads.
static ON: AtomicBool = AtomicBool::new(false);
/// What the last frame that asked for it got.
static LAST: Mutex<Option<Result<(), &'static str>>> = Mutex::new(None);

/// Presents between two frames of one history (a generated one may stand between them).
const NEXT_TO: u64 = 2;

/// On or off from the next frame (the settings menu; `LEONIDA_FSR_RR` wins over the settings file there).
pub fn ask(on: bool) {
    let was = ASKED.swap(u32::from(on), Relaxed);
    if was != u32::from(on) {
        if on || was == 1 {
            tracing::info!(on, "FSR Ray Regeneration: {}", if on { "asked for" } else { "off" });
        }
        refresh();
    }
}

fn asked() -> bool {
    match ASKED.load(Relaxed) {
        UNSET => leonida_core::switch::on("LEONIDA_FSR_RR"),
        asked => asked == 1,
    }
}

/// Whether the card is one AMD made it for, and the rest it needs of the PC.
fn fits(card: Option<crate::radeon::Card>, windows_11: bool, shader_model_6_6: Option<bool>) -> Result<(), &'static str> {
    if !card.is_some_and(|card| card.is_rx_9000()) {
        return Err("it needs an AMD Radeon RX 9000 card");
    }
    if !windows_11 {
        return Err("it needs Windows 11");
    }
    if shader_model_6_6 != Some(true) {
        return Err("it needs a newer AMD driver");
    }
    Ok(())
}

/// FSR's runtime is loaded: whether it has the denoiser for this card.
pub(crate) fn prepare() {
    let card = crate::radeon::on_windows();
    let there = OFFERED.get_or_init(|| {
        let model = crate::host::host().and_then(|host| crate::host::mesh_shaders_supported(&host.device));
        fits(card, crate::hwinfo::windows_11(), model)?;
        sdk::offered()
    });
    // (On another card there is nothing to say.)
    if card.is_some_and(|card| card.is_rx_9000()) {
        match there {
            Ok(version) => tracing::info!(version, "FSR Ray Regeneration: to be had (fsr_rr or LEONIDA_FSR_RR asks for it)"),
            Err(why) => tracing::info!("FSR Ray Regeneration: not to be had ({why})"),
        }
    }
    refresh();
}

fn offered() -> bool {
    OFFERED.get().is_some_and(Result::is_ok)
}

/// Whether the player's card may have it at all: the menu greys the option elsewhere. Before FSR's runtime was asked, by
/// the card alone.
pub fn for_this_card() -> bool {
    match OFFERED.get() {
        Some(there) => there.is_ok(),
        None => crate::radeon::on_windows().is_some_and(|card| card.is_rx_9000()),
    }
}

fn refresh() {
    let on = asked() && offered() && held(&BROKEN).is_none();
    if ON.swap(on, Relaxed) != on {
        crate::rr::gbuffer::watch_for_fsr(on);
        if on {
            crate::rr::decode::prepare();
        } else {
            *held(&LAST) = None;
        }
    }
}

/// Whether FSR's dispatches are to try it.
#[inline]
pub(crate) fn watching() -> bool {
    ON.load(Relaxed)
}

fn broke(why: String) {
    tracing::warn!("FSR Ray Regeneration failed ({why}); FSR alone for the rest of the run");
    *held(&BROKEN) = Some(why);
    refresh();
}

fn held<T>(lock: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a frame got, said when it changes.
fn went(result: Result<(), &'static str>) {
    let was = held(&LAST).replace(result);
    if was != Some(result) {
        match result {
            Ok(()) => tracing::info!("FSR Ray Regeneration: active"),
            Err(why) => tracing::info!("FSR Ray Regeneration: FSR alone this frame ({why})"),
        }
    }
}

/// For the settings menu.
pub fn status() -> String {
    if !asked() {
        return String::new();
    }
    if let Some(Err(why)) = OFFERED.get() {
        return format!("Not available: {why}. FSR runs alone.");
    }
    if let Some(why) = &*held(&BROKEN) {
        return format!("Failed earlier in this run ({why}): FSR runs alone.");
    }
    if crate::dlss::upscaler() != crate::dlss::FSR {
        return "Runs only with FSR as the upscaler.".to_owned();
    }
    match &*held(&LAST) {
        Some(Ok(())) => "FSR Ray Regeneration cleans the picture.".to_owned(),
        Some(Err(why)) => format!("FSR alone this frame ({why})."),
        None => "Starts with the next frames.".to_owned(),
    }
}

/// What the denoiser is told of a frame, and what the next one is measured against.
#[derive(Clone, Copy)]
struct Frame {
    /// World to view, view to clip without jitter: row vectors.
    matrices: [[[f32; 4]; 4]; 2],
    position: [f32; 3],
    /// The camera's up and back axes.
    axes: [[f32; 3]; 2],
    bounds: [f32; 2],
    jitter: [f32; 2],
    /// The present it was made for.
    index: u64,
    /// The number the denoiser counts by.
    serial: u32,
    size: [u32; 2],
}

impl Frame {
    /// Which of the two depths is this frame's.
    fn slot(&self) -> usize {
        self.serial as usize & 1
    }

    /// Whether `before` is this frame's history: the same size and lens, a camera that neither jumped nor cut.
    fn follows(&self, before: &Frame) -> bool {
        let far: f32 = (0..3).map(|i| (self.position[i] - before.position[i]).powi(2)).sum();
        let turned = |axis: usize| -> f32 { (0..3).map(|i| self.axes[axis][i] * before.axes[axis][i]).sum() };
        let close = |now: f32, old: f32, by: f32| (now / old - 1.0).abs() < by;
        self.index.checked_sub(before.index).is_some_and(|gap| gap <= NEXT_TO)
            && self.size == before.size
            && far < 25.0
            && turned(0) > 0.94
            && turned(1) > 0.94
            && (0..2).all(|i| {
                close(self.matrices[1][i][i], before.matrices[1][i][i], 0.05) && close(self.bounds[i], before.bounds[i], 0.01)
            })
    }
}

/// All that one size needs, made on a thread of its own.
struct Made {
    size: [u32; 2],
    passes: pass::Passes,
    model: sdk::Model,
}

impl Made {
    fn new(size: [u32; 2]) -> Result<Made, String> {
        let device = &crate::host::host().ok_or("there is no device")?.device;
        Ok(Made { size, passes: pass::Passes::new(device, size)?, model: sdk::Model::new(size)? })
    }
}

/// What the denoiser and our textures take of the card at `size`: AMD's own table says 226 bytes a pixel for all four of
/// its lights and we ask for two, ours are 72, the guides 24.
fn footprint(size: [u32; 2]) -> u64 {
    (64 << 20) + u64::from(size[0]) * u64::from(size[1]) * 296
}

/// The title's dispatch, as far as this reads it.
pub(crate) struct Dispatch<'a> {
    /// Colour, depth and motion vectors, readable by a compute shader.
    pub(crate) pictures: [&'a ID3D12Resource; 3],
    pub(crate) render: [u32; 2],
    pub(crate) planes: [f32; 2],
    pub(crate) fov: f32,
    pub(crate) jitter: [f32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) pre_exposure: f32,
    pub(crate) reset: bool,
    /// The dispatch names an exposure texture.
    pub(crate) exposure: bool,
    /// Its context's flags.
    pub(crate) flags: u32,
    /// The upscale's number ([`crate::rr::begin_upscale`]).
    pub(crate) upscale: u64,
}

/// `FFX_UPSCALE_ENABLE_HIGH_DYNAMIC_RANGE`, and what its other flags are for this title: depth inverted, exposure found
/// by the upscaler, motion vectors of the scene's size and without jitter.
const HDR: u32 = 1 << 0;
const AUTO_EXPOSURE: u32 = 1 << 5;
const FLAGS: u32 = HDR | crate::fsr::DEPTH_INVERTED | AUTO_EXPOSURE;

/// The formats the three pictures are read in, or what does not fit.
fn formats(of: [(DXGI_FORMAT, [u64; 2]); 3], render: [u32; 2]) -> Result<[DXGI_FORMAT; 3], &'static str> {
    if of.iter().any(|(_, [w, h])| *w < u64::from(render[0]) || *h < u64::from(render[1])) {
        return Err("a picture is smaller than the scene");
    }
    let colour = crate::mvfg::read_format(of[0].0);
    if !matches!(colour, DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R32G32B32A32_FLOAT | DXGI_FORMAT_R11G11B10_FLOAT) {
        return Err("the colours are in a format it is not made for");
    }
    let depth = crate::rr::hit::depth_view_format(of[1].0).ok_or("the depth is in a format it is not made for")?;
    let vectors = crate::mvfg::read_format(of[2].0);
    if !matches!(vectors, DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R32G32_FLOAT | DXGI_FORMAT_R16G16B16A16_FLOAT) {
        return Err("the motion vectors are in a format it is not made for");
    }
    Ok([colour, depth, vectors])
}

/// Whether the dispatch is of the kind the passes are written for.
fn plain(d: &Dispatch<'_>) -> Result<(), &'static str> {
    if d.flags != FLAGS || d.vectors_scale != [1.0; 2] || d.pre_exposure != 1.0 || d.exposure {
        return Err("the game asks for another kind of picture");
    }
    if d.render[0] > 3840 || d.render[1] > 2160 {
        return Err("the scene is larger than 3840x2160");
    }
    if !d.jitter.iter().all(|j| j.abs() <= 1.0) {
        return Err("the jitter is no pixel's");
    }
    Ok(())
}

/// What stands between the frames of one FSR context.
#[derive(Default)]
pub(crate) struct Stage {
    made: Option<Arc<Made>>,
    making: Option<Receiver<Result<Made, String>>>,
    before: Option<Frame>,
    serial: u32,
}

impl Stage {
    /// The stage of a context whose dispatch is to try it; let go once it is not asked for any more (the lists that
    /// still run hold what they name).
    pub(crate) fn of(slot: &mut Option<Stage>) -> Option<&mut Stage> {
        if watching() {
            return Some(slot.get_or_insert_with(Stage::default));
        }
        drop(slot.take());
        None
    }

    /// The title's dispatch went without it, or failed: the next frame has no history.
    pub(crate) fn skipped(&mut self) {
        self.before = None;
    }

    /// The passes and the denoiser for `size`, made in the background.
    fn made(&mut self, size: [u32; 2]) -> Result<Arc<Made>, &'static str> {
        const NOT_YET: &str = "it is being made ready";
        if let Some(coming) = &self.making {
            let made = match coming.try_recv() {
                Err(TryRecvError::Empty) => return Err(NOT_YET),
                Err(TryRecvError::Disconnected) => Err("what makes it ready stopped".to_owned()),
                Ok(made) => made,
            };
            self.making = None;
            match made {
                Ok(made) => self.made = Some(Arc::new(made)),
                Err(why) => {
                    broke(why);
                    return Err("it could not be made");
                }
            }
        }
        if let Some(made) = self.made.as_ref().filter(|made| made.size == size) {
            return Ok(made.clone());
        }
        self.made = None;
        if !crate::cardmem::may_grow(footprint(size)) {
            return Err("the card has too little memory left");
        }
        let (tell, coming) = channel();
        let started = std::thread::Builder::new().name("leonida-fsr-rr".into()).spawn(move || drop(tell.send(Made::new(size))));
        match started {
            Ok(_) => self.making = Some(coming),
            Err(e) => broke(format!("no thread for it: {e}")),
        }
        Err(NOT_YET)
    }

    /// Records it ahead of FSR's own dispatch into `list`: the picture for FSR in place of the title's colour, in
    /// [`crate::ffx::STATE_COMPUTE_READ`]. `None`: the title's own stays, for a reason that is said, or as the first of a
    /// history. The list's heaps, root signature and pipeline may be changed either way.
    pub(crate) fn record(&mut self, list: &HostList, d: &Dispatch<'_>) -> Option<ID3D12Resource> {
        let before = self.before.take();
        match self.try_record(list, d, before) {
            Ok(picture) => {
                went(Ok(()));
                picture
            }
            Err(why) => {
                went(Err(why));
                None
            }
        }
    }

    fn try_record(&mut self, list: &HostList, d: &Dispatch<'_>, before: Option<Frame>) -> Result<Option<ID3D12Resource>, &'static str> {
        if crate::rtmode::off() {
            return Err("ray tracing is off");
        }
        plain(d)?;
        // SAFETY: live host textures.
        let seen = d.pictures.map(|t| unsafe { t.GetDesc() }).map(|desc| (desc.Format, [desc.Width, u64::from(desc.Height)]));
        let [colour, depth, vectors] = formats(seen, d.render)?;
        let made = self.made(d.render)?;
        let host = crate::host::host().ok_or("there is no device")?;
        let (guides, view) = crate::rr::inputs(d.render, d.planes, d.fov, d.flags & crate::fsr::DEPTH_INVERTED != 0, d.upscale)?;
        let [there, back] = guides.made_readable(list)?;
        let targets: [_; 3] = std::array::from_fn(|slot| guides.texture(list, slot));
        // SAFETY: live host textures.
        let sizes = targets.each_ref().map(|t| t.as_ref().map(|t| unsafe { t.GetDesc() }).map(|d| [d.Width, u64::from(d.Height)]));
        let [Some(albedo), Some(normal), Some(specular)] = targets else { return Err("a surface of the picture is missing") };
        if !crate::rr::gbuffer::guides_cover(sizes, d.render) {
            return Err("a surface of the picture is smaller than the scene");
        }
        let matrices = view.matrices();
        let now = Frame {
            matrices,
            position: view.place(),
            axes: view.up_and_back(),
            bounds: [view.near, view.far],
            jitter: d.jitter,
            index: crate::frame::current(),
            serial: self.serial,
            size: d.render,
        };
        let before = before.filter(|old| !d.reset && now.follows(old));

        crate::barriers::record_textures(&list.list, &there);
        let decoded = crate::rr::record(list, [&albedo, &normal, &specular], guides.albedo_srgb, d.render, &matrices, Default::default());
        let recorded = decoded.and_then(|surfaces| {
            let given = pass::Inputs {
                pictures: [(d.pictures[0], colour), (d.pictures[1], depth), (d.pictures[2], vectors)],
                albedo_target: (&albedo, crate::rr::decode::plain_format(&albedo)),
                diffuse: &surfaces.albedo,
                specular: &surfaces.specular,
                normal_roughness: &surfaces.normal_roughness,
            };
            let heap = made.passes.views(&host.device, &given, now.slot())?;
            crate::cardzones::own(list, "layer: FSR Ray Regeneration");
            let result = made.passes.record(&host.device, &list.list, &heap, &given, &made.model, &now, before.as_ref());
            list.keep(&heap);
            list.hold(Box::new(made.clone()));
            Ok(result)
        });
        crate::barriers::record_textures(&list.list, &back);
        let result = recorded?;
        if result != crate::ffx::OK {
            broke(format!("AMD's runtime refused a frame (its answer: {result})"));
            return Err("it failed");
        }
        self.serial = self.serial.wrapping_add(1);
        self.before = Some(now);
        // (The first of a history changes nothing: there is nothing to say what stands out.)
        Ok(before.is_some().then(|| made.passes.output.clone()))
    }
}

/// Frames it changed, for the report.
static CLEANED: AtomicU64 = AtomicU64::new(0);

/// FSR's dispatch ran on a picture of ours.
pub(crate) fn cleaned() {
    CLEANED.fetch_add(1, Relaxed);
}

/// The report's line, every few seconds while it is on.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let frames = CLEANED.swap(0, Relaxed);
    if watching() {
        tracing::info!(frames, last = ?*held(&LAST), "FSR Ray Regeneration");
    }
}

#[cfg(test)]
mod tests;
