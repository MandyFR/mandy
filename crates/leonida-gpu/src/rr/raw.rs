//! The title's reflections given to DLSS Ray Reconstruction as their rays gave them
//! (`LEONIDA_RR_RAW_REFLECTIONS`, F1's `raw_reflections`; off by default, with no effect, no cost and
//! no memory of the card while it is off or ray reconstruction does not run).
//!
//! The title makes its reflections for its own filters: a ray for every fourth pixel at most, many
//! of those left out by a budget, a blur over the rest, a history on top. Ray reconstruction then
//! cleans a picture that is smeared already, and its reflections stay soft. Raw, the title sends a
//! ray for every pixel a reflection shows on and keeps no history, its filters step aside, and the
//! network averages the samples itself, by the surface, the roughness and how far each ray went.
//!
//! What goes into it:
//! - **the title's own choices**, which the runtime makes for it ([`Title`]): the reflections on the
//!   full grid from a frame reset on, no blur, no upscale of them, a history cut at every frame, and
//!   what the screen shows of what a ray hit lit as the picture is all the same (not so, and none
//!   looked for there, with `LEONIDA_RR_RAW_ON_SCREEN=0`: [`on_screen`]);
//! - **six of its programs in a second translation** (`leonida_shader::emit::raw_reflections`):
//!   random numbers that do not come back every eight frames, and no budget. Made on threads of
//!   their own, beside the title's, when those are first bound with this on ([`program`]), so nobody's
//!   shaders are made again for it;
//! - **passes of ours behind the programs that gather each layer over time** ([`gathered`],
//!   `raw/*.hlsl`): over what the title gathered they write the samples themselves, the scene's
//!   weighed as the title weighs them (a lone bright one is a dot otherwise), and keep how far the
//!   rays went ([`given`]) and the panes of glass, which are in no other guide ([`glass`]);
//! - **the grain of dull surfaces** taken out on the way ([`grain`]): each of their pixels gets the
//!   average of the rays of its surface around it, no wider than the surface spreads what it reflects.
//!   Ray reconstruction leaves much of that grain at rest. What reflects sharply is as its rays gave it.
//!
//! When, is decided as the title's render thread begins a frame ([`frame_begins`], [`turns`]).
//! Nothing that fails stops the picture: without a pass's inputs the title's own output stands, and
//! what is said of it is in the log. One line says when the reflections given to ray reconstruction
//! are raw, and one, with the reason, when they are not any more ([`said`]).
//!
//! **Memory of the card**: 14 bytes a pixel of the render's size (ten without [`grain`]), of textures
//! made at the first frame that is raw and let go when it is turned off ([`textures`]): 28 MB at
//! 1920x1080, 49 MB at 2560x1440 and 111 MB at 3840x2160, less the copies of the distances that are not made meanwhile
//! ([`hit`]). The title's own textures of its reflections are the full grid's besides, as with
//! `LEONIDA_FULL_REFLECTIONS`.
//!
//! What is left out: views of another size than the scene's (mirrors, portraits), and pixels of a
//! surface the title sends no ray for.
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

mod passes;
mod textures;
mod turns;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::decode::{self, Decoded};
use super::hit;
use crate::descriptor::View;
use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::HostPipeline;
use crate::raw_shadows::Made;
use crate::resource::HostTexture;
use passes::{Of, Read, Run};
use textures::Which;
use turns::{Answers, Now, Turns};

/// The title's side of it (`apps/leonida` `raw_reflections.rs`), for a build it is known of.
pub struct Title {
    /// Before the title sets anything up, at its start or at a frame reset: its reflections on the full
    /// grid from here on, or as the title has them. Why not, where it cannot.
    pub grid: fn(bool) -> Result<(), &'static str>,
    /// As its render thread begins a frame: the frame's reflections go raw, or as the title has them; and
    /// whether rays may find what they hit on the screen, as the title decides ([`on_screen`]). Called at
    /// every frame that is raw and at the first that is not.
    pub frame: fn(bool, bool),
}

static TITLE: OnceLock<Result<Title, &'static str>> = OnceLock::new();

/// Tells of the title's side, or why there is none. Before the title runs.
pub fn provide(title: Result<Title, &'static str>) {
    let _ = TITLE.set(title);
}

/// The player asks for them.
static ASKED: AtomicBool = AtomicBool::new(false);
/// They are asked for, or something of the title's is not back yet: nothing else here is looked at
/// before that.
static ARMED: AtomicBool = AtomicBool::new(false);
/// The frame the title records goes raw.
static LIVE: AtomicBool = AtomicBool::new(false);
/// A program or a pass could not be made: not raw for the rest of the run.
static BARRED: Mutex<Option<&'static str>> = Mutex::new(None);

struct State {
    turns: Turns,
    answers: Answers,
    /// When the title was last asked for a reset it has not made.
    asked_at: Option<std::time::Instant>,
}

static STATE: Mutex<State> = Mutex::new(State { turns: Turns::TITLES, answers: Answers::NONE, asked_at: None });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// On or off from the next frames (the settings).
pub fn ask(on: bool) {
    if ASKED.swap(on, Relaxed) == on {
        return;
    }
    if on {
        ARMED.store(true, Relaxed);
    }
    tracing::info!(on, "raw reflections: {}", if on { "asked for (LEONIDA_RR_RAW_REFLECTIONS)" } else { "off" });
}

pub fn asked() -> bool {
    ASKED.load(Relaxed)
}

/// Rays of the opaque scene look for what they hit on the screen first, where the title has them do so, and
/// a hit in the title's tree of triangles that the screen shows takes its light from there, as on the
/// console: it is lit as the picture is, by every lamp, and brought along by its own motion from the frame
/// before. What is not on the screen is lit by the lamps that tree's light is made of alone, and a hoarding
/// far from them is black in a puddle.
static ON_SCREEN: OnceLock<AtomicBool> = OnceLock::new();

fn screen() -> &'static AtomicBool {
    ON_SCREEN.get_or_init(|| AtomicBool::new(leonida_core::switch::on_by_default("LEONIDA_RR_RAW_ON_SCREEN")))
}

/// Whether they do (`LEONIDA_RR_RAW_ON_SCREEN`; on).
pub fn on_screen() -> bool {
    screen().load(Relaxed)
}

/// From the next frame on.
pub fn ask_on_screen(on: bool) {
    if screen().swap(on, Relaxed) != on {
        let what = if on { "are looked for there first, as the title has it" } else { "are the rays' alone" };
        tracing::info!(on, "raw reflections: hits on the screen {what} (LEONIDA_RR_RAW_ON_SCREEN)");
    }
}

/// Whether the grain of dull surfaces is taken out (`LEONIDA_RR_RAW_GRAIN`; on). Read once.
pub(crate) fn grain() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_RR_RAW_GRAIN"))
}

/// Whether [`crate::draw`] has programs to look up: one relaxed load, false for all of a run without.
#[inline(always)]
pub(crate) fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// Whether the frame being recorded goes raw: one relaxed load.
#[inline(always)]
pub(crate) fn live() -> bool {
    LIVE.load(Relaxed)
}

/// Not in this run any more.
fn bar(why: &'static str) {
    let mut barred = BARRED.lock().unwrap_or_else(|e| e.into_inner());
    if barred.is_none() {
        *barred = Some(why);
        tracing::warn!("raw reflections: not in this run: {why}");
    }
}

fn now(state: &State) -> Now {
    let barred = *BARRED.lock().unwrap_or_else(|e| e.into_inner());
    let title = match TITLE.get() {
        Some(Ok(_)) => None,
        Some(Err(why)) => Some(*why),
        None => Some("the title's side of it is not there"),
    };
    let passes = passes::made();
    // (Their words would be beside their own places from there on: stripes.)
    use leonida_shader::emit::raw_reflections;
    let many = !raw_reflections::places_whole() && crate::dlss::last_render_size().is_some_and(raw_reflections::uncounted);
    let many = many.then_some("a picture of so many pixels has them from the next start on");
    Now {
        asked: ASKED.load(Relaxed),
        barred: barred.or(title).or(passes.and_then(Result::err)).or(many),
        cleaned: super::wanted() && crate::dlss::upscaler() == crate::dlss::DLSS,
        made: BUDGET_MADE.load(Relaxed) && passes.is_some_and(|made| made.is_ok()),
        settled: state.answers.settled,
    }
}

/// The title's render thread begins a frame: how its reflections go.
pub(crate) fn frame_begins() {
    if !armed() {
        return;
    }
    let mut state = state();
    let now = now(&state);
    if Turns::wants(&now) {
        passes::prepare();
    }
    let was = state.turns;
    if state.turns.frame(&now) {
        // (A reset takes about a second: it is not asked for at every frame until it comes.)
        const AGAIN: std::time::Duration = std::time::Duration::from_secs(3);
        let instant = std::time::Instant::now();
        if state.asked_at.is_none_or(|at| instant.duration_since(at) >= AGAIN) && crate::dlss::reset_again() {
            state.asked_at = Some(instant);
        }
    } else {
        state.asked_at = None;
    }
    let turns = state.turns;
    drop(state);
    if let Some(Ok(title)) = TITLE.get()
        && (turns.live || was.live)
    {
        (title.frame)(turns.live, on_screen());
    }
    LIVE.store(turns.live, Relaxed);
    if turns.live {
        if !was.live {
            // (Nothing is copied from here on, and what was is as much memory as ours takes.)
            hit::release_copies();
        }
        return;
    }
    if (was.live || now.asked)
        && let Some(why) = turns.why_not(&now)
    {
        said(Said::Not(why));
    }
    // (Kept for a frame or two that ray reconstruction does not upscale.)
    if !Turns::wants(&now) {
        textures::release();
        if !now.asked && !turns.grid {
            ARMED.store(false, Relaxed);
        }
    }
}

/// Before the title runs, its settings loaded and its side told ([`provide`]): asked for from the start,
/// they are what its first set-up is for, and no reset is needed on the way.
pub fn from_the_start() {
    if armed() {
        set_up(&mut state());
    }
}

/// The title's frame reset begins: what it sets up from here on.
pub(crate) fn resetting() {
    if !armed() {
        return;
    }
    set_up(&mut state());
    // The render's size may be another from here.
    textures::release();
}

/// The title is about to set its reflections up: for every pixel where that is wanted, or as it has them.
fn set_up(state: &mut State) {
    let wanted = Turns::wants(&now(state));
    if wanted != state.turns.grid
        && let Some(Ok(title)) = TITLE.get()
    {
        match (title.grid)(wanted) {
            Ok(()) => {
                state.turns.grid = wanted;
                tracing::info!(
                    whole_places = leonida_shader::emit::raw_reflections::places_whole(),
                    "raw reflections: the title sets its reflections up {}",
                    if wanted { "for every pixel" } else { "as it has them" }
                );
            }
            Err(why) => bar(why),
        }
    }
}

/// Ray reconstruction upscaled a frame (`yes`), or something in its place did.
pub(super) fn answered(yes: bool) {
    if armed() {
        state().answers.next(yes);
    }
}

/// Ray reconstruction does not answer any more: what is held goes.
pub(super) fn idle() {
    if armed() {
        textures::release();
    }
}

// ---- the title's programs in their second translation ----

/// One of them, met with the root signature of its host pipeline (held, so that its address names no
/// other).
struct Sibling {
    hash: u64,
    root: ID3D12RootSignature,
    raw: Arc<OnceLock<Option<Made>>>,
}
// SAFETY: a root signature is free-threaded; the entries live behind a mutex.
unsafe impl Send for Sibling {}

static SIBLINGS: Mutex<Vec<Sibling>> = Mutex::new(Vec::new());
/// The budget's is made: without it three rays in four are left out, and their pixels are holes.
static BUDGET_MADE: AtomicBool = AtomicBool::new(false);

/// The number of a program's fingerprint, if it has a second translation.
fn sibling_of(hash: &str) -> Option<u64> {
    let hash = u64::from_str_radix(hash, 16).ok()?;
    leonida_shader::emit::raw_reflections::PROGRAMS.contains(&hash).then_some(hash)
}

/// The pipeline to bind in place of compute pipeline `p`'s own for a raw frame: none for any other
/// program, or while its second one is not made (which is begun here, once they are asked for).
pub(crate) fn program(p: &HostPipeline) -> Option<Made> {
    let stage = p.stages.first()?;
    let hash = sibling_of(&stage.shader.hash)?;
    let mut siblings = SIBLINGS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(met) = siblings.iter().find(|s| s.hash == hash && s.root == p.root) {
        return met.raw.get().and_then(Option::as_ref).filter(|_| live()).cloned();
    }
    let raw = Arc::new(OnceLock::new());
    siblings.push(Sibling { hash, root: p.root.clone(), raw: raw.clone() });
    drop(siblings);
    let budget = hash == leonida_shader::emit::raw_reflections::BUDGET;
    if stage.translated().replaced {
        // Its hand-written program stands: this one was not asked for when the replacements were read.
        let _ = raw.set(None);
        if budget {
            bar("the program of the rays' budget is a replacement's");
        } else {
            tracing::info!("raw reflections: program {hash:016x} goes its raw way from the next start on");
        }
        return None;
    }
    struct Root(ID3D12RootSignature);
    // SAFETY: a root signature is free-threaded.
    unsafe impl Send for Root {}
    let root = Root(p.root.clone());
    let shader = stage.shader.clone();
    let made = raw.clone();
    let spawned = std::thread::Builder::new().name(format!("raw reflections {hash:016x}")).spawn(move || {
        let root = root;
        let pso = sibling(&shader, &root.0);
        match &pso {
            Ok(_) => tracing::info!("raw reflections: program {hash:016x} made"),
            Err(why) => {
                tracing::warn!("raw reflections: program {hash:016x} stays as the title has it: {why}");
                if budget {
                    bar("the program of the rays' budget has no second translation");
                }
            }
        }
        let there = pso.is_ok();
        let _ = made.set(pso.ok().map(Made));
        if budget && there {
            BUDGET_MADE.store(true, Relaxed);
        }
    });
    if spawned.is_err() {
        let _ = raw.set(None);
        if budget {
            bar("no thread to make the program of the rays' budget on");
        }
    }
    None
}

/// The second translation of `shader` as a pipeline under `root`, the first one's root signature.
fn sibling(shader: &crate::pipeline::Shader, root: &ID3D12RootSignature) -> Result<ID3D12PipelineState, String> {
    use leonida_shader::emit::HostShader;
    let first = shader.translated().ok_or("the title's own does not translate")?;
    let raw = leonida_shader::emit::raw_reflections::raw(|| crate::shader_cache::host_shader(shader.container()))?;
    let bound = |of: &HostShader| HostShader { dxil: Vec::new(), ..of.clone() };
    if bound(&raw) != bound(&first.host) {
        return Err("it is bound otherwise than the title's own".to_owned());
    }
    crate::raw_shadows::make(root, &raw.dxil).map_err(|e| e.to_string())
}

// ---- behind the title's programs ----

/// The layers of the title's reflections, by the program that gathers each over time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    Scene,
    Glass,
    Water,
}

impl Layer {
    /// By the program's fingerprint.
    pub(crate) fn of(program: &str) -> Option<Layer> {
        match program {
            // CS_TemporalResolveOpaque_FrameStatistics
            "4031c6c05fa7ec48" => Some(Layer::Scene),
            // CS_TemporalResolveAlpha
            "1069ceb574bc92ca" => Some(Layer::Glass),
            // CS_TemporalResolveWater
            "441c0b3940ddfa2d" => Some(Layer::Water),
            _ => None,
        }
    }

    /// Where the title's frame constants have the size of the view the layer is for: two floats.
    fn screen_at(self) -> u32 {
        match self {
            Layer::Scene => 0x30,
            Layer::Glass => 0x40,
            Layer::Water => 0x50,
        }
    }
}

/// Views of the title's: a root table, and the dwords into it.
type Place = (usize, u64);
/// The scene's: samples, how far their rays went, the surfaces, the exposure, and where the light goes:
/// as it is, or packed in 32 bits (the title writes the one or the other, by a word of its frame's
/// constants, which the passes ask too).
const SAMPLES: Place = (1, 48);
const WENT: Place = (1, 40);
const MATERIAL: Place = (1, 96);
const EXPOSURE: Place = (0, 688);
const LIGHT: [Place; 2] = [(1, 120), (1, 136)];
/// The water's and the glass's: how far, the words of their rays, the samples, and where the light goes.
const LAYER_WENT: Place = (1, 16);
const LAYER_WORDS: Place = (1, 40);
const LAYER_SAMPLES: Place = (1, 72);
const LAYER_LIGHT: [Place; 2] = [(1, 80), (1, 88)];
/// The panes of glass (the title's surface word and its depth), and the scene's depth.
const PANES: Place = (0, 936);
const DEPTH: Place = (0, 752);

/// Numbers of the title's that the passes read, and how many of their bytes: the frame's constants, and
/// the two exposures its samples are made and gathered at. The second are no constants: they are the first
/// element of a buffer of 16-byte elements that its programs write and read ([`shown`]).
pub(crate) const FRAME: (Place, u32) = (hit::CONSTANTS, 0x2A4);
pub(crate) const EXPOSURES: (Place, u32) = ((0, 176), 8);
/// The camera of the scene's program, by which it makes a distance of its depth and finds the way through a
/// pixel: what [`grain`] goes by.
pub(crate) const CAMERA: (Place, u32) = ((1, 8), 0x34);

/// The title memory `view` has a program read, if it is of constants or of a buffer: address, bytes.
pub(crate) fn shown(view: &View) -> Option<(u64, u64)> {
    let (address, len) = match view {
        View::Constant(address, len) => (*address, u64::from(*len)),
        View::Shader(..) | View::Placed(false, ..) => crate::descriptor::host::buffer_range(view)?,
        _ => return None,
    };
    (address != 0 && len != 0).then_some((address, len))
}

/// Where the card reads the title's constants of a dispatch, as its own program did: the buffer, and the
/// byte there. The scene's program alone has exposures and, where [`grain`] asks for it, a camera.
pub(crate) struct Numbers {
    pub(crate) frame: Option<(ID3D12Resource, u64)>,
    pub(crate) exposures: Option<(ID3D12Resource, u64)>,
    pub(crate) camera: Option<(ID3D12Resource, u64)>,
}

impl Numbers {
    fn read(&self) -> [passes::Bytes<'_>; 3] {
        let all = [(&self.frame, FRAME.1), (&self.exposures, EXPOSURES.1), (&self.camera, CAMERA.1)];
        all.map(|(numbers, len)| numbers.as_ref().map(|(buffer, at)| (buffer, *at, len)))
    }

    /// Whether `layer`'s are all there.
    fn known(&self, layer: Layer) -> Result<(), &'static str> {
        self.frame.as_ref().ok_or("the title's constants for them are not where the card reads them")?;
        if layer == Layer::Scene {
            self.exposures.as_ref().ok_or("the title's exposures for them are in no buffer that is known")?;
        }
        Ok(())
    }
}

/// The root constants of a pass over `size` pixels for `layer`, with the `outputs` that are there for its
/// light (`PACKED`, `PLAIN`: raw/common.hlsl).
fn words(size: [u32; 2], layer: Layer, outputs: u32) -> [u32; passes::WORDS] {
    let mut words = [0; passes::WORDS];
    words[..4].copy_from_slice(&[size[0], size[1], layer.screen_at(), outputs]);
    words
}
const PACKED: u32 = 1;
const PLAIN: u32 = 2;

/// What `crate::draw` tells of a dispatch of the title's: its views by place, followed to the texture
/// made for them where the title placed one.
pub(crate) type Views<'a> = &'a dyn Fn(Place) -> Option<View>;
/// The count a dispatch of the title's went by: a buffer, and its byte there.
pub(crate) type Count<'a> = Option<(&'a ID3D12Resource, u64)>;

/// A texture of the title's as a program that just ran had it bound.
struct Bound {
    copy: Arc<HostTexture>,
    words: Option<[u32; 10]>,
}

impl Bound {
    fn read(&self) -> Read<'_> {
        let desc = match &self.words {
            Some(words) => crate::descriptor::host::srv_desc(words),
            // SAFETY: a live texture's description.
            None => decode::srv(readable(unsafe { self.copy.texture.GetDesc() }.Format)),
        };
        Some((&self.copy.texture, desc))
    }
}

/// The format a texture without a description of its own is read as.
fn readable(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R32_TYPELESS => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        other => other,
    }
}

/// Whether `words`, a view's description, is of the first level of a texture of one layer.
fn plain_input(words: &[u32; 10]) -> bool {
    let [_, dimension, _, _, first_level, _, plane, ..] = *words;
    dimension == D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32 && first_level == 0 && plane == 0
}

/// The same of a view that is written.
fn plain_output(words: &[u32; 10]) -> bool {
    let [_, dimension, level, plane, ..] = *words;
    dimension == D3D12_UAV_DIMENSION_TEXTURE2D.0 as u32 && level == 0 && plane == 0
}

/// What the title's program read at `place`, or `missing`.
fn input(views: Views<'_>, place: Place, missing: &'static str) -> Result<Bound, &'static str> {
    let Some(View::Shader(resource, words)) = views(place) else { return Err(missing) };
    if words.as_ref().is_some_and(|d| !plain_input(d)) {
        return Err(missing);
    }
    // What the title wrote through another view of the same memory is in that one's texture.
    let resource = crate::resource::alias_of(resource as This).unwrap_or(resource as This);
    let copy = crate::resource::host_copy(resource).ok_or(missing)?;
    let words = words.filter(|d| d[0] != 0);
    if let Some(words) = &words {
        use crate::resource::family;
        // SAFETY: a live texture's description.
        let made = unsafe { copy.texture.GetDesc() }.Format.0 as u32;
        let seen = crate::resource::pc_format(words[0]);
        if seen != made && family(seen) != family(made) && !copy.casts().contains(&seen) {
            return Err("a texture of theirs cannot be read as the title reads it");
        }
    }
    Ok(Bound { copy, words })
}

/// Where a layer's light goes. The title's program has just written one of the two, by a word of its
/// constants, and the pass writes that one and no other: what the other place holds is not looked at.
struct Lights {
    packed: Option<Arc<HostTexture>>,
    plain: Option<(Arc<HostTexture>, DXGI_FORMAT)>,
}

impl Lights {
    fn outputs(&self) -> u32 {
        u32::from(self.packed.is_some()) * PACKED | u32::from(self.plain.is_some()) * PLAIN
    }

    /// The passes' two first outputs.
    fn writes(&self) -> [Option<(&ID3D12Resource, DXGI_FORMAT)>; 5] {
        let packed = self.packed.as_ref().map(|light| (&light.texture, DXGI_FORMAT_R32_UINT));
        let plain = self.plain.as_ref().map(|(light, format)| (&light.texture, *format));
        [packed, plain, None, None, None]
    }

    fn held(self) -> impl Iterator<Item = Arc<HostTexture>> {
        self.packed.into_iter().chain(self.plain.map(|(light, _)| light))
    }
}

/// The two of `places`, as it is and packed; an error where neither is a texture that is known.
fn lights(views: Views<'_>, places: [Place; 2]) -> Result<Lights, &'static str> {
    let written = |place: Place| {
        let Some(View::Unordered(resource, 0, words)) = views(place) else { return None };
        if resource == 0 || words.as_ref().is_some_and(|d| !plain_output(d)) {
            return None;
        }
        let copy = crate::resource::host_copy(resource as This)?;
        // SAFETY: a live texture's description.
        let desc = unsafe { copy.texture.GetDesc() };
        let whole = desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
            && desc.DepthOrArraySize == 1
            && desc.SampleDesc.Count == 1;
        whole.then_some((copy, desc.Format))
    };
    let [plain, packed] = places.map(written);
    let found = Lights {
        packed: packed.filter(|(_, made)| kept_packed(*made)).map(|(copy, _)| copy),
        plain: plain.and_then(|(copy, made)| Some((copy, kept_plain(made)?))),
    };
    if found.outputs() == 0 { Err("the texture their light goes to is not one that is known") } else { Ok(found) }
}

/// Whether a texture made as `made` holds the title's packed light.
fn kept_packed(made: DXGI_FORMAT) -> bool {
    matches!(made, DXGI_FORMAT_R32_UINT | DXGI_FORMAT_R32_TYPELESS)
}

/// How light is written as it is into a texture made as `made`, if it holds any.
fn kept_plain(made: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match made {
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_TYPELESS => Some(DXGI_FORMAT_R16G16B16A16_FLOAT),
        DXGI_FORMAT_R11G11B10_FLOAT => Some(DXGI_FORMAT_R11G11B10_FLOAT),
        _ => None,
    }
}

/// What was recorded of a frame, by the upscale it was recorded ahead of ([`super::next_upscale`]):
/// the title may record the next frame's reflections before it calls for this one's upscale.
#[derive(Clone, Copy)]
struct Noted([u64; 2]);

impl Noted {
    const NONE: Self = Noted([0; 2]);

    fn note(&mut self, at: u64) {
        if self.0[0] != at {
            self.0 = [at, self.0[0]];
        }
    }

    /// For upscale `now`: its own, or the one before it.
    fn of(&self, now: u64) -> bool {
        self.0.iter().any(|&at| at != 0 && now.saturating_sub(at) <= 1)
    }
}

/// The parts of a frame that are noted.
#[derive(Clone, Copy)]
enum Part {
    SceneLight,
    SceneRays,
    WaterRays,
    Panes,
}

static NOTED: Mutex<[Noted; 4]> = Mutex::new([Noted::NONE; 4]);

fn note(part: Part) {
    NOTED.lock().unwrap_or_else(|e| e.into_inner())[part as usize].note(super::next_upscale());
}

fn noted(part: Part, now: u64) -> bool {
    NOTED.lock().unwrap_or_else(|e| e.into_inner())[part as usize].of(now)
}

/// Why the scene's was last left as the title gathered it.
static LEFT: Mutex<Option<&'static str>> = Mutex::new(None);

/// What was last said of each layer: nothing yet, its samples went over what the title gathered (`None`),
/// or why not.
static LAYERS: Mutex<[Option<Option<&'static str>>; 3]> = Mutex::new([None; 3]);

/// `layer`'s samples went over what the title gathered, or did not (`why`): a line where that changed, with
/// what the title has at the places looked at (`has`). It is tried at every frame all the same.
fn told(layer: Layer, why: Option<&'static str>, has: impl FnOnce() -> String) {
    if layer == Layer::Scene {
        *LEFT.lock().unwrap_or_else(|e| e.into_inner()) = why;
    }
    if std::mem::replace(&mut LAYERS.lock().unwrap_or_else(|e| e.into_inner())[layer as usize], Some(why)) == Some(why) {
        return;
    }
    static CHANGES: AtomicU64 = AtomicU64::new(0);
    let changes = CHANGES.fetch_add(1, Relaxed) + 1;
    if !has_a_line(changes) {
        return;
    }
    match why {
        None => tracing::info!(?layer, has = %has(), "raw reflections: a layer's samples go over what the title gathered"),
        Some(why) => {
            tracing::info!(?layer, has = %has(), "raw reflections: a layer stays as the title gathered it: {why}");
        }
    }
}

/// What the title has at each of the places a layer goes by, for the log: the kinds and formats alone.
fn places_of(list: &HostList, layer: Layer, views: Views<'_>) -> String {
    let own: &[(&str, Place)] = match layer {
        Layer::Scene => &[
            ("samples", SAMPLES),
            ("went", WENT),
            ("material", MATERIAL),
            ("exposure", EXPOSURE),
            ("plain", LIGHT[0]),
            ("packed", LIGHT[1]),
            ("depth", DEPTH),
            ("camera", CAMERA.0),
        ],
        Layer::Water | Layer::Glass => &[
            ("samples", LAYER_SAMPLES),
            ("words", LAYER_WORDS),
            ("went", LAYER_WENT),
            ("plain", LAYER_LIGHT[0]),
            ("packed", LAYER_LIGHT[1]),
            ("panes", PANES),
            ("depth", DEPTH),
        ],
    };
    let numbers = [("frame", FRAME.0), ("exposures", EXPOSURES.0)];
    let all = own.iter().chain(&numbers).map(|&(name, place)| format!("{name}: {}", described(list, views(place))));
    all.collect::<Vec<_>>().join("; ")
}

fn described(list: &HostList, view: Option<View>) -> String {
    let Some(view) = view else { return "none".to_owned() };
    if let Some((_, bytes)) = shown(&view) {
        let kind = if matches!(view, View::Constant(..)) { "constants" } else { "a buffer read" };
        return format!("{kind}, {bytes} bytes");
    }
    let (kind, resource, words) = match &view {
        View::Shader(resource, words) => ("read", *resource, words),
        View::Unordered(resource, _, words) => ("written", *resource, words),
        View::Placed(unordered, resource, _) => {
            return format!("placed (written {unordered}), dimension {} format {}", resource[0], resource[8]);
        }
        _ => return "another kind".to_owned(),
    };
    let seen = words.map_or(0, |d| d[0]);
    let Some(copy) = crate::resource::host_copy(resource as This) else { return format!("{kind}, no texture of the host's") };
    // SAFETY: a live texture's description.
    let d = unsafe { copy.texture.GetDesc() };
    let layout = list.layout_of_now(&copy, 0);
    format!("{kind}, {}x{} made {} seen {seen} layout {layout:?}", d.Width, d.Height, d.Format.0)
}

/// Behind the title's program that gathers `layer` over time, on `list`, with its views as they still
/// are, its constants and the count its dispatch went by, if by one: the samples over what it gathered.
/// Leaves the list in a state of ours.
pub(crate) fn gathered(list: &HostList, layer: Layer, views: Views<'_>, numbers: &Numbers, count: Count<'_>) {
    // Before the first dispatch of the upscaler there is no frame to guide.
    let Some(render) = crate::dlss::last_render_size() else { return };
    crate::cardzones::own(list, "layer: raw reflections");
    let done = numbers.known(layer).and_then(|()| match layer {
        Layer::Scene => scene(list, views, numbers, render, count),
        Layer::Water => light(list, layer, views, numbers, render, count),
        // (The panes without their light, and their light without the panes, are worth having.)
        Layer::Glass => light(list, layer, views, numbers, render, count).and(panes(list, views, numbers, render, count)),
    });
    told(layer, done.err(), || places_of(list, layer, views));
    for (buffer, _) in [&numbers.frame, &numbers.exposures, &numbers.camera].into_iter().flatten() {
        list.keep(buffer);
    }
}

/// The scene's light, and how far its rays went.
fn scene(
    list: &HostList,
    views: Views<'_>,
    numbers: &Numbers,
    render: [u32; 2],
    count: Count<'_>,
) -> Result<(), &'static str> {
    let layer = Layer::Scene;
    let samples = input(views, SAMPLES, "their samples are not bound")?;
    let went = input(views, WENT, "how far their rays went is not bound")?;
    let material = input(views, MATERIAL, "their surfaces are not bound")?;
    let exposure = input(views, EXPOSURE, "the title's exposure is not bound")?;
    let lights = lights(views, LIGHT)?;
    let run = Run {
        of: Of::Weighed,
        size: render,
        words: words(render, layer, lights.outputs()),
        reads: [samples.read(), went.read(), material.read(), exposure.read(), None],
        bytes: numbers.read(),
        writes: lights.writes(),
        ours: &[],
        resting: hit::REST,
    };
    let averaged = grain().then(|| averaged(list, views, numbers, &run, count));
    if let Some(Err(why)) = averaged {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::warn!("raw reflections: dull surfaces keep their grain: {why} (said once)"));
    }
    if averaged != Some(Ok(())) {
        passes::record(list, &run, count)?;
    }
    note(Part::SceneLight);
    let done = distances(list, layer, &went, numbers, render, count);
    for held in [samples.copy, went.copy, material.copy, exposure.copy].into_iter().chain(lights.held()) {
        list.hold(Box::new(held));
    }
    done
}

/// The scene's light as `weighed` would write it, and the grain of its dull surfaces taken out ([`grain`]).
/// An error comes before anything is recorded.
fn averaged(
    list: &HostList,
    views: Views<'_>,
    numbers: &Numbers,
    weighed: &Run<'_>,
    count: Count<'_>,
) -> Result<(), &'static str> {
    numbers.camera.as_ref().ok_or("the title's camera for them is not where the card reads it")?;
    let depth = input(views, DEPTH, "the scene's depth is not bound")?;
    // SAFETY: a live texture's description.
    let made = unsafe { depth.copy.texture.GetDesc() }.Format;
    let read = decode::srv(hit::depth_view_format(made).ok_or("the scene's depth cannot be read")?);
    let average = textures::take(Which::Average, weighed.size).ok_or("no texture for the average")?;
    let between = [&average.of];
    let [first, second] = averages(weighed, (&depth.copy.texture, read), &average.of, &between);
    passes::record(list, &first, count)?;
    list.hold(Box::new((average.clone(), depth.copy.clone())));
    // (Without the second the first stands, whole.)
    if let Err(why) = passes::record(list, &second, count) {
        tracing::debug!("raw reflections: the second average was left out: {why}");
    }
    Ok(())
}

/// The two passes in place of `weighed`: over the same, with the scene's `depth` and `average` between them.
fn averages<'a>(
    weighed: &Run<'a>,
    depth: (&'a ID3D12Resource, D3D12_SHADER_RESOURCE_VIEW_DESC),
    average: &'a ID3D12Resource,
    ours: &'a [&'a ID3D12Resource],
) -> [Run<'a>; 2] {
    let [samples, went, material, exposure, _] = weighed.reads;
    let [packed, plain, ..] = weighed.writes;
    let packed_light = DXGI_FORMAT_R32_UINT;
    let run = |of, reads, between, ours| Run {
        of,
        size: weighed.size,
        words: weighed.words,
        reads,
        bytes: weighed.bytes,
        writes: [packed, plain, between, None, None],
        ours,
        resting: weighed.resting,
    };
    [
        run(Of::Averaged, [samples, went, material, exposure, Some(depth)], Some((average, packed_light)), ours),
        run(Of::Wider, [Some((average, decode::srv(packed_light))), went, material, None, Some(depth)], None, &[]),
    ]
}

/// How far the rays of the scene or of the water went, into the texture for it.
fn distances(
    list: &HostList,
    layer: Layer,
    went: &Bound,
    numbers: &Numbers,
    render: [u32; 2],
    count: Count<'_>,
) -> Result<(), &'static str> {
    if !hit::armed() {
        return Ok(());
    }
    let (which, of, part) = match layer {
        Layer::Scene => (Which::Scene, Of::SceneRays, Part::SceneRays),
        _ => (Which::Water, Of::WaterRays, Part::WaterRays),
    };
    let ours = textures::take(which, render).ok_or("no texture for how far their rays went")?;
    list.hold(Box::new(ours.clone()));
    let run = Run {
        of,
        size: render,
        words: words(render, layer, 1),
        reads: [went.read(), None, None, None, None],
        bytes: numbers.read(),
        writes: [Some((&ours.of, ours.kind.format)), None, None, None, None],
        ours: &[&ours.of],
        resting: hit::REST,
    };
    passes::record(list, &run, count)?;
    note(part);
    Ok(())
}

/// The water's light, or the glass's; and how far the water's rays went.
fn light(
    list: &HostList,
    layer: Layer,
    views: Views<'_>,
    numbers: &Numbers,
    render: [u32; 2],
    count: Count<'_>,
) -> Result<(), &'static str> {
    let samples = input(views, LAYER_SAMPLES, "their samples are not bound")?;
    let rays = input(views, LAYER_WORDS, "the words of their rays are not bound")?;
    let lights = lights(views, LAYER_LIGHT)?;
    let run = Run {
        of: if layer == Layer::Water { Of::WaterLight } else { Of::GlassLight },
        size: render,
        words: words(render, layer, lights.outputs()),
        reads: [samples.read(), Some((&rays.copy.texture, decode::srv(DXGI_FORMAT_R32_UINT))), None, None, None],
        bytes: numbers.read(),
        writes: lights.writes(),
        ours: &[],
        resting: hit::REST,
    };
    passes::record(list, &run, count)?;
    for held in [samples.copy, rays.copy].into_iter().chain(lights.held()) {
        list.hold(Box::new(held));
    }
    if layer == Layer::Water {
        let went = input(views, LAYER_WENT, "how far their rays went is not bound")?;
        let done = distances(list, layer, &went, numbers, render, count);
        list.hold(Box::new(went.copy));
        done?;
    }
    Ok(())
}

/// The panes of glass in front of the scene, kept for [`glass`].
fn panes(
    list: &HostList,
    views: Views<'_>,
    numbers: &Numbers,
    render: [u32; 2],
    count: Count<'_>,
) -> Result<(), &'static str> {
    let layer = Layer::Glass;
    let panes = input(views, PANES, "the panes are not bound")?;
    let depth = input(views, DEPTH, "the scene's depth is not bound")?;
    // SAFETY: descriptions of live textures.
    let [panes_kept, depth_kept] = [&panes, &depth].map(|b| unsafe { b.copy.texture.GetDesc() }.Format);
    if !matches!(panes_kept, DXGI_FORMAT_R32G32_UINT | DXGI_FORMAT_R32G32_TYPELESS) {
        return Err("the panes are not kept as known");
    }
    let depth_format = hit::depth_view_format(depth_kept).ok_or("the scene's depth cannot be read")?;
    let went = input(views, LAYER_WENT, "how far their rays went is not bound")?;
    let ours = textures::take(Which::Panes, render).zip(textures::take(Which::PaneRays, render));
    let (ours, far) = ours.ok_or("no texture for the panes")?;
    list.hold(Box::new((ours.clone(), far.clone())));
    let run = Run {
        of: Of::Panes,
        size: render,
        words: words(render, layer, 1),
        reads: [
            Some((&panes.copy.texture, decode::srv(DXGI_FORMAT_R32G32_UINT))),
            Some((&depth.copy.texture, decode::srv(depth_format))),
            went.read(),
            None,
            None,
        ],
        bytes: numbers.read(),
        writes: [Some((&ours.of, ours.kind.format)), Some((&far.of, far.kind.format)), None, None, None],
        ours: &[&ours.of, &far.of],
        resting: hit::REST,
    };
    passes::record(list, &run, count)?;
    note(Part::Panes);
    for held in [panes.copy, depth.copy, went.copy] {
        list.hold(Box::new(held));
    }
    Ok(())
}

// ---- ahead of the upscale ----

/// The distances of upscale `now` of a `render` frame, where its reflections are raw; none where they
/// are the title's ([`hit::for_upscale`] has its own then).
pub(super) fn given(now: u64, render: [u32; 2]) -> Option<hit::Given> {
    if !live() {
        return None;
    }
    let of = |part, which| Some((now, textures::held(which, render).filter(|_| noted(part, now))?));
    Some(hit::Given::of(of(Part::SceneRays, Which::Scene), of(Part::WaterRays, Which::Water)))
}

/// Behind every other pass over the guides of upscale `now`: the panes of glass over them. `vectors`
/// are the title's motion vectors, readable by a compute shader. Leaves the list's heaps, root
/// signature and pipeline changed, as those do.
pub(crate) fn glass(list: &HostList, guides: &Decoded, vectors: Option<&ID3D12Resource>, camera: &[[[f32; 4]; 4]; 2], now: u64) {
    if !live() || !noted(Part::Panes, now) {
        return;
    }
    let size = guides.size();
    let Some((panes, went)) = textures::held(Which::Panes, size).zip(textures::held(Which::PaneRays, size)) else { return };
    let distance = guides.hit.as_ref().map(|target| &target.texture);
    let moved = guides.motion.as_ref().zip(vectors.and_then(|vectors| {
        // SAFETY: a live texture's description.
        let format = unsafe { vectors.GetDesc() }.Format;
        Some((vectors, super::motion::vector_format(format)?))
    }));
    let motion = moved.as_ref().map(|(target, _)| &target.texture);
    let light = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let writes = [
        Some((&guides.albedo, light)),
        Some((&guides.normal_roughness, light)),
        Some((&guides.specular, light)),
        distance.map(|texture| (texture, DXGI_FORMAT_R16_FLOAT)),
        motion.map(|texture| (texture, DXGI_FORMAT_R16G16_FLOAT)),
    ];
    let ours: Vec<&ID3D12Resource> = writes.iter().flatten().map(|write| write.0).collect();
    let run = Run {
        of: Of::Glass,
        size,
        words: decode::constants(size, camera),
        reads: [
            Some((&panes.of, decode::srv(panes.kind.format))),
            Some((&went.of, decode::srv(went.kind.format))),
            moved.as_ref().map(|&(_, (vectors, format))| (vectors, decode::srv(format))),
            None,
            None,
        ],
        bytes: [None; 3],
        writes,
        ours: &ours,
        resting: decode::READ,
    };
    if let Err(why) = passes::record(list, &run, None) {
        return told(Layer::Glass, Some(why), String::new);
    }
    list.hold(Box::new((panes.clone(), went.clone())));
}

// ---- what is said ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Nothing,
    Given,
    Not(&'static str),
}

static SAID: Mutex<Said> = Mutex::new(Said::Nothing);
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// Whether the change numbered `changes` has a line: the first ones all, then one in fifty (a picture
/// that goes to and fro would fill the log).
fn has_a_line(changes: u64) -> bool {
    changes <= 40 || changes.is_multiple_of(50)
}

/// The reflections given to ray reconstruction are raw or not, and why not: a line where that changed.
fn said(is: Said) {
    if std::mem::replace(&mut *SAID.lock().unwrap_or_else(|e| e.into_inner()), is) == is {
        return;
    }
    let changes = CHANGES.fetch_add(1, Relaxed) + 1;
    if !has_a_line(changes) {
        return;
    }
    match is {
        Said::Given => {
            let [w, h] = crate::dlss::last_render_size().unwrap_or_default();
            tracing::info!(
                size = format_args!("{w}x{h}"),
                on_screen = on_screen(),
                grain_out = grain(),
                own_mb = textures::bytes() >> 20,
                changes,
                "raw reflections: given to Ray Reconstruction as their rays gave them"
            );
        }
        Said::Not(why) => tracing::info!(changes, "raw reflections: not given to Ray Reconstruction: {why}"),
        Said::Nothing => {}
    }
}

/// Ray reconstruction upscaled frame `now`: whether its reflections were raw.
pub(crate) fn evaluated(now: u64) {
    if !live() {
        return;
    }
    if noted(Part::SceneLight, now) {
        return said(Said::Given);
    }
    let why = *LEFT.lock().unwrap_or_else(|e| e.into_inner());
    said(Said::Not(why.unwrap_or("the title gathered none in the frame")));
}

/// A frame that asked for ray reconstruction got something else.
pub(super) fn fell_back(why: &'static str) {
    answered(false);
    if live() {
        said(Said::Not(why));
    }
}

/// For the settings menu.
pub fn status() -> String {
    if !asked() {
        return String::new();
    }
    let state = state();
    match state.turns.why_not(&now(&state)) {
        // (The one program of theirs that a hand-written one stands for: [`program`].)
        None if !leonida_shader::emit::raw_reflections::from_the_start() => {
            "Ray Reconstruction gets the reflections as their rays gave them; surfaces of mixed materials from the next \
             start on."
                .to_owned()
        }
        None => "Ray Reconstruction gets the reflections as their rays gave them.".to_owned(),
        Some(why) => format!("Not now: {why}."),
    }
}

#[cfg(test)]
mod tests;
