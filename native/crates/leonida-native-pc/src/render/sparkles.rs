//! Calmer reflections (`reflection_sparkles`, on by itself): before an upscaler gets the picture, a point of a surface with traced reflections that is
//! suddenly much brighter than it was and than what is around it is brought down to that. The engine's own upscaler does so by itself; NVIDIA's, AMD's and
//! Intel's keep such points, as stars that flash and, while the camera moves, as a grain that crawls. Ray Reconstruction takes them out by itself, and gets
//! the picture as it is.
//!
//! The bound by a point's own past, its numbers and its switch (`LEONIDA_UPSCALER_SPIKE_CLAMP`; 0: none of this) are the usual engine's
//! (`crates/leonida-gpu`, firefly/temporal.rs). What is of here (`shaders/sparkles.hlsl`):
//!
//! * **Only what the engine traces reflections for.** Over all of the picture that bound takes far lamps away while the camera turns: of one of one and a
//!   half points it left 1 part in 70 of its light, of one of four points half (computed, `sparkles_tests.rs` has the like). So the surfaces are asked:
//!   the texture with the way they face and how rough they are that the engine's own filter of its reflections reads, wet ones smoother ([`tell`]), and
//!   the roughest that filter still takes. Edges and what is smaller than a few points stay as well.
//! * **What comes nearer keeps its past.** The usual engine takes a depth of more than a tenth off for another surface. A road in front of a car at 30 m/s is
//!   off by more than that up to seven metres ahead, at 60 and 30 frames a second up to eighteen: most of it had no past then, and no bound.
//! * **The past moves with the surface**, between four points. Taken from the nearest alone, that of what moves by less than half a point a picture stood still.
//! * **Where there is none, or all around is beyond the bound**, a point is held against those three away from it: what a mirrored lamp moves across has the past
//!   of another place, and the widest of such sparks have a rim bright enough to pass for a change of the light.
//!
//! Points that are too dark can be held too (`LEONIDA_UPSCALER_SPIKE_CLAMP_LOW`), which is off: while the camera moves, a mirrored light leaves a trail.
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::dlss::held;
use super::engine::Pipe;
use super::left::Left;
use super::passes::{Is, Pass, plain, texture, turn};
use super::recorder::{Recorder, Renderer};
use super::records::Says;
use super::textures::Tex;
use crate::classic::firefly::temporal::{self as rule, Clamps};

/// Longer ago than this, what was there before says nothing any more.
const GAP: Duration = Duration::from_millis(250);
/// How much of a point's past stays with each picture. (The usual engine's nine tenths follow what moves too late: a lamp of two and a half points on a
/// floor lost a third of its light, and loses a fifth with this.)
const STAYS: f32 = 0.8;

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sparkles.dxil"));
const WORDS: usize = 10;
const KNOWN: u32 = 1;
const INVERTED: u32 = 2;

/// The player wants it, or not (none: he says nothing, and it is on).
pub(crate) fn ask(on: Option<bool>) {
    rule::ask(Some(on.unwrap_or(true)));
}

// ---- Which surfaces ------------------------------------------------------------------------------------------------------------------------

/// The engine's filter between the rays of its opaque reflections, which every frame with traced ones has. In its table: the way surfaces face and how rough
/// they are. In the table every program can read: the frame's constants, and there how rough a surface is for which it goes as wide as it ever does.
const FILTERS: u64 = 0x6338_1c32_50b2_87fa;
const SURFACE: u32 = 6;
const FRAME: u32 = 129;
const ROUGHEST: u64 = 0x1F8;
/// None is taken that is rougher, whatever stands there; and up to this where no such number does.
const ROUGH: f32 = 0.6;
/// What was told so many frames ago still counts: lists of a frame are recorded beside each other.
const FRESH: u64 = 4;

struct Told {
    frame: u64,
    surface: Weak<Tex>,
    roughest: f32,
}

static TOLD: Mutex<Option<Told>> = Mutex::new(None);

/// The surfaces of a picture that mirror.
pub(super) struct Mirrors {
    pub(super) surface: Arc<Tex>,
    roughest: f32,
}

/// Whether anybody is to say which those are.
#[inline]
pub(super) fn wants() -> bool {
    rule::settings().is_some()
}

/// What the engine's constant comes to.
fn rough(said: f32) -> f32 {
    if said > 0.0 && said <= 1.0 { said.min(ROUGH) } else { ROUGH }
}

impl Recorder {
    /// The last dispatch may be the one that says which surfaces mirror.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], right behind it.
    pub(super) unsafe fn tell_of_mirrors(&mut self, pipe: Pipe) {
        if self.hashes()[0] != Some(FILTERS) {
            return;
        }
        let r = self.shared();
        // SAFETY: the caller's, all the way down.
        unsafe {
            let Some(Says::Shader { resource, .. }) = self.says(pipe, 1, SURFACE) else { return };
            let Some(surface) = r.textures.get(resource.object) else { return };
            let mut word = f32::NAN.to_le_bytes();
            if let Some(Says::Constant { address, size }) = self.says(pipe, 0, FRAME)
                && u64::from(size) >= ROUGHEST + 4
                && !r.space.read(r.space.title_address(address) + ROUGHEST, word.as_mut_ptr(), 4)
            {
                word = f32::NAN.to_le_bytes();
            }
            let said = f32::from_le_bytes(word);
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::info!(said, taken = rough(said), "calmer reflections: the surfaces are found"));
            *held(&TOLD) = Some(Told { frame: r.space.frames(), surface: Arc::downgrade(&surface), roughest: rough(said) });
        }
    }
}

/// Those of the picture that is to be made; `None`: nobody wants it, or the engine traces no reflections. `cleaned`: a network that knows of rays takes
/// them out of this picture.
pub(super) fn mirrors(r: &Renderer, render: [u32; 2], cleaned: bool) -> Option<Mirrors> {
    if cleaned || !wants() {
        rest();
        return None;
    }
    let told = held(&TOLD);
    let told = told.as_ref().filter(|told| r.space.frames().abs_diff(told.frame) <= FRESH)?;
    let surface = Tex::still(&told.surface)?;
    let fits = surface.title.width as u32 >= render[0] && surface.title.height >= render[1] && surface.view_format(FACES.0 as u32, false, 0) == Some(FACES.0 as u32);
    if !fits {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!("calmer reflections: the surfaces are {}x{} of format {}, the picture is {render:?}", surface.title.width, surface.title.height, surface.format));
    }
    fits.then_some(Mirrors { surface, roughest: told.roughest })
}

const FACES: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

// ---- The picture ---------------------------------------------------------------------------------------------------------------------------

/// A picture of the engine's for its upscaler.
pub(super) struct Picture<'a> {
    pub(super) colour: (&'a ID3D12Resource, DXGI_FORMAT),
    pub(super) depth: &'a ID3D12Resource,
    pub(super) vectors: &'a ID3D12Resource,
    /// The way its surfaces face and how rough they are, and the roughest that is looked at.
    pub(super) surface: &'a ID3D12Resource,
    pub(super) roughest: f32,
    pub(super) render: [u32; 2],
    pub(super) vectors_scale: [f32; 2],
    pub(super) vectors_at_output: bool,
    pub(super) inverted: bool,
    pub(super) reset: bool,
    pub(super) pre_exposure: f32,
}

impl Mirrors {
    pub(super) fn roughest(&self) -> f32 {
        self.roughest
    }
}

struct Kept {
    /// What the upscaler gets, and what it was made for.
    ours: ID3D12Resource,
    size: ([u32; 2], DXGI_FORMAT),
    /// What was there before and what is there now, in turn, both to be written.
    history: [ID3D12Resource; 2],
    render: [u32; 2],
    now: usize,
    last: Option<Instant>,
}

#[derive(Default)]
struct All {
    pass: Option<Pass>,
    kept: Option<Kept>,
    refused: bool,
}

static ALL: Mutex<Option<All>> = Mutex::new(None);
/// Those that lists on their way may still use.
static LEFT: Left<Kept> = Left::new("reflection_sparkles");

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Kept {}

impl Kept {
    fn new(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, size: ([u32; 2], DXGI_FORMAT), render: [u32; 2]) -> Result<Kept, String> {
        let history = [texture(device, render, DXGI_FORMAT_R32_UINT)?, texture(device, render, DXGI_FORMAT_R32_UINT)?];
        history.iter().for_each(|h| turn(list, h, Is::Home, Is::Written));
        Ok(Kept { ours: texture(device, size.0, size.1)?, size, history, render, now: 0, last: None })
    }
}

fn words(of: &Picture, render: [u32; 2], clamps: &Clamps, known: bool) -> [u32; WORDS] {
    let exposure = Some(of.pre_exposure).filter(|e| e.is_finite() && *e > 0.0).unwrap_or(1.0);
    let scale = of.vectors_scale.map(|s| if s == 0.0 { 1.0 } else { s });
    // (The usual engine's own number is for its past; one that the variable says is what is wanted.)
    let stays = if clamps.alpha == rule::DEFAULT_ALPHA { STAYS } else { clamps.alpha };
    [
        render[0],
        render[1],
        scale[0].to_bits(),
        scale[1].to_bits(),
        // (Without a bound above, for the one below alone: nothing is so bright.)
        clamps.high.unwrap_or(1e30).to_bits(),
        stays.to_bits(),
        (1.0 / exposure).to_bits(),
        if known { KNOWN } else { 0 } | if of.inverted { INVERTED } else { 0 },
        of.roughest.to_bits(),
        clamps.low.map_or(0.0, |low| 1.0 / low).to_bits(),
    ]
}

/// Nobody has use for it now: what it holds goes once the card is through.
fn rest() {
    if let Some(all) = held(&ALL).as_mut() {
        LEFT.put(all.kept.take());
    }
    drop(LEFT.done());
}

/// Records it into `list`, which is open. The texture the upscaler is to get in the place of the engine's, at home; none: the engine's own.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, of: &Picture) -> Option<ID3D12Resource> {
    let Some(clamps) = rule::settings().filter(|_| !of.vectors_at_output) else {
        rest();
        return None;
    };
    let mut all = held(&ALL);
    let all = all.get_or_insert_default();
    drop(LEFT.done());
    if all.refused {
        return None;
    }
    // SAFETY: a plain question.
    let desc = unsafe { of.colour.0.GetDesc() };
    let size = ([desc.Width as u32, desc.Height], of.colour.1);
    let render = [0, 1].map(|i| of.render[i].min(size.0[i]).max(1));
    if !all.kept.as_ref().is_some_and(|kept| kept.size == size && kept.render == render) {
        LEFT.put(all.kept.take());
    }
    let made = (|| {
        if all.pass.is_none() {
            all.pass = Some(Pass::new(device, PROGRAM, WORDS as u32, 4, 3)?);
        }
        if all.kept.is_none() {
            all.kept = Some(Kept::new(device, list, size, render)?);
        }
        Ok::<_, String>(())
    })();
    if let Err(why) = made {
        tracing::warn!("calmer reflections: they are as the engine has them until the next start: {why}");
        all.refused = true;
        return None;
    }
    let (Some(pass), Some(kept)) = (&mut all.pass, &mut all.kept) else { return None };
    let known = !of.reset && kept.last.replace(Instant::now()).is_some_and(|last| last.elapsed() <= GAP);
    // SAFETY: plain questions.
    let [depth, vectors] = [of.depth, of.vectors].map(|t| (t, plain(unsafe { t.GetDesc() }.Format)));
    let (before, after) = (&kept.history[kept.now], &kept.history[1 - kept.now]);
    turn(list, &kept.ours, Is::Home, Is::Written);
    // (What the run before wrote is there.)
    kept.history.iter().for_each(|h| turn(list, h, Is::Written, Is::Written));
    let reads = [Some(of.colour), Some(depth), Some(vectors), Some((of.surface, FACES))];
    let writes = [(&kept.ours, size.1), (before, DXGI_FORMAT_R32_UINT), (after, DXGI_FORMAT_R32_UINT)];
    pass.run(device, list, &words(of, render, &clamps, known), &reads, &writes, render.map(|n| n.div_ceil(8)));
    turn(list, &kept.ours, Is::Written, Is::Home);
    kept.now = 1 - kept.now;
    Some(kept.ours.clone())
}

#[cfg(test)]
#[path = "sparkles_tests.rs"]
mod tests;
