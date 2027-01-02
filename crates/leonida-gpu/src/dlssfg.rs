//! Frame generation between the title's presented frames, by one of two
//! generators: NVIDIA's DLSS frame generation, or AMD's FSR frame
//! generation ([`crate::fsrfg`]). How many frames are generated to each of
//! the title's (none, or one to five: 2x to 6x) and by which
//! generator are asked for at any time ([`ask`], [`ask_generator`], from the
//! layer's settings: at the start and from its menu), within what the
//! generator offers ([`offered`]: DLSS up to five, FSR one); off until
//! asked. Unless one is named, DLSS generates where NGX offers frame
//! generation, else FSR where AMD's runtime does. Either generator works
//! with either of the layer's upscalers: both answer the title's upscaler
//! dispatch, which gives frame generation its inputs.
//!
//! DittoSR's generator ([`Generator::Ditto`]) is the FSR path
//! ([`crate::fsrfg`]) on DittoSR's runtime ([`crate::ffx::Library::Ditto`]),
//! one frame to each of the title's. It is named, never the default.
//!
//! DLSS's feature is NGX's frame generation, made and evaluated through the
//! same core the upscaler uses ([`crate::dlss`]); nothing of NVIDIA's is
//! linked. FSR's context is made and driven through AMD's runtime
//! ([`crate::ffx`]). Both write into the same pictures of ours, and need
//! the same three things of each of the title's frames:
//!
//! - its depth and motion vectors, which the title names in its upscaler
//!   dispatch and may write again before its present: [`dispatched`] copies
//!   them, in the title's list where the dispatch stands, into textures of
//!   ours;
//! - its camera, read from the title's viewport record at the same point
//!   (through what `apps/leonida` set with [`set_camera_source`]);
//! - its final picture, which is what the title presents: [`present`].
//!
//! The title records a frame's dispatch, submits its lists and presents on
//! different threads, and it records the next frame while this one is still
//! to be presented; so what [`dispatched`] gathers waits by title list until
//! that list is submitted ([`submitted`], on the thread that also presents).
//!
//! At a present the frames between the last picture and this one are
//! generated on a list of ours and the first is shown at once; the others
//! and the title's own picture, kept in a texture of ours, are shown at
//! even steps of the title's frame time by a thread of ours ([`pacer`]).
//! The title's present call never waits for any of it.
//!
//! Where the title presents more planes than its picture (`crate::planes`:
//! its interface, of another size), frames are generated from the picture
//! alone, at its own size. The other planes are copied into textures of
//! ours at the present, since the title draws into its own again before
//! the last of the frame's pictures is shown, and every picture shown is
//! drawn over the window with those copies blended over it: the generated
//! ones carry the interface of the frame they lead up to, and no interface
//! goes through the generation.
//!
//! A count asked for is taken at the title's next present ([`switch`]),
//! the one point where nothing of ours is between two of its frames but
//! what still waits to be shown of the last, which every present catches
//! up with:
//!
//! - on: the presenting side ([`Presenting`]) is made there and the pacer
//!   started; inputs gathered before are let go, so the first frame
//!   generated to is one whose dispatch was copied after; the feature is
//!   made at the first frame with inputs;
//! - off: what waits of the last frame is caught up with, our lists are
//!   waited for, and the presenting side, the feature, our pictures and
//!   input copies are released; the title's presents go the plain way, as
//!   in a run that never had frame generation;
//! - from one count to another: the feature stays, since the count is
//!   given to it with each evaluation (`DLSSG.MultiFrameCount`), not at its
//!   making; our pictures are made again for the new count and its next
//!   evaluation starts anew;
//! - from one generator to the other: the other's feature is made at the
//!   next frame with inputs, and the one before goes once the lists that
//!   named it have run; the generation starts anew.
//!
//! A generator given up after failures ([`give_up`]) goes off at the next
//! present and stays off: a count asked of it later is not taken, and
//! [`offered`] says why; unless another than DLSS is named, the other
//! generates if it can ([`pick`]), else there is no frame generation. NGX
//! refusing DLSS's feature for any size or format ([`refused_at_any_size`])
//! gives DLSS up the same way: unless another generator is named, FSR takes over.
//! Any other feature a generator refuses to make is not asked of it again
//! for the same picture, render size and flags; it steps aside meanwhile,
//! and the other does not take over.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATES, ID3D12CommandAllocator, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain3;
use windows::core::Interface;

use crate::dlss::{Map, Params, init_result_text, result_text, succeeded};
use crate::host::{Host, HostList, transition};
use crate::object::This;

/// `NVSDK_NGX_Feature_FrameGeneration`.
const NGX_FEATURE_FRAME_GENERATION: i32 = 11;

/// The most frames generated to one of the title's (a 6x rate).
const MOST_GENERATED: u32 = 5;

/// The state our input copies are in between the lists that use them.
const INPUT_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// The state our pictures (the kept frame and the generated ones) are in
/// between the lists that use them: the two they are shown from, a copy
/// where a picture has the window's size and nothing lies over it, a draw
/// where not.
const PICTURE_REST: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_COPY_SOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);

/// The state our copies of the planes over the picture are in between the
/// lists that use them: the one they are drawn from.
const OVER_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;

/// Evaluations that fail in a row before a generator is given up for the
/// run.
const FAILURES_TO_GIVE_UP: u32 = 8;

/// The frames FSR generates to one of the title's: the one between two of
/// them (`frame-interpolation.md`).
const FSR_MOST: u32 = 1;

/// What generates the frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generator {
    /// NVIDIA's, through NGX.
    Dlss,
    /// AMD's, through its FidelityFX runtime ([`crate::fsrfg`]).
    Fsr,
    /// The layer's own, from the title's motion vectors ([`crate::mvfg`]).
    Mvfg,
    /// DittoSR's, through its runtime, on the same path as AMD's.
    Ditto,
}

impl Generator {
    const ALL: [Generator; 4] = [Generator::Dlss, Generator::Fsr, Generator::Mvfg, Generator::Ditto];

    fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Generator::Dlss => "DLSS",
            Generator::Fsr => "FSR",
            Generator::Mvfg => "MVFG",
            Generator::Ditto => "DittoSR",
        }
    }

    /// What the card's time in its generation goes under
    /// (`crate::cardzones`).
    fn card_name(self) -> &'static str {
        match self {
            Generator::Dlss => "layer: DLSS frame generation",
            Generator::Fsr => "layer: FSR frame generation",
            Generator::Mvfg => "layer: MVFG frame generation",
            Generator::Ditto => "layer: DittoSR frame generation",
        }
    }

    /// The FidelityFX runtime of a generator on the FSR path.
    fn library(self) -> crate::ffx::Library {
        match self {
            Generator::Ditto => crate::ffx::Library::Ditto,
            _ => crate::ffx::Library::Amd,
        }
    }
}

/// The count last given to [`ask`].
static ASKED: AtomicU32 = AtomicU32::new(0);

/// The generator last given to [`ask_generator`]: 1 DLSS, 2 FSR, 3 MVFG,
/// 4 DittoSR, 5 Intel XeSS (`crate::xefg`, chosen at start: none of the
/// layer's own generates), 0 the default.
static ASKED_GENERATOR: AtomicU32 = AtomicU32::new(0);

/// [`prepare`]'s findings by generator: the raw hardware/driver most frames
/// each generates to one of the title's, or why it is not there.
/// (`crate::mfg::effective_max_generated` is applied dynamically so late
/// `nvngx_dlssg.dll` loads on Ada/Blackwell are never frozen at 2x.)
static OFFERED: [OnceLock<Result<u32, String>>; 4] = [const { OnceLock::new() }; 4];

/// The versions of FSR frame generation AMD's runtime offers on the card,
/// newest first; and the one it runs for the last context made.
static FSR_VERSIONS: OnceLock<Vec<String>> = OnceLock::new();
static FSR_RUNS: Mutex<Option<String>> = Mutex::new(None);

/// Why a generator was given up for the run, once it was.
static GAVE_UP: [OnceLock<String>; 4] = [const { OnceLock::new() }; 4];

/// Frame generation does without [`prepare`] only where the layer does not
/// answer the title's upscaler.
const NO_UPSCALER: &str =
    "the layer does not answer the title's upscaler, and the frame's depth and motion vectors come from its dispatch";

const NO_CAMERA_HOOK: &str = "no hook for this build (the title's viewport records): no camera";

/// Why `generator` has no answer of [`prepare`]'s: the layer does not answer
/// the title's upscaler. Where that is because the generator's own runtime
/// is not there (no `fsr\` or `dlss\` folder, as with an UPDATE package
/// extracted alone), that is what is said: it is what the user can mend.
fn not_prepared(generator: Generator) -> String {
    let upscaler = match generator {
        Generator::Dlss => Some(crate::dlss::DLSS),
        Generator::Fsr => Some(crate::dlss::FSR),
        Generator::Ditto => Some(crate::dlss::DITTO),
        Generator::Mvfg => None,
    };
    no_upscaler(upscaler.and_then(crate::dlss::why_missing))
}

/// [`not_prepared`]'s words, by why the generator's runtime is not there.
fn no_upscaler(runtime: Option<&str>) -> String {
    match runtime {
        Some(why) => format!("its runtime is not there ({why}), so the layer does not answer the title's upscaler"),
        None => NO_UPSCALER.to_owned(),
    }
}

/// `generator` can generate in this run.
fn can(generator: Generator) -> bool {
    GAVE_UP[generator.index()].get().is_none() && matches!(OFFERED[generator.index()].get(), Some(Ok(_)))
}

/// The most frames `generator` can generate to one of the title's, or why
/// it cannot in this run.
fn offered_by(generator: Generator) -> Result<u32, String> {
    if let Some(why) = GAVE_UP[generator.index()].get() {
        return Err(format!("given up for the rest of the run: {why}"));
    }
    let raw = OFFERED[generator.index()].get().cloned().unwrap_or_else(|| Err(not_prepared(generator)))?;
    Ok(match generator {
        Generator::Dlss => crate::mfg::effective_max_generated(raw).clamp(1, MOST_GENERATED),
        _ => raw,
    })
}

/// The generator [`ask_generator`] named; unless it named another than DLSS,
/// DLSS where it can generate, else FSR where it can.
fn chosen() -> Generator {
    choose(ASKED_GENERATOR.load(Relaxed), can)
}

/// The most frames `generator` generates to one of the title's in this run;
/// none where it cannot ([`can`], [`offered_by`]).
fn generates(generator: Generator) -> Option<u32> {
    if can(generator) { offered_by(generator).ok() } else { None }
}

/// The rule of [`chosen`]: the generator `named` names (as
/// [`ASKED_GENERATOR`]), else DLSS where it can generate, else FSR where it
/// can (`can`: as [`can`]). DLSS named is that too: an RTX 30 with DLSS
/// written in its settings had no generated frame and no word of why.
fn choose(named: u32, can: impl Fn(Generator) -> bool) -> Generator {
    match named {
        2 => Generator::Fsr,
        3 => Generator::Mvfg,
        4 => Generator::Ditto,
        _ if !can(Generator::Dlss) && can(Generator::Fsr) => Generator::Fsr,
        _ => Generator::Dlss,
    }
}

/// Whether another generator does it where the one meant cannot ([`choose`]):
/// none is named, or DLSS is.
fn others_stand_in(named: u32) -> bool {
    !matches!(named, 2..=4)
}

/// The rule of [`wanted`]: the generator [`choose`] picks, and the frames
/// it generates to each of the title's for `count` asked: none where it
/// does not generate (`generates`: the most it does, as [`generates`]). A
/// named generator other than DLSS that does not generate gives none: no other
/// takes over.
/// `generates` is asked once, of the generator picked: it reads the
/// environment (`crate::mfg::effective_max_generated`), at every present.
fn pick(
    named: u32,
    count: u32,
    can: impl Fn(Generator) -> bool,
    generates: impl Fn(Generator) -> Option<u32>,
) -> (Generator, u32) {
    let generator = choose(named, can);
    // XeSS frame generation is Intel's swap chain (`crate::xefg`): one
    // generator at a time, so none of the layer's generates, whether it
    // presents or (without its DLLs) not.
    if named == crate::xefg::GENERATOR {
        return (generator, 0);
    }
    (generator, generates(generator).map_or(0, |most| count.min(most)))
}

/// The generator that generates when frames are asked for, and the most
/// frames it can generate to one of the title's (DLSS 1 to 3, FSR 1); or
/// why there is no frame generation in this run (no upscaler of the
/// layer's, no camera hook, an old driver, no AMD runtime, given up after
/// failures, ...).
pub fn offered() -> Result<(Generator, u32), String> {
    let generator = chosen();
    offered_by(generator).map(|most| (generator, most)).map_err(|why| {
        none_offered(ASKED_GENERATOR.load(Relaxed), generator, &why, || {
            offered_by(Generator::Fsr).err().unwrap_or_default()
        })
    })
}

/// Why no generator generates; `why` is `generator`'s own reason, and `named`
/// is as [`ASKED_GENERATOR`]. With none or DLSS named FSR could have, and
/// `fsr` says why it cannot.
fn none_offered(named: u32, generator: Generator, why: &str, fsr: impl FnOnce() -> String) -> String {
    if named <= 1 {
        format!("DLSS: {why}; FSR: {}", fsr())
    } else {
        format!("{}: {why}", generator.name())
    }
}

/// Asks for `count` frames generated to each of the title's (0: off), from
/// any thread at any time; taken at the title's next present. What will be
/// generated: `count` within what [`offered`] says, 0 where it offers none.
pub fn ask(count: u32) -> u32 {
    ASKED.store(count.min(MOST_GENERATED), Relaxed);
    wanted().1
}

/// Asks for a generator (1 DLSS, 2 FSR, 3 MVFG, 4 DittoSR, 5 Intel XeSS;
/// `None`: the default, DLSS where it can generate, else FSR), from any
/// thread at any time; taken at the title's next present (XeSS at the
/// next start, `crate::xefg`).
pub fn ask_generator(which: Option<u32>) {
    ASKED_GENERATOR.store(named_generator(which), Relaxed);
}

/// Leonida: the generator taken when none is asked for (1 DLSS, 2 FSR), so that the settings menu names it.
pub fn by_default() -> u32 {
    if matches!(choose(0, can), Generator::Fsr) { 2 } else { 1 }
}

/// The number [`ask_generator`] keeps for `which`.
fn named_generator(which: Option<u32>) -> u32 {
    match which {
        Some(n @ 1..=4) => n,
        Some(n) if n == crate::xefg::GENERATOR => n,
        _ => 0,
    }
}

/// The generator last asked for ([`ask_generator`]; 0 the default).
pub(crate) fn asked_generator() -> u32 {
    ASKED_GENERATOR.load(Relaxed)
}

/// For the player's notice (`crate::fg_notice`): why frame generation, asked
/// for, shows nothing now, or goes another way than meant; none where it is
/// off, or as it should be.
pub(crate) fn why_nothing() -> Option<crate::fg_notice::Why> {
    let stands = Stands {
        named: asked_generator(),
        count: asked(),
        upscaler: crate::dlss::on(),
        intel: crate::xefg::presents(),
        intel_failed: crate::xefg::failed(),
        out_of_focus: crate::slfg::out_of_focus(),
        streamline: left_to_streamline(),
    };
    why_of(stands, can, generates, crate::slfg::gave_way)
}

/// What [`why_nothing`] goes by.
#[derive(Clone, Copy)]
struct Stands {
    /// The generator and the frames asked for (as [`ASKED_GENERATOR`]).
    named: u32,
    count: u32,
    /// The layer's upscaler answers, whose dispatch gives the inputs.
    upscaler: bool,
    /// Intel's swap chain presents, or was asked for at the start and could not be made.
    intel: bool,
    intel_failed: bool,
    out_of_focus: bool,
    streamline: bool,
}

/// The rule of [`why_nothing`]. A generator is advised only where it can generate, and what Streamline did
/// (`gave_way`) is said only of DLSS: a player with FSR or MVFG chosen misses nothing of it.
fn why_of(
    s: Stands,
    can: impl Fn(Generator) -> bool,
    generates: impl Fn(Generator) -> Option<u32>,
    gave_way: impl Fn() -> Option<crate::fg_notice::Why>,
) -> Option<crate::fg_notice::Why> {
    use crate::fg_notice::Why;
    if s.count == 0 {
        return None;
    }
    if s.named == crate::xefg::GENERATOR && !s.intel {
        // (Named since the start: it comes with the next one, as the menu says.)
        return s.intel_failed.then_some(Why::NoXess);
    }
    if !s.upscaler {
        return Some(Why::NeedsUpscaler);
    }
    if s.intel {
        return None;
    }
    if s.out_of_focus {
        return Some(Why::NoFocus);
    }
    if !s.streamline && pick(s.named, s.count, &can, &generates).1 == 0 {
        return Some(if can(Generator::Fsr) {
            Why::NotStarted
        } else if can(Generator::Mvfg) {
            Why::OnlyMvfg
        } else {
            Why::NoneStarts
        });
    }
    if s.named <= 1 { gave_way() } else { None }
}

/// For the settings menu: how frame generation stands against what was
/// asked for, and which generator generates; empty while none is asked for.
pub fn status() -> String {
    if held_for_optiscaler() && ASKED.load(Relaxed) != 0 {
        return leonida_core::i18n::text("status.fg_held_optiscaler").to_owned();
    }
    let asked = asked();
    if asked == 0 {
        return String::new();
    }
    if let Some(said) = crate::xefg::status() {
        return said;
    }
    // The layer's upscaler, whose dispatch gives the inputs: as the title
    // was last told, without fixing what it is told first.
    let needs_upscaler = || leonida_core::i18n::text("status.fg_needs_upscaler").to_owned();
    if let Some(said) = crate::slfg::status() {
        return if crate::dlss::on() { said } else { needs_upscaler() };
    }
    let (generator, most) = match offered() {
        Ok(found) => found,
        Err(why) => return leonida_core::i18n::format("status.not_there", &[&why]),
    };
    if !crate::dlss::on() {
        return needs_upscaler();
    }
    if makes_none(generator, running(), REFUSES.load(Relaxed)) {
        return leonida_core::i18n::format("status.not_there", &[&generator.name()]);
    }
    let count = asked.min(most);
    let mut said = if (running(), generated_each()) != (Some(generator), count) {
        leonida_core::i18n::format("status.fg_next_present", &[&generator.name()])
    } else {
        match generator {
            Generator::Dlss => leonida_core::i18n::format("status.fg_dlss_active", &[&count, &(count + 1)]),
            Generator::Fsr => leonida_core::i18n::format("status.fg_fsr_active", &[&count, &(count + 1), &fsr_version()]),
            Generator::Mvfg => leonida_core::i18n::format("status.fg_mvfg_active", &[&count, &(count + 1)]),
            Generator::Ditto => leonida_core::i18n::format("status.fg_ditto_active", &[&count, &(count + 1)]),
        }
    };
    if asked > most {
        said.push(' ');
        said.push_str(&leonida_core::i18n::format("status.fg_most", &[&(most + 1)]));
    }
    if let Some(note) = instead(asked_generator(), generator, &GAVE_UP, crate::slfg::failed()) {
        said.push(' ');
        said.push_str(&note);
    }
    if generator == Generator::Dlss {
        for note in [crate::slfg::note(), crate::mfg::status_note()].into_iter().flatten() {
            said.push(' ');
            said.push_str(&note);
        }
    }
    said
}

/// Whether the generator refused what is `wanted` now; the menu hears of it
/// ([`makes_none`]).
fn refuses(refused: Option<Made>, wanted: Made) -> bool {
    let is = refused == Some(wanted);
    REFUSES.store(is, Relaxed);
    is
}

/// For the menu: `generator` is in use, and refuses the pictures there are now.
fn makes_none(generator: Generator, running: Option<Generator>, refuses: bool) -> bool {
    refuses && running == Some(generator)
}

/// Whether DLSS could generate here and failed in this run: not where NGX makes
/// its feature at no size (`gave_up`: why it was given up), but also where
/// Streamline gave up before (`streamline`).
fn failed(gave_up: Option<&str>, streamline: bool) -> bool {
    streamline || gave_up.is_some_and(|why| !why.starts_with(NO_FEATURE))
}

/// For the menu: DLSS is named in the settings, and `generator` generates
/// because DLSS cannot here ([`choose`]). `slots` is as [`GAVE_UP`], and
/// `streamline` as [`failed`] takes it.
fn instead(named: u32, generator: Generator, slots: &[OnceLock<String>; 4], streamline: bool) -> Option<String> {
    let failed = failed(slots[Generator::Dlss.index()].get().map(String::as_str), streamline);
    let key = if failed { "status.fg_instead_now" } else { "status.fg_instead" };
    (named == 1 && generator != Generator::Dlss)
        .then(|| leonida_core::i18n::format(key, &[&Generator::Dlss.name(), &generator.name()]))
}

/// The version of FSR frame generation that runs: the one AMD's runtime
/// named for the last context made, else the newest it offers, which it
/// makes unless told otherwise.
fn fsr_version() -> String {
    held(&FSR_RUNS).clone().unwrap_or_else(|| {
        FSR_VERSIONS.get().and_then(|v| v.first()).map_or_else(|| "?".to_owned(), |v| format!("{v} (offered)"))
    })
}

/// The version AMD's runtime named for the last FSR frame generation context
/// made (the F3 pill's badge); none before one was made.
pub(crate) fn fsr_runs() -> Option<String> {
    held(&FSR_RUNS).clone()
}

/// DLSS's frames are Streamline's to generate (`crate::slfg`): its swap chain
/// is in, it has not given up, and no other generator is named. Then none of
/// the layer's generates.
pub(crate) fn left_to_streamline() -> bool {
    streamline_has(crate::slfg::live(), crate::slfg::gave_up(), ASKED_GENERATOR.load(Relaxed))
}


/// The rule of [`left_to_streamline`]; `named` as [`ASKED_GENERATOR`] (none
/// named is DLSS there: Streamline said the card has it).
fn streamline_has(live: bool, gave_up: bool, named: u32) -> bool {
    live && !gave_up && named <= 1
}

/// For the settings menu: Streamline generates in this run, and the count asked for is one that leonida's own path makes on
/// this card, from the next start on (`crate::slfg` `past_2x_is_own`).
pub fn count_waits_for_start() -> bool {
    left_to_streamline() && crate::slfg::past_2x_is_own(asked())
}

/// The frames asked of Streamline to each of the title's: 0 where they are
/// not its to generate.
pub(crate) fn streamline_count() -> u32 {
    if left_to_streamline() { asked() } else { 0 }
}

/// The present is the layer's own generators' to take, or one of them still
/// has pictures to let go of before Streamline has it.
pub(crate) fn takes_presents() -> bool {
    !left_to_streamline() || armed()
}

/// A generator of the layer's takes over from Streamline in this run: DLSS's
/// own path, or FSR where that cannot ([`choose`]).
pub(crate) fn takes_over() -> bool {
    can(Generator::Dlss) || can(Generator::Fsr)
}

/// What was asked for: none while held for OptiScaler ([`hold_for_optiscaler`]),
/// 2x while neural rendering leaves an older card (`crate::dlssnr::apart`).
fn asked() -> u32 {
    let count = held_count(HELD_FOR_OPTISCALER.load(Relaxed), ASKED.load(Relaxed));
    crate::dlssnr::apart::generated(count, matches!(ASKED_GENERATOR.load(Relaxed), 0 | 1), crate::frame::current())
}

/// The layer's frame generation is held off for the run: OptiScaler next to
/// `leonida.exe` generates frames by itself, and two generators at once give
/// frames out of step. Set at the start (`apps/leonida` `fgtools`), cleared
/// when the player picks frame generation in the menu ([`player_chose`]).
static HELD_FOR_OPTISCALER: AtomicBool = AtomicBool::new(false);

/// The rule of [`asked`]: none while `held`, else what was asked for.
fn held_count(held: bool, asked: u32) -> u32 {
    if held { 0 } else { asked }
}

/// Holds the layer's frame generation off for the run, whatever is asked for
/// ([`ask`] still keeps the count, which counts again on [`player_chose`]):
/// none of its generators, nor Streamline, is asked for frames, so no feature,
/// picture or swap chain of theirs is made, and the title's presents go the
/// plain way. Reflex is the player's choice, as with frame generation off.
pub fn hold_for_optiscaler() {
    HELD_FOR_OPTISCALER.store(true, Relaxed);
}

/// The player picked a frame generation count in the menu while the game
/// runs: a hold for OptiScaler ([`hold_for_optiscaler`]) is lifted, and what
/// was asked for is taken at the next present.
pub fn player_chose() {
    if HELD_FOR_OPTISCALER.swap(false, Relaxed) {
        tracing::warn!(
            "frame generation: picked in the menu while OptiScaler generates by itself, so leonida's runs too for the rest of this session"
        );
    }
}

/// The layer's frame generation is held off for OptiScaler.
pub fn held_for_optiscaler() -> bool {
    HELD_FOR_OPTISCALER.load(Relaxed)
}

/// The generator asked for, and the count asked for within what it offers.
fn wanted() -> (Generator, u32) {
    pick(ASKED_GENERATOR.load(Relaxed), asked(), can, generates)
}

/// Frames are asked of a generator of the layer's, which shows them on a swap
/// chain of ours: not Streamline's to generate, not Intel's.
pub(crate) fn ours_generates() -> bool {
    !crate::xefg::presents() && !left_to_streamline() && wanted().1 > 0
}

/// The frames generated to each of the title's as of its last present (0:
/// off), and the generator (its index and one; 0: off); changed only by
/// [`switch`] and [`idle`], under the lock of [`PRESENTING`], which holds a
/// presenting side exactly while the generator is not 0. The count is 0
/// with a presenting side too while generation is paused ([`PAUSED_EACH`]).
static GENERATED_EACH: AtomicU32 = AtomicU32::new(0);
static RUNNING: AtomicU32 = AtomicU32::new(0);
/// The generator in use refuses pictures of the size and format there are now
/// ([`Presenting::refused`]): none is generated.
static REFUSES: AtomicBool = AtomicBool::new(false);
/// While generation is paused ([`idle`], `LEONIDA_FG_PAUSE_IDLE`): the
/// count in use before it, which [`GENERATED_EACH`] takes again at the next
/// frame with inputs; 0 while it is not paused. Changed under the lock of
/// [`PRESENTING`] only.
static PAUSED_EACH: AtomicU32 = AtomicU32::new(0);

/// The frames generated to each of the title's now (0: off, or paused).
pub fn generated_each() -> u32 {
    GENERATED_EACH.load(Relaxed)
}

/// A generator of the layer's is in use: it generates, or it is paused
/// while the title's frames come without inputs ([`idle`]), and wants the
/// frame's inputs and the colour without the interface to take up again.
pub(crate) fn armed() -> bool {
    generated_each() != 0 || PAUSED_EACH.load(Relaxed) != 0
}

/// A generator of the layer's or Streamline's runs, paused or not, or can run
/// for what is asked of it. One asked for that cannot, or while the layer
/// upscales nothing, is none: the frame clock still paces the title's own
/// frames then (`crate::frame`).
pub(crate) fn generator_effective() -> bool {
    running().is_some()
        || (asked() != 0 && crate::dlss::on() && (streamline_count() != 0 || wanted().1 != 0))
}

/// A generator of the layer's or Streamline's runs, or is asked for and can,
/// also before the present that starts it.
pub(crate) fn runs_or_is_wanted() -> bool {
    running().is_some() || (asked() != 0 && (streamline_count() != 0 || wanted().1 != 0))
}

/// The generator that generates now.
pub fn running() -> Option<Generator> {
    Generator::ALL.into_iter().find(|g| g.index() as u32 + 1 == RUNNING.load(Relaxed))
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title's camera for the frame it is drawing: its camera matrix (rows
/// right, up, back and position in the world; a point of the camera's
/// space times the matrix is the point in the world) and its projection's
/// near and far distance, vertical field of view in degrees and aspect.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub matrix: [[f32; 4]; 4],
    pub near: f32,
    pub far: f32,
    pub fov_degrees: f32,
    pub aspect: f32,
}

static CAMERA_SOURCE: OnceLock<fn() -> Option<Camera>> = OnceLock::new();

/// Sets what reads the title's camera on the thread that records its
/// upscaler dispatch. Without one no frame is generated.
pub fn set_camera_source(source: fn() -> Option<Camera>) {
    let _ = CAMERA_SOURCE.set(source);
}

/// Asks each generator whether it is there, and keeps the answers for
/// [`offered`]: NGX, once [`crate::dlss::prepare`] made it ready, and AMD's
/// runtime, once [`crate::ffx::prepare`] loaded it. The lines to print:
/// each generator's answer, and what frame generation starts with.
pub fn prepare() -> Vec<String> {
    let mut lines = Vec::new();
    for generator in Generator::ALL {
        let _ = OFFERED[generator.index()].get_or_init(|| match generator {
            Generator::Dlss => available_dlss(),
            Generator::Fsr => available_fsr(),
            Generator::Mvfg => available_mvfg(),
            Generator::Ditto => available_ditto(),
        });
        let found = offered_by(generator);
        let name = generator.name();
        lines.push(match found {
            Ok(most) => format!(
                "frame generation by {name} available: at most {most} generated to each frame of the title ({}x){}",
                most + 1,
                match generator {
                    Generator::Dlss | Generator::Mvfg | Generator::Ditto => String::new(),
                    Generator::Fsr => format!("; versions {}", FSR_VERSIONS.get().map_or(String::new(), |v| v.join(", "))),
                }
            ),
            Err(why) => format!("frame generation by {name} not there: {why}"),
        });
    }
    let ((generator, start), asked) = (wanted(), asked());
    let name = generator.name();
    lines.push(format!(
        "frame generation {}; changed in the layer's menu, made at the first present it is on for",
        match start {
            0 => "off at the start".to_owned(),
            n if n < asked => format!("by {name} at the start, {n} generated to each frame ({}x; asked {}x)", n + 1, asked + 1),
            n => format!("by {name} at the start, {n} generated to each frame ({}x)", n + 1),
        },
    ));
    lines
}

/// The most frames NGX's feature generates to one of the title's, or why
/// it is not there.
fn available_dlss() -> Result<u32, String> {
    let ngx = crate::dlss::ngx().ok_or("NGX is not ready (DLSS's line says why)")?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    let _held = crate::dlss::lock();
    let mut caps = std::ptr::null_mut();
    // SAFETY: the core's export; it writes the map's pointer.
    let result = unsafe { (ngx.capability)(&mut caps) };
    if !succeeded(result) || caps.is_null() {
        return Err(format!(
            "NGX gave no capability parameters ({})",
            result_text(result)
        ));
    }
    let map = Map { params: caps, layout: ngx.layout };
    let available = map.get_i32(c"FrameGeneration.Available");
    let old_driver = map.get_i32(c"FrameGeneration.NeedsUpdatedDriver");
    let init_result = map.get_i32(c"FrameGeneration.FeatureInitResult");
    let driver = (map.get_u32(c"FrameGeneration.MinDriverVersionMajor"), map.get_u32(c"FrameGeneration.MinDriverVersionMinor"));
    let most = map.get_u32(c"DLSSG.MultiFrameCountMax");
    // SAFETY: a map from the capability call, which the caller destroys.
    unsafe { (ngx.destroy)(caps) };
    // What follows reads nvngx_dlssg.dll's version: outside the NGX lock.
    drop(_held);
    if old_driver.is_some_and(|v| v != 0) {
        return Err(format!("frame generation needs a newer driver (at least {:?}.{:?})", driver.0, driver.1));
    }
    if available != Some(1) {
        return Err(format!(
            "frame generation is not available (FrameGeneration.Available {available:?}, FeatureInitResult \
             {}; the model nvngx_dlssg.dll is looked for in {})",
            init_result_text(init_result),
            models_place(crate::dlss::model_folder().is_some())
        ));
    }
    if let Some(note) = count_note(most, crate::dlss::model_folder().is_some(), dlssg_version) {
        tracing::info!("{note}");
    }
    // NGX may load the model only when it makes the feature or at its
    // first evaluation: then [`before_present`] looks after either.
    check_loaded_dlssg();
    crate::mfg::try_unlock_loaded_providers();
    Ok(most.unwrap_or(1).clamp(1, MOST_GENERATED))
}

/// Where NGX looks for the model `nvngx_dlssg.dll`, as a message says it:
/// `folder_named` is whether `LEONIDA_DLSS_PATH` names a model folder
/// (`crate::dlss::model_folder`); without one NGX has the program's own.
fn models_place(folder_named: bool) -> &'static str {
    let named = folder_named;
    if named {
        "the model folder LEONIDA_DLSS_PATH"
    } else {
        "leonida.exe's folder, as LEONIDA_DLSS_PATH names no model folder"
    }
}

/// What is said where NGX reports no maximum of generated frames and 1 is
/// taken: `most` is its `DLSSG.MultiFrameCountMax`, none where it has none.
/// Nothing where it reports one. `folder_named` is as for [`models_place`];
/// `dlssg_version` gives what is said of the model's version
/// ([`dlssg_version`]), and is asked only for a note.
fn count_note(
    most: Option<u32>,
    folder_named: bool,
    dlssg_version: impl FnOnce() -> String,
) -> Option<String> {
    most.is_none().then(|| {
        format!(
            "frame generation by DLSS: NGX reports no maximum number of generated frames \
             (DLSSG.MultiFrameCountMax), so at most 1 is generated to each frame of the title (2x)\n  3x and 4x may \
             need a newer nvngx_dlssg.dll in {}; {}",
            models_place(folder_named),
            dlssg_version()
        )
    })
}

/// The file version of a program file (a DLL) or of its version resource
/// alone, as the resource holds it: major, minor, build and revision. Read
/// from the resource's `VS_FIXEDFILEINFO`, found by its signature with the
/// structure version 1.0 behind it (`verrsrc.h`); the signature alone is
/// also in the code of a file that reads version resources itself.
fn file_version(file: &[u8]) -> Option<[u16; 4]> {
    // The signature, then the structure's version where the whole is sought.
    let start = [0xFEEF_04BD_u32.to_le_bytes(), 0x0001_0000_u32.to_le_bytes()].concat();
    let at = file.windows(start.len()).position(|w| w == start)?;
    let u32_at = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    let (most, least) = (u32_at(at + 8)?, u32_at(at + 12)?);
    Some([
        (most >> 16) as u16,
        most as u16,
        (least >> 16) as u16,
        least as u16,
    ])
}

/// What a message says of the version of DLSS frame generation's model,
/// `nvngx_dlssg.dll`: `loaded` is the version of the file the process has
/// loaded by that name, `in_folder` that of the file in the model folder.
/// NGX may load a model from elsewhere (one it downloaded, under a name of
/// its own), so only a loaded file's version is said to be the one in use.
fn dlssg_version_said(loaded: Option<[u16; 4]>, in_folder: Option<[u16; 4]>) -> String {
    let dotted = |v: [u16; 4]| format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]);
    match (loaded, in_folder) {
        (Some(version), _) => format!("the nvngx_dlssg.dll loaded is version {}", dotted(version)),
        (None, Some(version)) => format!(
            "the nvngx_dlssg.dll in the model folder is version {}; NGX may have loaded another",
            dotted(version)
        ),
        (None, None) => {
            "no nvngx_dlssg.dll is loaded by that name or in the model folder: its version is not known".to_owned()
        }
    }
}

pub(crate) const DLSSG_FILE: &str = "nvngx_dlssg.dll";

/// The file version of the program file at `path`, read from its version
/// resource alone (GetFileVersionInfoSizeW, GetFileVersionInfoW: a few KB,
/// not the whole file) and found there by [`file_version`]. None where the
/// file is missing or has no version resource.
pub(crate) fn file_version_at(path: &std::path::Path) -> Option<[u16; 4]> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW};
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut handle = 0u32;
    // SAFETY: a terminated name and a place for the ignored handle.
    let size = unsafe { GetFileVersionInfoSizeW(name.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }
    let mut block = vec![0u8; size as usize];
    // SAFETY: a terminated name and a buffer of the length given.
    let read = unsafe { GetFileVersionInfoW(name.as_ptr(), 0, size, block.as_mut_ptr().cast()) };
    if read == 0 {
        return None;
    }
    file_version(&block)
}

/// The `nvngx_dlssg.dll` this process has loaded by that name: its path and
/// its file version (none where the file has no version resource).
fn loaded_dlssg() -> Option<(std::path::PathBuf, Option<[u16; 4]>)> {
    let path = loaded_from(DLSSG_FILE)?;
    let version = file_version_at(&path);
    Some((path, version))
}

/// The file the library `name` of this process was loaded from.
pub(crate) fn loaded_from(name: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a terminated name.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let mut path = [0u16; 1024];
    // SAFETY: a module's handle and a buffer of the length given.
    let length =
        unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    // The whole buffer: a path cut short.
    let path = path
        .get(..length)
        .filter(|p| !p.is_empty() && p.len() < 1024)?;
    Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(path)))
}

/// [`dlssg_version_said`] of this process and its model folder; the
/// folder's file is read only where none is loaded.
fn dlssg_version() -> String {
    let in_folder = || {
        let folder = crate::dlss::model_folder()?;
        file_version_at(&std::path::Path::new(&folder).join(DLSSG_FILE))
    };
    let loaded = loaded_dlssg().and_then(|(_, version)| version);
    let in_folder = if loaded.is_none() { in_folder() } else { None };
    dlssg_version_said(loaded, in_folder)
}

/// The version of `nvngx_dlssg.dll` the launcher's DLSS runtime installs in
/// LEONIDA_DLSS_PATH (`bin\dlss\`): the one whose evaluations run here. The
/// driver's own copy (310.2.1.0 in its DriverStore) returns 0xBAD00005
/// (InvalidParameter) from the first evaluation, and DLSS is given up after
/// [`FAILURES_TO_GIVE_UP`] of them.
const PACKAGE_DLSSG: [u16; 4] = [310, 9, 16, 0];

/// Whether the startup warning about the loaded model was decided (a loaded
/// `nvngx_dlssg.dll` was found and looked at), so it is said at most once.
static DLSSG_CHECKED: AtomicBool = AtomicBool::new(false);

/// Set where NGX made its frame generation feature and after its first
/// evaluation ([`EVALUATED`]), so [`before_present`] looks at the model NGX
/// then has loaded, outside every lock: NGX may load the model at the
/// feature's making or only at its first evaluation. What is said of it is
/// still said once ([`DLSSG_CHECKED`]).
static LOOK_FOR_DLSSG: AtomicBool = AtomicBool::new(false);

/// Whether NGX evaluated frame generation once in this process.
static EVALUATED: AtomicBool = AtomicBool::new(false);

/// What is said of the `nvngx_dlssg.dll` NGX loaded.
#[derive(Debug, PartialEq, Eq)]
enum DlssgNote {
    /// The loaded file is older than [`PACKAGE_DLSSG`]: its evaluations may
    /// fail.
    Warn(String),
    /// The driver's own copy (a path under its DriverStore), not older than
    /// the package's: it may work, the package's is preferred.
    Info(String),
}

/// What to say of the `nvngx_dlssg.dll` NGX loaded (at `path`, of
/// `version`): a warning where it is older than [`PACKAGE_DLSSG`], an info
/// line where it is the driver's own copy (a path under its DriverStore) and
/// not known to be older. NGX looks beside leonida.exe, then in
/// LEONIDA_DLSS_PATH, and only then takes the driver's. None where the loaded
/// file is elsewhere and not older. `folder_named` is as for
/// [`models_place`].
fn driver_dlssg_note(path: &str, version: Option<[u16; 4]>, folder_named: bool) -> Option<DlssgNote> {
    let lower = path.to_ascii_lowercase().replace('/', "\\");
    let drivers = lower.contains("\\driverstore\\");
    let older = version.is_some_and(|v| v < PACKAGE_DLSSG);
    if !drivers && !older {
        return None;
    }
    let dotted = |v: [u16; 4]| format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]);
    let whose = if drivers { "the driver's own copy" } else { "older than the package's" };
    let version = version.map_or("of unknown version".to_owned(), |v| format!("version {}", dotted(v)));
    let place = if folder_named {
        String::new()
    } else {
        " (there is no model folder now)".to_owned()
    };
    if !older {
        return Some(DlssgNote::Info(format!(
            "DLSS frame generation: the nvngx_dlssg.dll NGX loaded is {whose}, {version}, at {path}; the package's \
             ({} or newer; the launcher's DLSS runtime installs it) in LEONIDA_DLSS_PATH, or dlss\\ beside \
             leonida.exe when it is not set{place}, is preferred",
            dotted(PACKAGE_DLSSG)
        )));
    }
    Some(DlssgNote::Warn(format!(
        "DLSS frame generation: the nvngx_dlssg.dll NGX loaded is {whose}, {version}, at {path}; its evaluations may \
         fail (0xbad00005 InvalidParameter) and DLSS frame generation then goes off after {FAILURES_TO_GIVE_UP} \
         failures\n  to try: put the package's nvngx_dlssg.dll ({} or newer; the launcher's DLSS runtime installs \
         it) in LEONIDA_DLSS_PATH, or dlss\\ beside leonida.exe when it is not set{place}",
        dotted(PACKAGE_DLSSG)
    )))
}

/// Says [`driver_dlssg_note`] once, the first time a loaded
/// `nvngx_dlssg.dll` is found. Reads the file's version: called where no
/// lock of the present is held.
fn check_loaded_dlssg() {
    if DLSSG_CHECKED.load(Relaxed) {
        return;
    }
    let Some((path, version)) = loaded_dlssg() else { return };
    if DLSSG_CHECKED.swap(true, Relaxed) {
        return;
    }
    match driver_dlssg_note(&path.to_string_lossy(), version, crate::dlss::model_folder().is_some()) {
        Some(DlssgNote::Warn(warning)) => tracing::warn!("{warning}"),
        Some(DlssgNote::Info(note)) => tracing::info!("{note}"),
        None => {}
    }
}

#[cfg(test)]
mod dlssg_version_tests {
    use super::{
        DlssgNote, NO_UPSCALER, count_note, dlssg_version, dlssg_version_said, driver_dlssg_note, file_version,
        file_version_at, models_place, no_upscaler,
    };

    /// A `VS_FIXEDFILEINFO` up to its file version.
    fn fixed(structure: u32, version: [u16; 4]) -> Vec<u8> {
        let [major, minor, build, revision] = version.map(u32::from);
        [
            0xFEEF_04BD,
            structure,
            (major << 16) | minor,
            (build << 16) | revision,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect()
    }

    /// #4191: with no `fsr\` folder the menu said only that the layer does
    /// not answer the title's upscaler, not that the runtime is missing.
    #[test]
    fn a_generator_not_prepared_says_why_its_runtime_is_not_there() {
        let said = no_upscaler(Some("no fsr/amd_fidelityfx_loader_dx12.dll"));
        assert!(said.starts_with("its runtime is not there (no fsr/amd_fidelityfx_loader_dx12.dll)"), "{said}");
        assert_eq!(no_upscaler(None), NO_UPSCALER);
    }

    #[test]
    fn a_file_version_is_read_from_the_version_resource() {
        let mut file = vec![0x4D, 0x5A, 0x90, 0x00, 0x03];
        file.extend(fixed(0x0001_0000, [310, 2, 1, 0]));
        file.extend([0u8; 16]);
        assert_eq!(file_version(&file), Some([310, 2, 1, 0]));
    }

    /// The driver's `nvngx_dlssg.dll` 310.2.1 has the signature three times
    /// in its code before its resource, each with other bytes behind it.
    #[test]
    fn the_signature_in_code_before_the_resource_is_passed_over() {
        let mut file = fixed(0x00D8_850F, [442, 0, 18432, 0]);
        file.extend([0xCC; 3]);
        file.extend(fixed(0x0001_0000, [310, 9, 16, 0]));
        assert_eq!(file_version(&file), Some([310, 9, 16, 0]));
    }

    /// kernel32.dll has a version resource on every Windows 10 and 11. Its
    /// file says 10.0; to a process without a compatibility manifest (this
    /// test's) GetFileVersionInfoW says 6.2 of the OS's own files, with the
    /// build and revision kept.
    #[test]
    fn a_system_dlls_version_is_read_from_its_version_resource() {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let kernel32 = std::path::Path::new(&root).join("System32").join("kernel32.dll");
        let version = file_version_at(&kernel32).expect("kernel32.dll's version");
        assert!(matches!(version[..2], [10, 0] | [6, 2]), "{version:?}");
        assert!(version[2] >= 10240, "{version:?}");
    }

    /// The driver's nvngx_dlssg.dll is not one of the OS's files: its
    /// version resource gives what the whole file gives. Passes with
    /// nothing checked where the DriverStore holds none.
    #[test]
    fn the_drivers_dlssg_gives_the_same_version_from_its_resource_as_from_the_file() {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot");
        let repository = std::path::Path::new(&root).join(r"System32\DriverStore\FileRepository");
        let Ok(folders) = std::fs::read_dir(repository) else { return };
        for folder in folders.flatten() {
            let path = folder.path().join("nvngx_dlssg.dll");
            let Ok(file) = std::fs::read(&path) else { continue };
            assert_eq!(file_version_at(&path), file_version(&file), "{}", path.display());
            assert!(file_version_at(&path).is_some(), "{}", path.display());
        }
    }

    #[test]
    fn a_missing_file_or_one_without_a_version_resource_has_no_version_at_its_path() {
        let folder = tempfile::tempdir().expect("a folder");
        let missing = folder.path().join("nvngx_dlssg.dll");
        assert_eq!(file_version_at(&missing), None);
        std::fs::write(&missing, b"MZ, and nothing of a version").expect("written");
        assert_eq!(file_version_at(&missing), None);
    }

    #[test]
    fn a_file_without_a_version_resource_has_no_version() {
        assert_eq!(file_version(b"MZ, and nothing of a version"), None);
        assert_eq!(file_version(&fixed(0x00D8_850F, [442, 0, 18432, 0])), None);
        // The resource cut short of its version.
        assert_eq!(
            file_version(&fixed(0x0001_0000, [310, 2, 1, 0])[..12]),
            None
        );
        assert_eq!(file_version(&[]), None);
    }

    #[test]
    fn the_loaded_file_is_the_one_whose_version_is_said_to_be_in_use() {
        let said = dlssg_version_said(Some([310, 2, 1, 0]), Some([310, 9, 16, 0]));
        assert_eq!(said, "the nvngx_dlssg.dll loaded is version 310.2.1.0");
    }

    #[test]
    fn the_folders_file_is_not_said_to_be_the_one_in_use() {
        let said = dlssg_version_said(None, Some([310, 9, 16, 0]));
        assert_eq!(
            said,
            "the nvngx_dlssg.dll in the model folder is version 310.9.16.0; NGX may have loaded another"
        );
    }

    #[test]
    fn no_file_found_is_said_so() {
        let said = dlssg_version_said(None, None);
        assert_eq!(
            said,
            "no nvngx_dlssg.dll is loaded by that name or in the model folder: its version is not known"
        );
    }

    /// Whatever this process and its environment have, one of the three is said.
    #[test]
    fn something_is_said_of_this_process() {
        let said = dlssg_version();
        assert!(said.contains("nvngx_dlssg.dll"), "{said}");
    }

    const DRIVERS: &str = r"C:\WINDOWS\System32\DriverStore\FileRepository\nv_dispig.inf_amd64_x\nvngx_dlssg.dll";

    fn warned(note: Option<DlssgNote>) -> String {
        match note {
            Some(DlssgNote::Warn(warning)) => warning,
            other => panic!("a warning, not {other:?}"),
        }
    }

    #[test]
    fn an_older_drivers_copy_is_warned_of_with_its_version_and_path() {
        let warning = warned(driver_dlssg_note(DRIVERS, Some([310, 2, 1, 0]), true));
        assert!(warning.contains("the driver's own copy, version 310.2.1.0"), "{warning}");
        assert!(warning.contains(DRIVERS), "{warning}");
        assert!(warning.contains("after 8 failures"), "{warning}");
        assert!(
            warning.ends_with(
                "put the package's nvngx_dlssg.dll (310.9.16.0 or newer; the launcher's DLSS runtime installs it) in \
                 LEONIDA_DLSS_PATH, or dlss\\ beside leonida.exe when it is not set"
            ),
            "{warning}"
        );
        let lower = DRIVERS.to_ascii_lowercase().replace('\\', "/");
        warned(driver_dlssg_note(&lower, Some([310, 2, 1, 0]), true));
    }

    /// A DriverStore copy not older than the package's (or of unknown
    /// version) gets an info line: it is the driver's, the package's is
    /// preferred.
    #[test]
    fn a_drivers_copy_not_older_is_only_noted() {
        let lower = DRIVERS.to_ascii_lowercase().replace('\\', "/");
        for version in [Some([310, 9, 16, 0]), Some([311, 0, 0, 0]), None] {
            for path in [DRIVERS, lower.as_str()] {
                match driver_dlssg_note(path, version, true) {
                    Some(DlssgNote::Info(note)) => {
                        assert!(note.contains("the driver's own copy"), "{note}");
                        assert!(note.contains(path), "{note}");
                        assert!(
                            note.ends_with(
                                "in LEONIDA_DLSS_PATH, or dlss\\ beside leonida.exe when it is not set, is preferred"
                            ),
                            "{note}"
                        );
                        assert!(!note.contains("0xbad00005"), "{note}");
                    }
                    other => panic!("an info line, not {other:?}"),
                }
            }
        }
        let Some(DlssgNote::Info(note)) = driver_dlssg_note(DRIVERS, Some([310, 9, 16, 0]), false) else {
            panic!("an info line")
        };
        assert!(note.contains("version 310.9.16.0"), "{note}");
        assert!(note.ends_with("when it is not set (there is no model folder now), is preferred"), "{note}");
    }

    #[test]
    fn an_older_copy_elsewhere_is_warned_of_and_the_packages_is_not() {
        let beside = r"C:\Games\Leonida\bin\dlss\nvngx_dlssg.dll";
        let warning = warned(driver_dlssg_note(beside, Some([310, 2, 1, 0]), false));
        assert!(warning.contains("older than the package's, version 310.2.1.0"), "{warning}");
        assert!(warning.ends_with("when it is not set (there is no model folder now)"), "{warning}");
        assert_eq!(driver_dlssg_note(beside, Some([310, 9, 16, 0]), true), None);
        assert_eq!(driver_dlssg_note(beside, Some([310, 10, 0, 0]), true), None);
        assert_eq!(driver_dlssg_note(beside, None, true), None);
    }

    #[test]
    fn a_missing_most_count_is_noted_with_the_models_version() {
        let note = count_note(None, true, || {
            "the nvngx_dlssg.dll loaded is version 310.2.1.0".to_owned()
        })
        .expect("a note");
        assert!(
            note.contains("at most 1 is generated to each frame of the title (2x)"),
            "{note}"
        );
        assert!(note.starts_with("frame generation by DLSS: "), "{note}");
        assert!(note.contains("DLSSG.MultiFrameCountMax"), "{note}");
        assert!(
            note.contains("3x and 4x may need a newer nvngx_dlssg.dll"),
            "{note}"
        );
        assert!(
            note.ends_with(
                "in the model folder LEONIDA_DLSS_PATH; the nvngx_dlssg.dll loaded is version 310.2.1.0"
            ),
            "{note}"
        );
    }

    #[test]
    fn without_a_model_folder_the_note_names_the_programs_own() {
        let note =
            count_note(None, false, || "its version is not known".to_owned()).expect("a note");
        assert!(
            note.ends_with(
                "nvngx_dlssg.dll in leonida.exe's folder, as LEONIDA_DLSS_PATH names no model folder; its version is not known"
            ),
            "{note}"
        );
        assert!(!note.contains("the model folder LEONIDA_DLSS_PATH"), "{note}");
    }

    #[test]
    fn the_models_place_is_the_folder_named_or_the_programs_own() {
        assert_eq!(models_place(true), "the model folder LEONIDA_DLSS_PATH");
        assert_eq!(
            models_place(false),
            "leonida.exe's folder, as LEONIDA_DLSS_PATH names no model folder"
        );
    }

    #[test]
    fn a_most_count_ngx_reports_is_not_noted_and_no_file_is_read() {
        for most in [1, 3] {
            assert_eq!(
                count_note(Some(most), true, || panic!("the version was asked for")),
                None
            );
            assert_eq!(
                count_note(Some(most), false, || panic!("the version was asked for")),
                None
            );
        }
    }
}

/// The most frames FSR generates to one of the title's, or why it is not
/// there: AMD's runtime, and a version of its frame generation for the card.
/// The layer's own generator needs only the frame's inputs, which come with the title's upscaler dispatch.
fn available_mvfg() -> Result<u32, String> {
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    Ok(crate::mvfg::MOST)
}

fn available_fsr() -> Result<u32, String> {
    let amd = crate::ffx::Library::Amd;
    crate::ffx::prepare(amd).map_err(|why| format!("AMD's FidelityFX runtime is not there: {why}"))?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    let versions: Vec<String> =
        crate::ffx::versions(amd, crate::ffx::CREATE_FRAMEGENERATION).into_iter().map(|(_, name)| name).collect();
    if versions.is_empty() {
        return Err("AMD's FidelityFX runtime offers no frame generation on this card".to_owned());
    }
    let _ = FSR_VERSIONS.set(versions);
    Ok(FSR_MOST)
}

/// The most frames DittoSR generates to one of the title's, or why it is
/// not there: its runtime. It lists no frame generation versions; whether
/// it makes a context (its ini's `frame_gen=1`) is found when one is made.
fn available_ditto() -> Result<u32, String> {
    crate::ffx::prepare(crate::ffx::Library::Ditto).map_err(|why| format!("DittoSR is not there: {why}"))?;
    if CAMERA_SOURCE.get().is_none() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    Ok(FSR_MOST)
}

/// What the layer's answer to the title's upscaler dispatch (DLSS's or
/// FSR's) knows of the frame.
pub(crate) struct Dispatched {
    /// The title's depth and motion vector textures.
    pub depth: This,
    pub vectors: This,
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    pub vectors_scale: [f32; 2],
    /// As passed to the upscaler, in render pixels.
    pub jitter: [f32; 2],
    pub reset: bool,
    /// The two plane distances of the description (the title swaps them
    /// when its depth is inverted) and its vertical field of view, radians.
    pub planes: [f32; 2],
    pub fov: f32,
    pub depth_inverted: bool,
    pub vectors_jittered: bool,
    pub vectors_at_output: bool,
}

/// Our copies of a frame's depth and motion vectors. Whoever names them in
/// a list holds a share until the list has run.
struct InputCopies {
    depth: ID3D12Resource,
    vectors: ID3D12Resource,
    /// Width, height and format of the title's two textures.
    made_for: [(u64, u32, i32); 2],
}

/// A frame's inputs, from its dispatch to its present.
struct Inputs {
    copies: Arc<InputCopies>,
    render: [u32; 2],
    /// The part of the motion vector texture the frame uses.
    vectors_size: [u32; 2],
    vectors_scale: [f32; 2],
    jitter: [f32; 2],
    reset: bool,
    planes: [f32; 2],
    fov: f32,
    depth_inverted: bool,
    vectors_jittered: bool,
    vectors_at_output: bool,
    camera: Option<Camera>,
    /// The input the frame's camera was made from, for Frame Warp.
    consumed: crate::framewarp::ConsumedInput,
}

/// Our copies made so far: one pair, or with Intel's swap chain keeping
/// the pairs it reads ([`pick_copies`]), up to [`MOST_COPIES`].
static COPIES: Mutex<Vec<Arc<InputCopies>>> = Mutex::new(Vec::new());

/// The most pairs of copies kept apart for Intel's swap chain. With the
/// title's frames under way the pairs of the last four frames are often all
/// held (the two Intel's swap chain keeps, `crate::xefg`, let go only once the
/// card has run what was submitted then; the lists still to run); the next
/// dispatch then writes the one given the longest ago ([`pick_copies`]).
const MOST_COPIES: usize = 4;

/// Inputs by the title list their dispatch was recorded into, until that
/// list is submitted; and whether there are any.
static PENDING: Mutex<Vec<(usize, Inputs)>> = Mutex::new(Vec::new());
static PENDING_ANY: AtomicBool = AtomicBool::new(false);

/// The inputs of the dispatch last submitted, until a present takes them.
static SUBMITTED: Mutex<Option<Inputs>> = Mutex::new(None);

/// Whether a submitted frame's inputs wait for the next present (for
/// Streamline's HUD-less copy, `crate::slfg::wants_hudless`).
pub(crate) fn inputs_waiting() -> bool {
    held(&SUBMITTED).is_some()
}

// Since the last report.
/// By generator ([`Generator::index`]).
static GENERATED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static PRESENTED: AtomicU64 = AtomicU64::new(0);
static TITLE_FRAMES: AtomicU64 = AtomicU64::new(0);
/// By generator.
static FAILED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static NO_INPUTS: AtomicU64 = AtomicU64::new(0);
static NO_CAMERA: AtomicU64 = AtomicU64::new(0);
static STEPPED_ASIDE: AtomicU64 = AtomicU64::new(0);
static RESETS: AtomicU64 = AtomicU64::new(0);
static LATE: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static COPIED: AtomicU64 = AtomicU64::new(0);
static UNSUBMITTED: AtomicU64 = AtomicU64::new(0);
/// Since the start; by generator.
static FEATURES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static COPIES_MADE: AtomicU64 = AtomicU64::new(0);
/// Frames since the start whose dispatch found every pair of copies held and
/// wrote the one given the longest ago ([`pick_copies`]).
static COPIES_OLDEST: AtomicU64 = AtomicU64::new(0);
/// Features made anew after a `PlatformError` ([`remakes_after`]), since the start.
static PLATFORM_REMADE: AtomicU64 = AtomicU64::new(0);

/// For the report's line of every build ([`report_line`]), since the last:
/// NGX evaluations that made a generated frame and those that failed, our
/// generated pictures and kept title pictures presented, generated pictures
/// let go before their time (superseded by a later one or the title's next
/// frame), title pictures shown late, presents that did not plainly succeed,
/// title frames, and presents the swap chain's statistics say were shown
/// (sampled at each of ours: a lower bound) or could not say.
static RUN_EVALS: AtomicU64 = AtomicU64::new(0);
static RUN_EVALS_FAILED: AtomicU64 = AtomicU64::new(0);
static RUN_SHOWN_GENERATED: AtomicU64 = AtomicU64::new(0);
static RUN_SHOWN_KEPT: AtomicU64 = AtomicU64::new(0);
static RUN_LET_GO: AtomicU64 = AtomicU64::new(0);
static RUN_LATE: AtomicU64 = AtomicU64::new(0);
static RUN_PRESENT_FAILED: AtomicU64 = AtomicU64::new(0);
static RUN_TITLE: AtomicU64 = AtomicU64::new(0);
static RUN_DISPLAYED: AtomicU64 = AtomicU64::new(0);
static RUN_NO_STATISTICS: AtomicU64 = AtomicU64::new(0);
/// The last present the swap chain's statistics said was shown (0: none yet).
static LAST_SHOWN_PRESENT: AtomicU32 = AtomicU32::new(0);

/// Our presents between two samples of [`sample_displayed`].
const SAMPLE_EVERY: u64 = 8;
static PRESENTS_SEEN: AtomicU64 = AtomicU64::new(0);
/// Samples taken since the last report line.
static RUN_SAMPLES: AtomicU64 = AtomicU64::new(0);

/// After one of our presents, one in [`SAMPLE_EVERY`] (the call costs on
/// every present of the default path): whether the swap chain's statistics
/// name a present shown since the last sample (`GetFrameStatistics`'s
/// `PresentCount`). A sample that finds none means nothing was shown for
/// [`SAMPLE_EVERY`] presents; PresentMon's `Displayed` is the measure.
pub(crate) fn sample_displayed(swap_chain: &IDXGISwapChain3) {
    if !PRESENTS_SEEN.fetch_add(1, Relaxed).is_multiple_of(SAMPLE_EVERY) {
        return;
    }
    RUN_SAMPLES.fetch_add(1, Relaxed);
    let mut stats = windows::Win32::Graphics::Dxgi::DXGI_FRAME_STATISTICS::default();
    // SAFETY: our swap chain and a structure to fill.
    match unsafe { swap_chain.GetFrameStatistics(&mut stats) } {
        Ok(()) => {
            if stats.PresentCount != 0 && LAST_SHOWN_PRESENT.swap(stats.PresentCount, Relaxed) != stats.PresentCount {
                RUN_DISPLAYED.fetch_add(1, Relaxed);
            }
        }
        Err(_) => {
            RUN_NO_STATISTICS.fetch_add(1, Relaxed);
        }
    }
}

/// What [`sample_displayed`] found since the last line, taken. It shows a swap
/// chain of which nothing reaches the screen for many presents; not how many
/// of them did (a present replaced before the refresh is not told apart), so
/// nothing is decided by it.
pub(crate) fn displayed_said() -> String {
    let take = |v: &AtomicU64| v.swap(0, Relaxed);
    let (displayed, unreadable, samples) = (take(&RUN_DISPLAYED), take(&RUN_NO_STATISTICS), take(&RUN_SAMPLES));
    if unreadable != 0 && displayed == 0 {
        "none is readable as shown from the swap chain".to_owned()
    } else {
        format!("{displayed} of {samples} samples (one present in {SAMPLE_EVERY}) found a newer one shown (swap chain statistics)")
    }
}

/// The report's line (each frame-rate line of the log, release builds too)
/// while leonida's own frame generation runs or ran since the last.
pub(crate) fn report_line() {
    let take = |v: &AtomicU64| v.swap(0, Relaxed);
    // Every count taken first, so that a stretch with nothing to say leaves
    // none to the next line.
    let title = take(&RUN_TITLE);
    let (generated, kept) = (take(&RUN_SHOWN_GENERATED), take(&RUN_SHOWN_KEPT));
    let evaluations = take(&RUN_EVALS);
    let (failed, late, let_go, present_failed) =
        (take(&RUN_EVALS_FAILED), take(&RUN_LATE), take(&RUN_LET_GO), take(&RUN_PRESENT_FAILED));
    if title == 0 && generated == 0 && kept == 0 && evaluations == 0 {
        // (Samples of Streamline's presents are its own line's to take.)
        return;
    }
    let shown = displayed_said();
    tracing::info!(
        "  frame generation {}: {title} title frames, {evaluations} evaluations ({} failed), presented {generated} generated \
         and {kept} title pictures ({} late), {} generated let go before their time, {} presents not plainly succeeded; \
         of those presents {shown}",
        match (running(), generated_each()) {
            (Some(generator), n) if n != 0 => format!("{} {}x", generator.name(), n + 1),
            _ => "off".to_owned(),
        },
        failed,
        late,
        let_go,
        present_failed,
    );
}

fn describe(texture: &ID3D12Resource) -> (D3D12_RESOURCE_DESC, (u64, u32, i32)) {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    (desc, (desc.Width, desc.Height, desc.Format.0))
}

/// A texture of ours like `desc`, in `state`.
pub(crate) fn texture(desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> Option<ID3D12Resource> {
    let host = crate::host::host()?;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    match unsafe { host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made) } {
        Ok(()) => made.inspect(|t| {
            crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, t);
            crate::residency::set_resource(&host.device, t, crate::residency::Priority::Critical);
        }),
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    error = %e,
                    width = desc.Width,
                    height = desc.Height,
                    format = desc.Format.0,
                    "frame generation: a texture of ours could not be made (said once)"
                );
            }
            None
        }
    }
}

/// Our copies for a depth and a motion vector texture of the title: the
/// ones there are if they fit, else new ones.
fn input_copies(depth: &ID3D12Resource, vectors: &ID3D12Resource) -> Option<Arc<InputCopies>> {
    let (depth_desc, depth_key) = describe(depth);
    let (vectors_desc, vectors_key) = describe(vectors);
    let mut set = held(&COPIES);
    let keys = [depth_key, vectors_key];
    match pick_copies(&mut set, |c| c.made_for == keys, crate::xefg::keeps_inputs(), MOST_COPIES) {
        Picked::Reused(copies) => return Some(copies),
        Picked::Oldest(copies) => {
            COPIES_OLDEST.fetch_add(1, Relaxed);
            return Some(copies);
        }
        Picked::Make => {}
    }
    // As the title's, less what only its own use needs: a copy is written
    // by copies and read by the feature.
    let like = |mut desc: D3D12_RESOURCE_DESC| {
        desc.Alignment = 0;
        desc.Flags &= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        desc
    };
    let made = Arc::new(InputCopies {
        depth: texture(&like(depth_desc), INPUT_REST)?,
        vectors: texture(&like(vectors_desc), INPUT_REST)?,
        made_for: [depth_key, vectors_key],
    });
    COPIES_MADE.fetch_add(1, Relaxed);
    tracing::debug!(
        depth = format_args!("{}x{} format {}", depth_key.0, depth_key.1, depth_key.2),
        motion_vectors = format_args!("{}x{} format {}", vectors_key.0, vectors_key.1, vectors_key.2),
        "frame generation: copies of the frame's depth and motion vectors made"
    );
    set.push(made.clone());
    Some(made)
}

/// What [`pick_copies`] found.
enum Picked<T> {
    /// A pair that fits, free to be written.
    Reused(Arc<T>),
    /// All are held and there is no room for another: the one given the longest ago.
    Oldest(Arc<T>),
    /// None: one is to be made, and pushed.
    Make,
}

/// Of `set`, our pairs of copies, one that `fits` the title's textures.
/// Pairs that do not fit are let go (whoever holds one still has it). Not
/// `apart`: the first that fits, whoever holds it (its writes and reads are
/// in the graphics queue's order); else none is left, to make the one.
/// `apart` (Intel's swap chain may read a pair after the list that tagged it
/// has run, `crate::xefg::keeps_inputs`): only one nobody else holds, else
/// one is made while there are fewer than `most`, else the one given the
/// longest ago (`set` is kept in the order they were given in). That one is
/// written behind the reads of the frame that named it, `most` presents ago:
/// they are in lists submitted to the same queue before this frame's. A
/// holder counts until the card has run its list, so with some frames under
/// way every pair is held at once; a frame left without inputs for that
/// turned the generation off and on again several times a second.
fn pick_copies<T>(set: &mut Vec<Arc<T>>, fits: impl Fn(&T) -> bool, apart: bool, most: usize) -> Picked<T> {
    set.retain(|c| fits(c));
    let free = set.iter().position(|c| !apart || Arc::strong_count(c) == 1);
    let at = match free {
        Some(at) => at,
        None if apart && !set.is_empty() && set.len() >= most => 0,
        None => return Picked::Make,
    };
    let given = set.remove(at);
    set.push(given.clone());
    if free.is_some() { Picked::Reused(given) } else { Picked::Oldest(given) }
}

/// What the card's time in [`dispatched`]'s copies goes under
/// (`crate::cardzones`).
pub(crate) const CARD_INPUTS: &str = "layer: frame generation's copies of depth and motion vectors";

/// The title's upscaler dispatch was answered on `list`, the host side of
/// `title_list`: the frame's depth and motion vectors are copied where the
/// dispatch stands, and its camera is read.
pub(crate) fn dispatched(list: &HostList, title_list: This, d: &Dispatched) {
    // Streamline's frame generation (`crate::slfg`) and Intel's
    // (`crate::xefg`) tag the same copies.
    // Frame Warp reads the same copies and camera ([`take_for_framewarp`]).
    if !armed()
        && streamline_count() == 0
        && !(crate::xefg::presents() && asked() != 0)
        && !crate::framewarp::runs()
    {
        return;
    }
    let _zone = leonida_tracy::zone!("frame generation: copy the frame's inputs");
    let (Some(depth), Some(vectors)) = (crate::resource::host_resource(d.depth), crate::resource::host_resource(d.vectors)) else {
        return;
    };
    let Some(copies) = input_copies(depth, vectors) else { return };
    const COPY_SOURCE: u32 = 0x800;
    crate::list::uses(list, d.depth, COPY_SOURCE);
    crate::list::uses(list, d.vectors, COPY_SOURCE);
    crate::cardzones::own(list, CARD_INPUTS);
    // SAFETY: an open host list; the title's two textures in the layouts
    // it hands them to its upscaler in, which shaders read and so a copy
    // may (`crate::barriers`); our two, which every list leaves in their
    // state of rest.
    unsafe {
        list.list.ResourceBarrier(&[
            transition(&copies.depth, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
            transition(&copies.vectors, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.list.CopyResource(&copies.depth, depth);
        list.list.CopyResource(&copies.vectors, vectors);
        list.list.ResourceBarrier(&[
            transition(&copies.depth, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
            transition(&copies.vectors, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
        ]);
    }
    list.hold(Box::new(copies.clone()));
    COPIED.fetch_add(1, Relaxed);
    let camera = CAMERA_SOURCE.get().and_then(|read| read());
    let pose = camera.as_ref().and_then(|c| View::of_dispatch(c, d.planes, d.fov, d.depth_inverted)).map(|view| view.pose());
    let frame = crate::frame::current();
    let before = held(&LAST_DISPATCH).replace((frame, pose));
    let inputs = Inputs {
        copies,
        render: d.render,
        vectors_size: if d.vectors_at_output { d.upscale } else { d.render },
        vectors_scale: d.vectors_scale,
        jitter: d.jitter,
        reset: if resets_at_cuts() { kept_reset(d.reset, before, frame, pose) } else { d.reset },
        planes: d.planes,
        fov: d.fov,
        depth_inverted: d.depth_inverted,
        vectors_jittered: d.vectors_jittered,
        vectors_at_output: d.vectors_at_output,
        camera,
        consumed: crate::framewarp::snapshot_consumed(),
    };
    if crate::framewarp::runs() {
        // The newest camera the render thread made, for a warp of an older frame.
        let view = inputs.camera.as_ref().filter(|_| !inputs.reset).and_then(|c| View::of(c, &inputs));
        crate::framewarp::publish_view(view, inputs.consumed);
    }
    let key = title_list as usize;
    let mut pending = held(&PENDING);
    // A list may record another upscaler dispatch before it is submitted.
    pending.retain(|(k, _)| *k != key);
    if pending.len() >= 8 {
        pending.remove(0);
        UNSUBMITTED.fetch_add(1, Relaxed);
    }
    pending.push((key, inputs));
    PENDING_ANY.store(true, Relaxed);
}

/// Where a camera stands, its back axis and its vertical field of view (radians).
type Pose = ([f64; 3], [f64; 3], f64);

/// The title's frame and its camera at the last dispatch whose inputs were copied ([`kept_reset`]).
static LAST_DISPATCH: Mutex<Option<(u64, Option<Pose>)>> = Mutex::new(None);

/// Whether the camera went from `a` to `b` by a cut: 25 m away, turned by 45 degrees or more, or a field of view a
/// quarter wider or narrower, from one frame to the next.
fn cut(a: &Pose, b: &Pose) -> bool {
    let far: f64 = (0..3).map(|i| (b.0[i] - a.0[i]).powi(2)).sum();
    let along: f64 = (0..3).map(|i| a.1[i] * b.1[i]).sum();
    far > 25.0 * 25.0 || along < std::f64::consts::FRAC_1_SQRT_2 || (b.2 - a.2).abs() > 0.25 * a.2
}

/// Whether frame generation starts anew where the title asked its upscaler to (`asked`): only where a cut is not ruled
/// out, as with no dispatch the frame before (`before`: that one's frame and camera), a camera not known, or a cut
/// since. The title asks also where the camera has gone on as ever, and then a generated picture was lost for nothing.
/// The upscaler itself takes every reset the title asks. Adapted from a GPL-3.0-or-later port (README).
fn kept_reset(asked: bool, before: Option<(u64, Option<Pose>)>, frame: u64, now: Option<Pose>) -> bool {
    match (before, now) {
        (Some((then, Some(a))), Some(b)) => asked && (frame > then.saturating_add(1) || cut(&a, &b)),
        _ => asked,
    }
}

/// `LEONIDA_FG_RESET_CUTS`, on unless turned off.
fn resets_at_cuts() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_FG_RESET_CUTS"))
}

fn take_pending<T>(pending: &mut Vec<(usize, T)>, list: usize) -> Option<T> {
    let index = pending.iter().position(|(key, _)| *key == list)?;
    Some(pending.remove(index).1)
}

/// The title discards this recording on list reset or destruction. Inputs
/// already moved to SUBMITTED still belong to the upcoming present.
pub(crate) fn discard_recording(list: This) {
    if !PENDING_ANY.load(Relaxed) {
        return;
    }
    let mut pending = held(&PENDING);
    let _ = take_pending(&mut pending, list as usize);
    PENDING_ANY.store(!pending.is_empty(), Relaxed);
}

/// The title submits `lists`, in this order, on the thread that presents:
/// on the card's queue now, or held by their queue and run by the next
/// present at the latest (`crate::queue::release_held`).
pub(crate) fn submitted(lists: &[This]) {
    if !PENDING_ANY.load(Relaxed) {
        return;
    }
    let mut pending = held(&PENDING);
    for &list in lists {
        if let Some(mut inputs) = take_pending(&mut pending, list as usize) {
            let mut submitted = held(&SUBMITTED);
            // A dispatch no present took: its reset still counts.
            inputs.reset |= submitted.as_ref().is_some_and(|earlier| earlier.reset);
            *submitted = Some(inputs);
        }
    }
    PENDING_ANY.store(!pending.is_empty(), Relaxed);
}

#[cfg(test)]
#[test]
fn the_title_s_reset_stands_where_a_cut_is_not_ruled_out() {
    let at = |x: f64| -> Pose { ([x, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0) };
    let before = Some((10, Some(at(0.0))));
    // The frame after, half a metre on: the title's camera at 200 km/h and 100 frames a second.
    assert!(!kept_reset(true, before, 11, Some(at(0.5))));
    assert!(!kept_reset(false, before, 11, Some(at(50.0))), "none where the title asked none");
    // A cut to another place, another direction, another lens.
    let turned: Pose = ([0.0; 3], [0.8, 0.0, 0.6], 1.0);
    let zoomed: Pose = ([0.0; 3], [0.0, 0.0, 1.0], 0.7);
    assert!([at(50.0), turned, zoomed].into_iter().all(|to| kept_reset(true, before, 11, Some(to))));
    // A frame without a dispatch, a camera not known, no dispatch before.
    assert!(kept_reset(true, before, 12, Some(at(0.5))));
    assert!(kept_reset(true, before, 11, None) && kept_reset(true, Some((10, None)), 11, Some(at(0.5))));
    assert!(kept_reset(true, None, 11, Some(at(0.5))));
}

#[cfg(test)]
#[test]
fn a_discarded_recording_has_no_inputs_when_its_list_is_reused() {
    let mut pending = vec![(1, "discarded recording"), (2, "another list")];
    assert_eq!(take_pending(&mut pending, 1), Some("discarded recording"));
    assert_eq!(take_pending(&mut pending, 1), None);
    assert_eq!(take_pending(&mut pending, 2), Some("another list"));
}

type M4 = [[f64; 4]; 4];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0; 4]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

/// The title's camera for a dispatch of `planes`, `fov` (radians) and depth
/// direction (`crate::rr`); `None` without a matching record.
pub(crate) fn title_view(planes: [f32; 2], fov: f32, depth_inverted: bool) -> Option<View> {
    let camera = CAMERA_SOURCE.get().and_then(|read| read())?;
    View::of_dispatch(&camera, planes, fov, depth_inverted)
}

fn single(m: &M4) -> [[f32; 4]; 4] {
    m.map(|row| row.map(|v| v as f32))
}

/// A camera as the feature wants it. Vectors are rows and a matrix stands
/// to their right, as in the title: translation in the fourth row.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View {
    /// Camera space to the world, and back.
    pub(crate) to_world: M4,
    pub(crate) from_world: M4,
    /// Camera space to clip space without jitter, and back.
    pub(crate) to_clip: M4,
    pub(crate) from_clip: M4,
    pub(crate) near: f32,
    pub(crate) far: f32,
    /// Radians.
    pub(crate) fov: f32,
    pub(crate) aspect: f32,
}

impl View {
    /// As DLSS Ray Reconstruction takes it: world to view and view to clip,
    /// row vectors.
    pub(crate) fn matrices(&self) -> [[[f32; 4]; 4]; 2] {
        [single(&self.from_world), single(&self.to_clip)]
    }

    /// From the title's camera, if it is one: finite, its axes of length
    /// one and at right angles, and its projection the one the dispatch
    /// names.
    fn of(camera: &Camera, inputs: &Inputs) -> Option<View> {
        View::of_dispatch(camera, inputs.planes, inputs.fov, inputs.depth_inverted)
    }

    /// Where it is in the world.
    pub(crate) fn place(&self) -> [f32; 3] {
        [0, 1, 2].map(|j| self.to_world[3][j] as f32)
    }

    /// Its up and back axes in the world.
    pub(crate) fn up_and_back(&self) -> [[f32; 3]; 2] {
        [1, 2].map(|i: usize| [0, 1, 2].map(|j: usize| self.to_world[i][j] as f32))
    }

    /// Where it is, where it looks and its field of view.
    fn pose(&self) -> Pose {
        let row = |i: usize| [0, 1, 2].map(|j| self.to_world[i][j]);
        (row(3), row(2), f64::from(self.fov))
    }

    /// [`View::of`], from what it reads of the dispatch: its two planes, its
    /// field of view in radians and whether its depth is inverted.
    pub(crate) fn of_dispatch(camera: &Camera, planes: [f32; 2], dispatch_fov: f32, depth_inverted: bool) -> Option<View> {
        let m = camera.matrix;
        let axis = |i: usize| [f64::from(m[i][0]), f64::from(m[i][1]), f64::from(m[i][2])];
        let (right, up, back, at) = (axis(0), axis(1), axis(2), axis(3));
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let all = [right, up, back, at];
        if !all.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let unit = |a: [f64; 3]| (dot(a, a) - 1.0).abs() < 0.02;
        let square = |a: [f64; 3], b: [f64; 3]| dot(a, b).abs() < 0.02;
        if !(unit(right) && unit(up) && unit(back) && square(right, up) && square(up, back) && square(back, right)) {
            return None;
        }
        // Whichever way round the record has them (the title swaps the
        // dispatch's two when its depth is inverted).
        let (near, far) = (f64::from(camera.near.min(camera.far)), f64::from(camera.near.max(camera.far)));
        let fov = f64::from(camera.fov_degrees).to_radians();
        let aspect = f64::from(camera.aspect);
        if !(near > 0.0 && far > near && far.is_finite() && fov > 0.01 && fov < 3.1 && aspect > 0.1 && aspect < 10.0) {
            return None;
        }
        // The dispatch's planes and field of view come from this record.
        let (least, most) = (f64::from(planes[0].min(planes[1])), f64::from(planes[0].max(planes[1])));
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs());
        if !(close(near, least) && close(far, most) && close(fov, f64::from(dispatch_fov))) {
            return None;
        }
        let to_world = [
            [right[0], right[1], right[2], 0.0],
            [up[0], up[1], up[2], 0.0],
            [back[0], back[1], back[2], 0.0],
            [at[0], at[1], at[2], 1.0],
        ];
        // The inverse of a rotation and a translation.
        let from_world = [
            [right[0], up[0], back[0], 0.0],
            [right[1], up[1], back[1], 0.0],
            [right[2], up[2], back[2], 0.0],
            [-dot(at, right), -dot(at, up), -dot(at, back), 1.0],
        ];
        // The camera looks down its negative third axis; depth runs from 0
        // at the near plane to 1 at the far one, or the other way round.
        let (sx, sy) = (1.0 / ((fov / 2.0).tan() * aspect), 1.0 / (fov / 2.0).tan());
        let (a, b) = if depth_inverted {
            (near / (far - near), near * far / (far - near))
        } else {
            (far / (near - far), near * far / (near - far))
        };
        let to_clip = [[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
        let from_clip = [[1.0 / sx, 0.0, 0.0, 0.0], [0.0, 1.0 / sy, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0 / b], [0.0, 0.0, -1.0, a / b]];
        Some(View { to_world, from_world, to_clip, from_clip, near: near as f32, far: far as f32, fov: fov as f32, aspect: aspect as f32 })
    }

    /// This camera's clip space to `other`'s.
    pub(crate) fn clip_to_clip_of(&self, other: &View) -> M4 {
        mul(&mul(&mul(&self.from_clip, &self.to_world), &other.from_world), &other.to_clip)
    }

    /// The camera in the world: its right, up and forward axes and its
    /// position.
    fn axes(&self) -> [[f32; 3]; 4] {
        let row = |i: usize, sign: f64| [0, 1, 2].map(|j| (self.to_world[i][j] * sign) as f32);
        [row(0, 1.0), row(1, 1.0), row(2, -1.0), row(3, 1.0)]
    }
}

/// A list of ours and its allocator, our fence's value behind its last
/// run, and that run's marks for the card's time.
struct OwnList {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent: u64,
    zones: crate::cardzones::OwnerLanded,
}

/// What the card's time goes under (`crate::cardzones`) in the list that
/// generates, before the generation; and in a list that shows a picture.
const CARD_KEPT: &str = "layer: frame generation's copies of the title's picture";
const CARD_SHOWN: &str = "layer: frame generation's pictures into the window";

/// Of lists whose last runs our fence was signalled `sent` behind (0: never
/// run), the places of those that have run by the fence's value `finished`,
/// in the order they ran.
fn ran_in_order(sent: impl Iterator<Item = u64>, finished: u64) -> Vec<usize> {
    let mut ran: Vec<(u64, usize)> = sent
        .enumerate()
        .filter(|&(_, sent)| sent != 0 && sent <= finished)
        .map(|(place, sent)| (sent, place))
        .collect();
    ran.sort_unstable();
    ran.into_iter().map(|(_, place)| place).collect()
}

/// The pictures of ours a frame goes through: the title's own, kept until
/// it is shown, and the generated ones; and our copies of the planes the
/// title lays over its picture, each with the format it is read in.
struct Pictures {
    kept: ID3D12Resource,
    /// `kept` is a texture no shader writes ([`Presenting::pictures_for`]).
    kept_plain: bool,
    generated: Vec<ID3D12Resource>,
    over: Vec<(ID3D12Resource, DXGI_FORMAT)>,
    made_for: (u32, u32, i32),
    /// Width, height and format of each of the title's planes over it.
    over_for: Vec<(u64, u32, i32)>,
}

/// What a generator's feature is made for: one is made again when any of
/// it changes.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Made {
    generator: Generator,
    /// The pictures' width, height and format.
    picture: (u32, u32, i32),
    render: [u32; 2],
    /// FSR's creation flags ([`crate::fsrfg::flags`]); 0 for DLSS.
    flags: u32,
}

/// A generator's feature: NGX's, or AMD's context.
struct Feature {
    of: Of,
    made_for: Made,
}

enum Of {
    Ngx(NgxFeature),
    Fsr(crate::fsrfg::Context),
    Mvfg(crate::mvfg::Context),
}

/// NGX's feature and the map it is evaluated with.
struct NgxFeature {
    handle: usize,
    params: usize,
}

impl Drop for NgxFeature {
    fn drop(&mut self) {
        let Some(ngx) = crate::dlss::ngx() else { return };
        let _held = crate::dlss::lock();
        // SAFETY: a handle and a map from the core; every list of ours that
        // evaluated the feature has run ([`Presenting::retire`], or waited
        // for when frame generation goes off: [`switch`]).
        unsafe {
            let result = (ngx.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(result = %result_text(result), "DLSS frame generation: the feature could not be released");
            }
            (ngx.destroy)(self.params as *mut Params);
        }
    }
}

/// One of our pictures to show.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Generated(usize),
    Kept,
}

/// A late pacer cannot display pictures at deadlines already passed.
/// Keep the newest one due, but never skip the title's own picture.
fn take_due(waiting: &mut VecDeque<(Instant, Shown)>, now: Instant) -> Option<(Shown, u64)> {
    let mut skipped = 0;
    while let Some(&(at, shown)) = waiting.front() {
        if at > now { break; }
        waiting.pop_front();
        if shown == Shown::Kept || waiting.front().is_none_or(|&(next, _)| next > now) {
            return Some((shown, skipped));
        }
        skipped += 1;
    }
    None
}

#[cfg(test)]
#[test]
fn late_pacer_skips_only_superseded_generated_pictures() {
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let batch = || VecDeque::from([(at(8), Shown::Generated(1)), (at(16), Shown::Generated(2)), (at(24), Shown::Kept)]);
    let mut q = batch();
    assert!(take_due(&mut q, at(7)).is_none());
    for (ms, want) in [(8, Shown::Generated(1)), (16, Shown::Generated(2)), (24, Shown::Kept)] {
        assert!(take_due(&mut q, at(ms)) == Some((want, 0)));
    }
    let mut q = batch();
    assert!(take_due(&mut q, at(17)) == Some((Shown::Generated(2), 1)));
    assert!(take_due(&mut q, at(24)) == Some((Shown::Kept, 0)));
    let mut q = batch();
    assert!(take_due(&mut q, at(40)) == Some((Shown::Kept, 2)));
    assert!(q.is_empty());
}

/// Everything the presenting side has, under one lock: the thread that
/// presents the title's frames and [`pacer`] take turns.
struct Presenting {
    swap_chain: IDXGISwapChain3,
    /// The size and format of the swap chain's buffers.
    window: ([u32; 2], DXGI_FORMAT),
    fence: ID3D12Fence,
    /// The value last signalled behind a list of ours.
    sent: u64,
    lists: Vec<OwnList>,
    pictures: Option<Arc<Pictures>>,
    feature: Option<Arc<Feature>>,
    /// What a feature that could not be made was asked for: not asked again.
    refused: Option<Made>,
    /// Things lists of ours name, each until our fence passes its value.
    retiring: Vec<(u64, Box<dyn std::any::Any + Send>)>,
    /// The pictures still to show of the title's last frame, with their times.
    waiting: VecDeque<(Instant, Shown)>,
    /// The title's last present, and the time between its presents.
    last: Option<Instant>,
    interval: Duration,
    /// The last frame's camera, if the frame before this one was generated to.
    earlier: Option<View>,
    /// The next evaluation starts anew: the frame before it was not given
    /// to the feature.
    anew: bool,
    /// The time between the title's last two presents.
    step: Duration,
    failures: u32,
    /// The title's frames in a row that came without inputs ([`idle`]).
    idle_frames: u32,
    /// What sets the player's car apart in DLSS's inputs, where it is asked for (`crate::fgcar`).
    car: crate::fgcar::ForDlss,
    /// The feature was made anew after an evaluation NGX failed with
    /// `PlatformError`, and no evaluation has succeeded since
    /// ([`remakes_after`]).
    platform_remade: bool,
    /// The first generated picture of the title's last frame, until the card
    /// has made it: our fence's value behind it, and the title's present.
    /// The pictures that wait are shown at their steps from when it is made
    /// ([`pacer`]), not from the present: it is shown the moment it is made,
    /// a generation's time after the present, and the title's own picture,
    /// ready long before its time, would otherwise follow it by that much
    /// less than a step (short and long steps in turn).
    anchor: Option<(u64, Instant)>,
    /// Where the swap chain is on the presents' own queue
    /// ([`crate::show_queue`]): what is shown from there. [`Self::waiting`]
    /// and [`Self::anchor`] are then not used.
    show: Option<ShowSide>,
}

/// The pictures of one of the title's frames, to be shown from the presents'
/// own queue once the graphics queue has made them.
struct Batch {
    pictures: Arc<Pictures>,
    window: ([u32; 2], DXGI_FORMAT),
    /// [`Presenting::fence`]'s value behind the list that makes them.
    made: u64,
    /// Those not shown yet, in order; the title's own last.
    left: VecDeque<Shown>,
}

/// The presenting side on the presents' own queue.
struct ShowSide {
    /// Signalled on that queue behind each list of ours there.
    fence: ID3D12Fence,
    sent: u64,
    lists: Vec<OwnList>,
    retiring: Vec<(u64, Box<dyn std::any::Any + Send>)>,
    sets: Vec<PictureSet>,
    /// The frames sets were asked for, and the most sets there have been.
    asked: u64,
    most: usize,
    /// None was free for the last frame.
    full: bool,
    batches: VecDeque<Batch>,
    /// When the last picture was shown ([`crate::show_queue::shown_at`]).
    last: Option<Instant>,
}

/// A set of pictures made for the presents' own queue.
struct PictureSet {
    pictures: Arc<Pictures>,
    /// [`ShowSide::fence`]'s value behind the last list that reads it.
    read: u64,
    /// [`ShowSide::asked`] as it was last given.
    used: u64,
}

/// The picture sets a card some frames behind can have in use at once: being
/// made, made and waiting, and shown.
const PICTURE_SETS: usize = 5;

/// The card memory all sets together may take, but for the three a card one
/// frame behind needs.
const PICTURE_SETS_BYTES: u64 = 600 << 20;

/// A set is let go where this many frames did without it.
const PICTURE_SET_IDLE: u64 = 300;

/// The most sets of pictures of `bytes` each.
fn most_sets(bytes: u64) -> usize {
    ((PICTURE_SETS_BYTES / bytes.max(1)) as usize).clamp(3, PICTURE_SETS)
}

/// What the rule of the sets knows of one: it is of the frame's sizes, its last
/// list that reads it has run, and a batch that waits has it.
#[derive(Clone, Copy, Debug)]
struct SetState {
    fits: bool,
    read: bool,
    waits: bool,
}

#[derive(Debug, PartialEq)]
enum Set {
    /// This one is written again.
    Again(usize),
    New,
    /// None is free and there are as many as may be.
    None,
}

/// The set the next frame's pictures go into: one that fits, that nothing on
/// the presents' queue reads any more and that no batch waits to show; the
/// graphics queue's own lists write them in their order.
fn set_for_frame(sets: &[SetState], most: usize) -> Set {
    match sets.iter().position(|s| s.fits && s.read && !s.waits) {
        Some(place) => Set::Again(place),
        None if sets.len() < most => Set::New,
        None => Set::None,
    }
}

#[cfg(test)]
#[test]
fn a_set_is_written_again_only_when_nothing_reads_it_or_waits_to_show_it() {
    let free = SetState { fits: true, read: true, waits: false };
    for (state, want) in [
        (free, Set::Again(0)),
        (SetState { fits: false, ..free }, Set::New),
        (SetState { read: false, ..free }, Set::New),
        (SetState { waits: true, ..free }, Set::New),
    ] {
        assert_eq!(set_for_frame(&[state], 3), want, "{state:?}");
    }
    let busy = SetState { read: false, ..free };
    assert_eq!(set_for_frame(&[busy, busy, free], 3), Set::Again(2));
    assert_eq!(set_for_frame(&[busy, busy, busy], 3), Set::None);
    assert_eq!(set_for_frame(&[], 3), Set::New);
}

#[cfg(test)]
#[test]
fn the_sets_are_bounded_by_what_they_take() {
    assert_eq!(most_sets(30 << 20), PICTURE_SETS);
    assert_eq!(most_sets(150 << 20), 4);
    assert_eq!(most_sets(332 << 20), 3);
    assert_eq!(most_sets(0), PICTURE_SETS);
}

/// What [`pacer`] does next, with the presents on their own queue.
#[derive(Debug, PartialEq)]
enum Next {
    /// Nothing waits: until told.
    Idle,
    /// A picture is due then.
    Wait(Duration),
    /// The card has not made them yet: look again then.
    Look(Duration),
    /// Something was shown: look again.
    Again,
}

impl ShowSide {
    fn new(host: &Host) -> Option<ShowSide> {
        // SAFETY: plain object creation.
        let fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        Some(ShowSide {
            fence,
            sent: 0,
            lists: Vec::new(),
            retiring: Vec::new(),
            sets: Vec::new(),
            asked: 0,
            most: 0,
            full: false,
            batches: VecDeque::new(),
            last: None,
        })
    }

    /// Waits until every list of ours there has run (bounded).
    fn wait(&self) {
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.fence.GetCompletedValue() } < self.sent && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// Of pictures of one frame that wait: the generated ones, and the title's own.
fn unshown(left: &VecDeque<Shown>) -> (u64, u64) {
    let kept = left.iter().filter(|shown| **shown == Shown::Kept).count();
    ((left.len() - kept) as u64, kept as u64)
}

#[cfg(test)]
#[test]
fn the_card_has_made_the_batches_up_to_its_fence() {
    assert_eq!(made_batches([3, 5, 8].into_iter(), 2), 0);
    assert_eq!(made_batches([3, 5, 8].into_iter(), 5), 2);
    assert_eq!(made_batches([3, 5, 8].into_iter(), 9), 3);
    assert_eq!(unshown(&VecDeque::from([Shown::Generated(0), Shown::Generated(1), Shown::Kept])), (2, 1));
    assert_eq!(unshown(&VecDeque::from([Shown::Kept])), (0, 1));
    assert_eq!(unshown(&VecDeque::new()), (0, 0));
}

/// Of batches whose lists' values are `made`, oldest first, those the card has
/// made as `finished` says.
fn made_batches(made: impl Iterator<Item = u64>, finished: u64) -> usize {
    made.take_while(|made| *made <= finished).count()
}

// SAFETY: host objects that are free-threaded (a swap chain, a fence, lists
// used by whoever holds the lock) and plain values.
unsafe impl Send for Presenting {}
// SAFETY: two integers that name NGX objects, used under `crate::dlss::lock`.
unsafe impl Send for NgxFeature {}
// SAFETY: as above.
unsafe impl Sync for NgxFeature {}

static PRESENTING: Mutex<Option<Presenting>> = Mutex::new(None);

/// Told when [`Presenting::waiting`] gains a picture.
static WAITING: Condvar = Condvar::new();

impl Presenting {
    fn new(host: &Host, swap_chain: &IDXGISwapChain3, window: ([u32; 2], DXGI_FORMAT)) -> Option<Presenting> {
        // SAFETY: plain object creation.
        let fence = unsafe { host.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.ok()?;
        Some(Presenting {
            swap_chain: swap_chain.clone(),
            window,
            fence,
            sent: 0,
            lists: Vec::new(),
            pictures: None,
            feature: None,
            refused: None,
            retiring: Vec::new(),
            waiting: VecDeque::new(),
            last: None,
            interval: Duration::from_micros(33_333),
            earlier: None,
            anew: true,
            step: Duration::from_micros(33_333),
            failures: 0,
            idle_frames: 0,
            car: crate::fgcar::ForDlss::default(),
            platform_remade: false,
            anchor: None,
            show: if crate::show_queue::presents() { Some(ShowSide::new(host)?) } else { None },
        })
    }

    /// With the card's time summed (`crate::cardzones::times`): every list
    /// of ours that has run lands its marks, in the order the lists ran.
    /// (A list landed already lands nothing.)
    fn land(&mut self) {
        if !crate::cardzones::times() {
            return;
        }
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        for place in ran_in_order(self.lists.iter().map(|l| l.sent), finished) {
            self.lists[place].zones.landed();
        }
    }

    /// Records with `record` into a list of ours whose last run has
    /// finished (a new one if none has), runs it on the graphics queue and
    /// signals our fence behind it. False if there was no list or it did
    /// not run. The card's time in the list goes under `name` up to where
    /// `record` marks another (`crate::cardzones::OwnerLanded::mark`).
    fn run(
        &mut self,
        host: &Host,
        name: &'static str,
        record: impl FnOnce(&ID3D12GraphicsCommandList, &crate::cardzones::OwnerLanded),
    ) -> bool {
        self.run_over(host, name, None, record)
    }

    /// [`Self::run`] of a list that reads the title's textures `over` (none: only our own), which compute work of the
    /// title's may still be writing ([`Host::run_own_over`]).
    fn run_over(
        &mut self,
        host: &Host,
        name: &'static str,
        over: Option<Vec<usize>>,
        record: impl FnOnce(&ID3D12GraphicsCommandList, &crate::cardzones::OwnerLanded),
    ) -> bool {
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        let_go(&mut self.retiring, finished);
        // (Behind the fence's reading: the list taken below has landed.)
        self.land();
        run_on(host, &mut self.lists, &mut self.sent, finished, Some(name), record, |list, value| match over {
            Some(textures) => host.run_own_over(textures, list, &self.fence, value),
            None => host.run_own(list, &self.fence, value),
        })
    }

    /// As [`Self::run`], on the presents' own queue, once the graphics queue
    /// has reached `made`. (The card's time there goes under no name.)
    fn run_shown(
        &mut self,
        host: &Host,
        turn: &crate::show_queue::Turn,
        made: u64,
        record: impl FnOnce(&ID3D12GraphicsCommandList, &crate::cardzones::OwnerLanded),
    ) -> bool {
        let Some(side) = self.show.as_mut() else { return false };
        // SAFETY: our fence.
        let finished = unsafe { side.fence.GetCompletedValue() };
        let_go(&mut side.retiring, finished);
        run_on(host, &mut side.lists, &mut side.sent, finished, None, record, |list, value| {
            turn.run(list, (&self.fence, made), &side.fence, value)
        })
    }

    /// Keeps `thing` until the list of ours run last has finished.
    fn retire(&mut self, thing: Box<dyn std::any::Any + Send>) {
        self.retiring.push((self.sent, thing));
    }

    /// Shows one of our pictures: put into the swap chain's buffer on a
    /// list of ours, with the planes over it, then presented.
    fn show(&mut self, host: &Host, shown: Shown) {
        let Some(pictures) = self.pictures.clone() else { return };
        self.show_of(host, &pictures, self.window, shown, None);
    }

    /// Shows `shown` of `pictures` in a window of size and format `window`:
    /// with `made`, from the presents' own queue, once the graphics queue's
    /// fence has that value.
    fn show_of(
        &mut self,
        host: &Host,
        pictures: &Arc<Pictures>,
        window: ([u32; 2], DXGI_FORMAT),
        shown: Shown,
        made: Option<u64>,
    ) {
        let source = match shown {
            Shown::Kept => &pictures.kept,
            Shown::Generated(i) => &pictures.generated[i],
        };
        // On the presents' own queue: from the buffer's index to its present
        // no other thread's present comes between.
        let turn = match made {
            Some(_) => match crate::show_queue::turn() {
                Some(turn) => Some(turn),
                None => return,
            },
            None => None,
        };
        // SAFETY: our swap chain.
        let back = unsafe {
            let index = self.swap_chain.GetCurrentBackBufferIndex();
            self.swap_chain.GetBuffer::<ID3D12Resource>(index)
        };
        let Ok(back) = back else { return };
        let (size, format) = window;
        // Copied where it has the window's size, drawn stretched where not.
        let whole = [pictures.made_for.0, pictures.made_for.1] == size
            && !crate::planes::exposure_active()
            && crate::planes::aspect_viewport(size).is_none();
        // The layer's panel over the picture, if one shows: its buffer.
        let mut panel = None;
        let record = |list: &ID3D12GraphicsCommandList, _: &crate::cardzones::OwnerLanded| {
            let mut state = D3D12_RESOURCE_STATE_PRESENT;
            let to = |state: &mut D3D12_RESOURCE_STATES, next: D3D12_RESOURCE_STATES| {
                if *state != next {
                    // SAFETY: an open list of ours and the swap chain's
                    // current buffer, in the state the list left it in.
                    unsafe { list.ResourceBarrier(&[transition(&back, *state, next)]) };
                    *state = next;
                }
            };
            // SAFETY: an open list of ours, the swap chain's current buffer
            // and textures of ours in their states of rest.
            unsafe {
                if whole {
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    list.CopyResource(&back, source);
                }
                if !whole || !pictures.over.is_empty() {
                    to(&mut state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                    if !whole {
                        crate::planes::record(host, list, &back, size, format, source, DXGI_FORMAT(pictures.made_for.2), false);
                    }
                    for (plane, viewed) in &pictures.over {
                        crate::planes::record(host, list, &back, size, format, plane, *viewed, true);
                    }
                }
                if crate::overlay::shown() {
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    panel = crate::overlay::record(host, list, &back, format, size[0], size[1]);
                }
                to(&mut state, D3D12_RESOURCE_STATE_PRESENT);
            }
        };
        let ran = match (made, &turn) {
            (Some(made), Some(turn)) => self.run_shown(host, turn, made, record),
            _ => self.run(host, CARD_SHOWN, record),
        };
        let overlay_ack = panel.and_then(|mut recorded| {
            if !ran {
                recorded.keep.never_ran();
            }
            // Until that list has run (or at once, if it did not).
            match self.show.as_mut().filter(|_| made.is_some()) {
                Some(side) => side.retiring.push((side.sent, Box::new(recorded.keep))),
                None => self.retire(Box::new(recorded.keep)),
            }
            recorded.ack
        });
        if ran {
            self.present(host, overlay_ack, turn);
            match shown {
                Shown::Generated(_) => &RUN_SHOWN_GENERATED,
                Shown::Kept => &RUN_SHOWN_KEPT,
            }
            .fetch_add(1, Relaxed);
        }
    }

    /// (`turn`: the buffer was written on the presents' own queue.)
    fn present(&self, host: &Host, ack: Option<crate::overlay::PresentAck>, turn: Option<crate::show_queue::Turn>) {
        let _zone = leonida_tracy::zone!("frame generation: swap chain Present");
        // Under the graphics queue's lock (`Host::present_swap_chain`): the
        // submit thread's ExecuteCommandLists/Signal on that queue must not
        // run inside the driver at the same time as this Present.
        // On the presents' own queue: under that one's.
        // Reflex: the first picture the presenting thread sends for its frame
        // carries the present's markers (none on the pacer's thread).
        let result = crate::reflex::around_present(|| match turn {
            Some(turn) => turn.present(&self.swap_chain, crate::host::present_flags()),
            None => host.present_swap_chain(&self.swap_chain),
        });
        crate::host::presented(result);
        crate::overlay::acknowledge(result, ack);
        PRESENTED.fetch_add(1, Relaxed);
        if result.0 != 0 {
            RUN_PRESENT_FAILED.fetch_add(1, Relaxed);
        }
        sample_displayed(&self.swap_chain);
    }

    /// The title's next frame is here: of what still waits, the generated
    /// pictures are let go and the title's own picture is shown now.
    fn catch_up(&mut self, host: &Host) {
        while self.show.as_ref().is_some_and(|side| !side.batches.is_empty()) {
            self.catch_up_one(host);
        }
        self.anchor = None;
        let waiting = std::mem::take(&mut self.waiting);
        for (_, shown) in waiting {
            match shown {
                Shown::Generated(_) => {
                    DROPPED.fetch_add(1, Relaxed);
                    RUN_LET_GO.fetch_add(1, Relaxed);
                }
                Shown::Kept => {
                    LATE.fetch_add(1, Relaxed);
                    RUN_LATE.fetch_add(1, Relaxed);
                    self.show(host, Shown::Kept);
                }
            }
        }
    }

    /// What waits is not shown: the next evaluation starts anew.
    fn drop_waiting(&mut self) {
        let mut generated = self.waiting.len() as u64;
        self.waiting.clear();
        if let Some(side) = self.show.as_mut() {
            generated += side.batches.drain(..).map(|batch| unshown(&batch.left).0).sum::<u64>();
            side.last = None;
        }
        DROPPED.fetch_add(generated, Relaxed);
        RUN_LET_GO.fetch_add(generated, Relaxed);
        self.anchor = None;
        self.anew = true;
        self.earlier = None;
    }

    /// Of the oldest frame whose pictures wait for the presents' own queue,
    /// the generated ones are let go and the title's own is shown.
    fn catch_up_one(&mut self, host: &Host) {
        let Some(batch) = self.show.as_mut().and_then(|side| side.batches.pop_front()) else { return };
        let (generated, kept) = unshown(&batch.left);
        DROPPED.fetch_add(generated, Relaxed);
        RUN_LET_GO.fetch_add(generated, Relaxed);
        if kept != 0 {
            LATE.fetch_add(1, Relaxed);
            RUN_LATE.fetch_add(1, Relaxed);
            self.show_of_batch(host, &batch, Shown::Kept);
        }
    }

    /// Shows `shown` of `batch` from the presents' own queue.
    fn show_of_batch(&mut self, host: &Host, batch: &Batch, shown: Shown) {
        self.show_of(host, &batch.pictures, batch.window, shown, Some(batch.made));
        if let Some(side) = self.show.as_mut() {
            let sent = side.sent;
            if let Some(set) = side.sets.iter_mut().find(|set| Arc::ptr_eq(&set.pictures, &batch.pictures)) {
                set.read = sent;
            }
            // Until that list has run, wherever the set goes.
            side.retiring.push((sent, Box::new(batch.pictures.clone())));
            side.last = Some(Instant::now());
        }
    }

    /// The pictures of the title's last frame wait to be shown from the
    /// presents' own queue: `left` of them, made by our list sent last.
    fn to_show(&mut self, left: VecDeque<Shown>) {
        let (made, window) = (self.sent, self.window);
        let Some(pictures) = self.pictures.clone() else { return };
        if let Some(side) = self.show.as_mut() {
            side.batches.push_back(Batch { pictures, window, made, left });
        }
    }

    /// [`pacer`]'s step with the presents on their own queue.
    fn show_next(&mut self, host: &Host) -> Next {
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        let interval = self.interval;
        let Some(side) = self.show.as_mut() else { return Next::Idle };
        if side.batches.is_empty() {
            return Next::Idle;
        }
        let made = made_batches(side.batches.iter().map(|b| b.made), finished);
        if made == 0 {
            return Next::Look(Duration::from_micros(500));
        }
        if made > 2 {
            // Too far behind: this frame's generated pictures are let go.
            self.catch_up_one(host);
            return Next::Again;
        }
        let batch = &mut side.batches[0];
        let count = batch.pictures.generated.len() as u32 + 1;
        let gap = interval / count;
        let now = Instant::now();
        let due = crate::show_queue::due(now, side.last, gap, made > 1);
        if due > now {
            return Next::Wait(due - now);
        }
        let last = side.last;
        let Some(mut batch) = side.batches.pop_front() else { return Next::Idle };
        let Some(shown) = batch.left.pop_front() else { return Next::Again };
        self.show_of_batch(host, &batch, shown);
        if let Some(side) = self.show.as_mut() {
            side.last = Some(crate::show_queue::shown_at(due, now, last, gap));
            if !batch.left.is_empty() {
                side.batches.push_front(batch);
            }
        }
        Next::Again
    }

    /// Waits until every list of ours has run (bounded: a removed device
    /// never signals).
    fn wait(&self) {
        if let Some(side) = &self.show {
            side.wait();
        }
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.fence.GetCompletedValue() } < self.sent && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Our pictures for a frame of this size and format, with `count`
    /// generated ones, and our copies for the planes `over` it.
    ///
    /// `kept_plain`: the title's own picture goes into a texture that shaders may not write, as FSR 3.1 has to be given
    /// it (`crate::fgcar` `Pair` says why). Nothing but a copy writes it either way.
    fn pictures_for(
        &mut self,
        size: [u32; 2],
        format: DXGI_FORMAT,
        count: usize,
        over: &[Over],
        kept_plain: bool,
    ) -> Option<Arc<Pictures>> {
        let key = (size[0], size[1], format.0);
        let (over_descs, over_for): (Vec<_>, Vec<_>) = over.iter().map(|plane| describe(&plane.0.texture)).unzip();
        let fits = |p: &Pictures| {
            p.made_for == key && p.generated.len() == count && p.over_for == over_for && p.kept_plain == kept_plain
        };
        if let Some(side) = self.show.as_mut() {
            // Not the last frame's, which may wait yet: one nothing reads.
            // SAFETY: our fence.
            let finished = unsafe { side.fence.GetCompletedValue() };
            side.asked += 1;
            // Those of another size, and those this many frames did without.
            // (Lists that still name one hold it: [`Self::retiring`] and
            // [`ShowSide::retiring`]; so does a batch.)
            let asked = side.asked;
            side.sets.retain(|set| fits(&set.pictures) && asked - set.used <= PICTURE_SET_IDLE);
            let batches = &side.batches;
            let states: Vec<SetState> = side
                .sets
                .iter()
                .map(|set| SetState {
                    fits: fits(&set.pictures),
                    read: set.read <= finished,
                    waits: batches.iter().any(|b| Arc::ptr_eq(&b.pictures, &set.pictures)),
                })
                .collect();
            let pixel = if format == DXGI_FORMAT_R16G16B16A16_FLOAT { 8 } else { 4 };
            let bytes = u64::from(size[0]) * u64::from(size[1]) * pixel * (count + 1 + over_for.len()) as u64;
            match set_for_frame(&states, most_sets(bytes)) {
                Set::Again(place) => {
                    side.sets[place].used = asked;
                    self.pictures = Some(side.sets[place].pictures.clone());
                    return self.pictures.clone();
                }
                Set::None => {
                    side.full = true;
                    return None;
                }
                Set::New => self.pictures = None,
            }
        }
        if let Some(p) = self.pictures.as_ref().filter(|p| fits(p)) {
            return Some(p.clone());
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let kept = if kept_plain {
            texture(&D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..desc }, PICTURE_REST)?
        } else {
            texture(&desc, PICTURE_REST)?
        };
        let generated = (0..count).map(|_| texture(&desc, PICTURE_REST)).collect::<Option<Vec<_>>>()?;
        // As the title's, less what only its own use needs: a copy is
        // written by copies and read by the draw.
        let over = over_descs
            .into_iter()
            .zip(over)
            .map(|(mut desc, plane)| {
                desc.Alignment = 0;
                desc.Flags = D3D12_RESOURCE_FLAG_NONE;
                Some((texture(&desc, OVER_REST)?, plane.1))
            })
            .collect::<Option<Vec<_>>>()?;
        let made = Arc::new(Pictures { kept, kept_plain, generated, over, made_for: key, over_for });
        if let Some(old) = self.pictures.replace(made.clone()) {
            self.retire(Box::new(old));
        }
        if let Some(side) = self.show.as_mut() {
            side.sets.push(PictureSet { pictures: made.clone(), read: 0, used: side.asked });
            if side.sets.len() > side.most {
                side.most = side.sets.len();
                tracing::info!(sets = side.most, "frame generation: one more set of pictures for the presents' own queue");
            }
        }
        Some(made)
    }
}

/// Lets go of what the lists of ours that have run named: each of `retiring` with the fence's value behind its list,
/// the fence at `finished`.
pub(crate) fn let_go<T>(retiring: &mut Vec<(u64, T)>, finished: u64) {
    retiring.retain(|(value, _)| *value > finished);
}

/// Records with `record` into a list of `lists` whose last run has `finished`
/// (a new one if none has) and sends it with `send`, behind which the fence
/// has the value given, one more than the last `sent`. False if there was no
/// list or it did not run.
fn run_on(
    host: &Host,
    lists: &mut Vec<OwnList>,
    sent: &mut u64,
    finished: u64,
    name: Option<&'static str>,
    record: impl FnOnce(&ID3D12GraphicsCommandList, &crate::cardzones::OwnerLanded),
    send: impl FnOnce(&ID3D12GraphicsCommandList, u64) -> windows::core::Result<()>,
) -> bool {
    let index = match lists.iter().position(|l| l.sent <= finished) {
        Some(i) => i,
        None => {
            // SAFETY: plain object creation.
            let made = unsafe {
                (|| -> windows::core::Result<OwnList> {
                    let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                    let list: ID3D12GraphicsCommandList =
                        host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
                    list.Close()?;
                    Ok(OwnList {
                        allocator,
                        list,
                        sent: 0,
                        zones: Default::default(),
                    })
                })()
            };
            match made {
                Ok(list) => {
                    lists.push(list);
                    lists.len() - 1
                }
                Err(e) => {
                    tracing::warn!(error = %e, "frame generation: no host list");
                    return false;
                }
            }
        }
    };
    let own = &mut lists[index];
    // SAFETY: the list's last run has finished; `record` records into
    // an open list; the list is closed before it runs.
    let ran = unsafe {
        (|| -> windows::core::Result<()> {
            own.allocator.Reset()?;
            own.list.Reset(&own.allocator, None)?;
            if let Some(name) = name {
                own.zones.begin(&own.list, name);
            }
            record(&own.list, &own.zones);
            if name.is_some() {
                own.zones.close(host, &own.list);
            }
            own.list.Close()?;
            send(&own.list, *sent + 1)
        })()
    };
    match ran {
        Ok(()) => {
            *sent += 1;
            own.sent = *sent;
            true
        }
        Err(e) => {
            if name.is_some() {
                own.zones.not_sent();
            }
            tracing::warn!(error = %e, "frame generation: a list of ours did not run");
            false
        }
    }
}

/// Makes the feature `made` names (NGX's on `list`).
fn make_feature(list: &ID3D12GraphicsCommandList, made: Made) -> Option<Feature> {
    let _zone = leonida_tracy::zone!("frame generation: make the feature");
    let (picture, render) = (made.picture, made.render);
    // (What the feature takes of the card is in no pool of the account:
    // the system's figures around its making say it.)
    let memory = |when| {
        if let Some(host) = crate::host::host() {
            host.log_video_memory(when);
        }
    };
    memory("right before the frame generation feature is made");
    let of = match made.generator {
        Generator::Dlss => make_ngx(list, picture, render).map(Of::Ngx),
        generator @ (Generator::Fsr | Generator::Ditto) => match crate::fsrfg::Context::make(
            generator.library(),
            [picture.0, picture.1],
            DXGI_FORMAT(picture.2),
            render,
            made.flags,
        ) {
            Ok(context) => Some(Of::Fsr(context)),
            Err(why) => {
                tracing::error!(
                    picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                    render = format_args!("{}x{}", render[0], render[1]),
                    flags = format_args!("{:#x}", made.flags),
                    "{} frame generation: {why}; the title's frames are presented as they are",
                    generator.name()
                );
                None
            }
        },
        Generator::Mvfg => match crate::mvfg::Context::make([picture.0, picture.1], DXGI_FORMAT(picture.2), render) {
            Ok(context) => Some(Of::Mvfg(context)),
            Err(why) => {
                tracing::error!(
                    picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                    render = format_args!("{}x{}", render[0], render[1]),
                    "MVFG frame generation: {why}; the title's frames are presented as they are"
                );
                None
            }
        },
    };
    memory("right after the frame generation feature is made");
    let of = of?;
    FEATURES[made.generator.index()].fetch_add(1, Relaxed);
    match &of {
        Of::Ngx(_) => tracing::info!(
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            generated_each = generated_each(),
            "DLSS frame generation: feature made"
        ),
        Of::Fsr(context) => {
            if made.generator == Generator::Fsr {
                *held(&FSR_RUNS) = Some(context.provider.clone());
            }
            tracing::info!(
                picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                render = format_args!("{}x{}", render[0], render[1]),
                flags = format_args!("{:#x}", made.flags),
                version = %context.provider,
                card_memory_mb = context.memory / (1 << 20),
                "{} frame generation: context made",
                made.generator.name()
            );
        }
        Of::Mvfg(context) => tracing::info!(
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            card_memory_mb = context.memory / (1 << 20),
            generated_each = generated_each(),
            "MVFG frame generation: context made"
        ),
    }
    Some(Feature { of, made_for: made })
}

/// Makes NGX's feature on `list` for pictures of `picture` and inputs of
/// `render`.
fn make_ngx(list: &ID3D12GraphicsCommandList, picture: (u32, u32, i32), render: [u32; 2]) -> Option<NgxFeature> {
    let ngx = crate::dlss::ngx()?;
    let _held = crate::dlss::lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        tracing::error!(result = %result_text(result), "DLSS frame generation: no parameter map");
        return None;
    }
    let map = Map { params, layout: ngx.layout };
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", picture.0);
    map.set_u32(c"Height", picture.1);
    map.set_u32(c"DLSSG.BackbufferFormat", picture.2 as u32);
    map.set_u32(c"DLSSG.InternalWidth", render[0]);
    map.set_u32(c"DLSSG.InternalHeight", render[1]);
    map.set_u32(c"DLSSG.DynamicResolution", 0);
    crate::mfg::try_unlock_loaded_providers();
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open list of ours, a map of the core's and its out pointer.
    let result = unsafe { (ngx.create)(list.as_raw(), NGX_FEATURE_FRAME_GENERATION, params, &mut handle) };
    crate::mfg::try_unlock_loaded_providers();
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        tracing::error!(
            result = %result_text(result),
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            "DLSS frame generation: the feature could not be made; the title's frames are presented as they are"
        );
        // Given up at the next present, before it takes any lock of the
        // present ([`before_present`]): what to try reads nvngx_dlssg.dll,
        // and neither the NGX lock, [`PRESENTING`] nor the host's presenter
        // is held there.
        NGX_REFUSAL.store(result, Relaxed);
        return None;
    }
    LOOK_FOR_DLSSG.store(true, Relaxed);
    Some(NgxFeature { handle: handle as usize, params: params as usize })
}

/// The last failure NGX returned for making the frame generation feature,
/// taken at the next present by [`before_present`] (0: none since).
static NGX_REFUSAL: AtomicU32 = AtomicU32::new(0);

/// Called by the host at each present before it takes its presenter lock
/// (and so before [`present`] takes [`PRESENTING`]): gives DLSS up where
/// NGX refused its feature at any size since the last present. DLSS goes
/// off at this present ([`wanted`] is asked after).
pub(crate) fn before_present() {
    if LOOK_FOR_DLSSG.swap(false, Relaxed) {
        check_loaded_dlssg();
    }
    take_refusal(&NGX_REFUSAL, &GAVE_UP, || {
        refusal_to_try(
            crate::mfg::external_loaded(),
            crate::dlss::model_folder().is_some(),
            dlssg_version,
        )
    });
}

/// Takes the refusal `refusal` holds (as [`NGX_REFUSAL`]) and gives DLSS
/// up in `slots` where it is for any size ([`give_up_refused`]); true
/// where this call gave it up.
fn take_refusal(
    refusal: &AtomicU32,
    slots: &[OnceLock<String>; 4],
    to_try: impl FnOnce() -> Option<String>,
) -> bool {
    match refusal.swap(0, Relaxed) {
        0 => false,
        result => give_up_refused(slots, result, to_try),
    }
}

/// Whether FSR generating now is FSR taking over from DLSS: no generator but
/// DLSS was named (`asked`: as [`ASKED_GENERATOR`]) and DLSS was given up.
fn takes_over_from_dlss(asked: u32, generator: Generator, dlss_gave_up: bool) -> bool {
    others_stand_in(asked) && generator == Generator::Fsr && dlss_gave_up
}

// Giving DLSS frame generation up at a refusal for any size follows the
// reference build's v1.3.1 fix; the deferred give-up, the advice under an
// external MFG Unlocker and the take-over line are ours.

/// Whether NGX's `result` for making the frame generation feature says this
/// system cannot run it at any size or format: then DLSS is given up for the
/// run, where other refusals are kept for the pictures they were for.
///
/// Only `FeatureNotSupported` (0xBAD00001): "not supported by this system,
/// card or graphics API" (`crate::dlss::result_name`). `FeatureNotFound`
/// (0xBAD00004) is "no feature of this handle", a lookup that failed, not
/// the system; `UnableToInitializeFeature` (0xBAD0000B) and `OutOfDate`
/// (0xBAD0000C) name a library or driver the player can change, and no log
/// shows them at every size yet: they stay kept per picture, as before.
fn refused_at_any_size(result: u32) -> bool {
    result == 0xBAD0_0001
}

/// How the reason of [`give_up_refused`] begins.
const NO_FEATURE: &str = "NGX would not make the feature";

/// Gives DLSS up in `slots` (as [`GAVE_UP`]) where NGX's `result` for
/// making its feature refuses it at any size ([`refused_at_any_size`]):
/// unless another generator is named, FSR then takes over ([`pick`]). True where
/// this call gave it up.
fn give_up_refused(
    slots: &[OnceLock<String>; 4],
    result: u32,
    to_try: impl FnOnce() -> Option<String>,
) -> bool {
    refused_at_any_size(result)
        && give_up_in(
            slots,
            Generator::Dlss,
            format_args!("{NO_FEATURE} ({})", result_text(result)),
            to_try,
        )
}

/// What to try once NGX refused DLSS frame generation at any size: with an
/// external MFG Unlocker loaded (`crate::mfg::external_loaded`), which lets
/// it through only once Streamline started and refuses every creation on
/// this path with 0xBAD00001 (`crate::slfg`), the Streamline backend and
/// its files (the unlocker is loaded whether or not they are there); else
/// as after failures ([`to_try`]).
fn refusal_to_try(
    external_unlocker: bool,
    folder_named: bool,
    dlssg_version: impl FnOnce() -> String,
) -> Option<String> {
    if external_unlocker {
        let [common, dlss_g, reflex, pcl] = crate::slfg::PLUGINS;
        return Some(format!(
            "an external MFG Unlocker is loaded, and lets DLSS frame generation through Streamline only: \
             LEONIDA_FG_BACKEND=streamline, with Streamline's {interposer}, {common}, {dlss_g}, {reflex} and {pcl} \
             in the streamline folder beside leonida.exe (or LEONIDA_STREAMLINE_DIR set to their folder)",
            interposer = crate::slfg::INTERPOSER,
        ));
    }
    to_try(Generator::Dlss, folder_named, dlssg_version)
}

/// What one of NGX's evaluations is told, besides its index.
struct Evaluation<'a> {
    feature: &'a NgxFeature,
    pictures: &'a Pictures,
    inputs: &'a Inputs,
    /// The depth and motion vectors: the inputs' copies, or those with the player's car set apart (`crate::fgcar`).
    depth: &'a ID3D12Resource,
    vectors: &'a ID3D12Resource,
    view: &'a View,
    clip_to_earlier: [[f32; 4]; 4],
    earlier_to_clip: [[f32; 4]; 4],
    reset: bool,
    count: u32,
    /// The colour without the interface (`crate::hudless`), read as
    /// `DLSSG.HUDLess`; none: the input stays empty.
    hudless: Option<&'a ID3D12Resource>,
}

/// Evaluates NGX's generated frame `index` (from 1) on `list`; the result
/// code.
fn evaluate(list: &ID3D12GraphicsCommandList, e: &Evaluation, index: u32) -> u32 {
    let Some(ngx) = crate::dlss::ngx() else { return 0xBAD0_0000 };
    let map = Map { params: e.feature.params as *mut Params, layout: ngx.layout };
    let (inputs, view) = (e.inputs, e.view);
    let to_clip = single(&view.to_clip);
    let from_clip = single(&view.from_clip);
    let identity = single(&[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    let [right, up, forward, at] = view.axes();
    let (width, height) = (inputs.render[0].max(1) as f32, inputs.render[1].max(1) as f32);
    let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
    let _held = crate::dlss::lock();
    map.set_resource(c"DLSSG.Backbuffer", e.pictures.kept.as_raw());
    map.set_resource(c"DLSSG.MVecs", e.vectors.as_raw());
    map.set_resource(c"DLSSG.Depth", e.depth.as_raw());
    map.set_resource(
        c"DLSSG.HUDLess",
        e.hudless.map_or(std::ptr::null_mut(), |t| t.as_raw() as *mut c_void),
    );
    map.set_resource(c"DLSSG.UI", std::ptr::null_mut());
    map.set_resource(c"DLSSG.UIAlpha", std::ptr::null_mut());
    map.set_resource(c"DLSSG.BidirectionalDistortionField", std::ptr::null_mut());
    map.set_resource(c"DLSSG.OutputInterpolated", e.pictures.generated[index as usize - 1].as_raw());
    map.set_resource(c"DLSSG.OutputReal", std::ptr::null_mut());
    map.set_resource(c"DLSSG.OutputDisableInterpolation", std::ptr::null_mut());
    map.set_u32(c"DLSSG.MultiFrameCount", e.count);
    map.set_u32(c"DLSSG.MultiFrameIndex", index);
    map.set_pointer(c"DLSSG.CameraViewToClip", to_clip.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToCameraView", from_clip.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToLensClip", identity.as_ptr().cast());
    map.set_pointer(c"DLSSG.ClipToPrevClip", e.clip_to_earlier.as_ptr().cast());
    map.set_pointer(c"DLSSG.PrevClipToClip", e.earlier_to_clip.as_ptr().cast());
    // The upscaler's jitter is in render pixels; in clip space as the title
    // gives it to its shaders: twice it, with y down, over the size.
    map.set_f32(c"DLSSG.JitterOffsetX", 2.0 * inputs.jitter[0] / width);
    map.set_f32(c"DLSSG.JitterOffsetY", -2.0 * inputs.jitter[1] / height);
    map.set_f32(c"DLSSG.MvecScaleX", scale(inputs.vectors_scale[0]));
    map.set_f32(c"DLSSG.MvecScaleY", scale(inputs.vectors_scale[1]));
    map.set_f32(c"DLSSG.CameraPinholeOffsetX", 0.0);
    map.set_f32(c"DLSSG.CameraPinholeOffsetY", 0.0);
    for (names, v) in [
        ([c"DLSSG.CameraPosX", c"DLSSG.CameraPosY", c"DLSSG.CameraPosZ"], at),
        ([c"DLSSG.CameraUpX", c"DLSSG.CameraUpY", c"DLSSG.CameraUpZ"], up),
        ([c"DLSSG.CameraRightX", c"DLSSG.CameraRightY", c"DLSSG.CameraRightZ"], right),
        ([c"DLSSG.CameraFwdX", c"DLSSG.CameraFwdY", c"DLSSG.CameraFwdZ"], forward),
    ] {
        for (name, value) in names.into_iter().zip(v) {
            map.set_f32(name, value);
        }
    }
    map.set_f32(c"DLSSG.CameraNear", view.near);
    map.set_f32(c"DLSSG.CameraFar", view.far);
    map.set_f32(c"DLSSG.CameraFOV", view.fov);
    map.set_f32(c"DLSSG.CameraAspectRatio", view.aspect);
    map.set_u32(c"DLSSG.ColorBuffersHDR", u32::from(e.pictures.made_for.2 == DXGI_FORMAT_R16G16B16A16_FLOAT.0));
    map.set_u32(c"DLSSG.DepthInverted", u32::from(inputs.depth_inverted));
    map.set_u32(c"DLSSG.CameraMotionIncluded", 1);
    map.set_u32(c"DLSSG.Reset", u32::from(e.reset && index == 1));
    map.set_u32(c"DLSSG.NotRenderingGameFrames", 0);
    map.set_u32(c"DLSSG.OrthoProjection", 0);
    map.set_u32(c"DLSSG.MvecDilated", u32::from(vectors_dilated()));
    // What NVIDIA's own call for this always gives and Streamline does too: what is left out here is whatever the driver's
    // file takes it for. The same values as our route through Streamline ([`Camera`]'s constants).
    map.set_f32(c"DLSSG.MinRelativeLinearDepthObjectSeparation", object_separation(separation_metres(), view.near));
    map.set_f32(c"DLSSG.MvecInvalidValue", crate::slfg::abi::INVALID_FLOAT);
    map.set_u32(c"DLSSG.AutomodeOverrideReset", 0);
    map.set_u32(c"DLSSG.MvecJittered", u32::from(inputs.vectors_jittered));
    map.set_u32(c"DLSSG.MenuDetectionEnabled", 0);
    // The title's textures may be larger than the part a frame uses.
    for (base, size, used) in [
        ([c"DLSSG.MVecsSubrectBaseX", c"DLSSG.MVecsSubrectBaseY"], [c"DLSSG.MVecsSubrectWidth", c"DLSSG.MVecsSubrectHeight"], inputs.vectors_size),
        ([c"DLSSG.DepthSubrectBaseX", c"DLSSG.DepthSubrectBaseY"], [c"DLSSG.DepthSubrectWidth", c"DLSSG.DepthSubrectHeight"], inputs.render),
    ] {
        map.set_u32(base[0], 0);
        map.set_u32(base[1], 0);
        map.set_u32(size[0], used[0]);
        map.set_u32(size[1], used[1]);
    }
    // SAFETY: an open list of ours, a live feature and its map; the
    // matrices the map points to live until the call returns.
    unsafe { (ngx.evaluate)(list.as_raw(), e.feature.handle as *const c_void, map.params, std::ptr::null()) }
}

/// What a comparison of the generated frames changes while the game runs
/// (`apps/leonida` `game_actions`, the commands `fgsep`, `fgdilated`,
/// `fgformats` and `fgcar` of a test): two settings filmed in one run, turn by turn, are
/// compared at the same place and light; two runs are not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Compared {
    /// In place of `LEONIDA_FG_SEPARATION`, in metres; none: DLSS-G's own.
    Separation(Option<f32>),
    /// In place of `LEONIDA_FG_DILATED`.
    Dilated(bool),
    /// In place of `LEONIDA_FG_FORMATS`.
    Formats(bool),
    /// In place of `LEONIDA_FG_CAR_FIX_DLSS`.
    Car(bool),
}

impl Compared {
    /// The separation `metres` asks for: 0 for DLSS-G's own, else as
    /// `LEONIDA_FG_SEPARATION`.
    pub fn separation(metres: f32) -> Option<Compared> {
        if metres == 0.0 {
            return Some(Compared::Separation(None));
        }
        (0.05..=100.0).contains(&metres).then_some(Compared::Separation(Some(metres)))
    }
}

/// [`Compared::Separation`] as last asked: its bits, 0 for DLSS-G's own.
static SEPARATION_ASKED: AtomicU32 = AtomicU32::new(NOT_ASKED);
/// [`Compared::Dilated`] and [`Compared::Formats`] as last asked, 0 or 1.
static DILATED_ASKED: AtomicU32 = AtomicU32::new(NOT_ASKED);
static FORMATS_ASKED: AtomicU32 = AtomicU32::new(NOT_ASKED);
/// [`Compared::Car`] likewise.
static CAR_ASKED: AtomicU32 = AtomicU32::new(NOT_ASKED);
/// The environment decides (as a distance's bits: not a number).
const NOT_ASKED: u32 = u32::MAX;

/// Takes `what` from the next frame given to DLSS-G on.
pub fn compare(what: Compared) {
    match what {
        Compared::Separation(metres) => SEPARATION_ASKED.store(metres.map_or(0, f32::to_bits), Relaxed),
        Compared::Dilated(on) => DILATED_ASKED.store(u32::from(on), Relaxed),
        Compared::Formats(on) => FORMATS_ASKED.store(u32::from(on), Relaxed),
        Compared::Car(on) => CAR_ASKED.store(u32::from(on), Relaxed),
    }
    tracing::info!(?what, "frame generation: a test asks for another setting");
}

fn asked_or(asked: &AtomicU32, otherwise: impl FnOnce() -> bool) -> bool {
    match asked.load(Relaxed) {
        NOT_ASKED => otherwise(),
        on => on != 0,
    }
}

/// Whether DLSS-G is given its inputs with the player's car set apart: a test's answer, else `otherwise`
/// (`crate::fgcar`).
pub(crate) fn car_asked(otherwise: fn() -> bool) -> bool {
    asked_or(&CAR_ASKED, otherwise)
}

/// `LEONIDA_FG_FORMATS=1` (off unless asked), or a test's answer: DLSS-G's
/// options name the formats of the frame's textures (`crate::slfg`).
pub(crate) fn gives_formats() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    asked_or(&FORMATS_ASKED, || *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_FG_FORMATS")))
}

/// `LEONIDA_FG_SEPARATION`, or a test's answer ([`Compared`]): how far apart in
/// depth, in metres, two pixels side by side are for DLSS-G to take them for
/// two objects, not one surface. None: DLSS-G's own ([`SEPARATION`]).
fn separation_metres() -> Option<f32> {
    static METRES: OnceLock<Option<f32>> = OnceLock::new();
    match SEPARATION_ASKED.load(Relaxed) {
        NOT_ASKED => {}
        0 => return None,
        bits => return Some(f32::from_bits(bits)),
    }
    *METRES.get_or_init(|| {
        let value = std::env::var("LEONIDA_FG_SEPARATION").ok()?;
        let metres = separation_from(&value);
        match metres {
            Some(metres) => tracing::info!(metres, "frame generation: depth between two objects given to DLSS-G (LEONIDA_FG_SEPARATION)"),
            None if value.trim().is_empty() => {}
            None => tracing::warn!("LEONIDA_FG_SEPARATION: {value:?} is not a distance from 0.05 to 100 metres; DLSS-G keeps its own"),
        }
        metres
    })
}

fn separation_from(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok().filter(|metres| (0.05..=100.0).contains(metres))
}

/// DLSS-G's default `minRelativeLinearDepthObjectSeparation`, in its unit: the
/// inverse of the depth value (of one less it, not inverted), which is the
/// distance over the near plane's. At the title's near plane on foot, 0.15 m,
/// it is 6 m: a character and what is less than 6 m behind are one surface.
const SEPARATION: f32 = 40.0;

/// `metres` in that unit for a camera whose near plane is at `near`.
fn object_separation(metres: Option<f32>, near: f32) -> f32 {
    match metres {
        Some(metres) if near.is_finite() && near > 0.0 => metres / near,
        _ => SEPARATION,
    }
}

/// `LEONIDA_FG_DILATED=1`: DLSS-G is told the motion vectors are dilated
/// already, so it does not widen the nearer object's vectors by a pixel of
/// the render size itself. The title's are not (its G-buffer's own, as given
/// to DLSS), so off is right by the guide; for comparing the outline of a
/// moving character.
fn vectors_dilated() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    asked_or(&DILATED_ASKED, || {
        *ON.get_or_init(|| {
            let on = leonida_core::switch::on("LEONIDA_FG_DILATED");
            if on {
                tracing::info!("frame generation: DLSS-G is told the motion vectors are dilated already (LEONIDA_FG_DILATED)");
            }
            on
        })
    })
}

/// The settings of a test go before the environment's, each until the next,
/// and a distance NVIDIA's field has no use for is refused.
#[cfg(test)]
#[test]
fn a_tests_setting_goes_before_the_environments() {
    let asked = AtomicU32::new(NOT_ASKED);
    assert!(asked_or(&asked, || true) && !asked_or(&asked, || false));
    asked.store(0, Relaxed);
    assert!(!asked_or(&asked, || true));
    asked.store(1, Relaxed);
    assert!(asked_or(&asked, || false));
    // (None of the distances taken has the bits of "not asked" or of 0.)
    for (metres, setting) in [
        (0.0, Some(Compared::Separation(None))),
        (0.05, Some(Compared::Separation(Some(0.05)))),
        (100.0, Some(Compared::Separation(Some(100.0)))),
        (0.01, None),
        (101.0, None),
        (-1.0, None),
        (f32::NAN, None),
    ] {
        assert_eq!(Compared::separation(metres), setting, "{metres}");
    }
}

#[cfg(test)]
#[test]
fn object_separation_is_in_metres_and_dlss_gs_own_unless_asked() {
    assert_eq!(object_separation(None, 0.15), 40.0);
    // DLSS-G's own is 6 m on foot.
    assert!((object_separation(Some(6.0), 0.15) - 40.0).abs() < 1e-3);
    assert!((object_separation(Some(0.6), 0.15) - 4.0).abs() < 1e-3);
    // The same distance whatever the near plane.
    assert!((object_separation(Some(0.6), 0.3) - 2.0).abs() < 1e-3);
    for near in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(object_separation(Some(1.0), near), 40.0);
    }
    assert_eq!(separation_from(" 0.8 "), Some(0.8));
    for refused in ["", "0", "-1", "101", "NaN", "inf", "near"] {
        assert_eq!(separation_from(refused), None, "{refused:?}");
    }
}

/// Why a generation failed where NGX's evaluation returned the failure
/// `result`.
fn evaluation_failure(result: u32) -> String {
    format!("an evaluation returned {}", result_text(result))
}

#[cfg(test)]
#[test]
fn a_failed_evaluation_names_its_result() {
    assert!(
        evaluation_failure(0xBAD0_0005)
            .starts_with("an evaluation returned 0xbad00005 (InvalidParameter: ")
    );
}

/// A plane the title lays over its picture (a title texture's host copy)
/// and the format it is read in.
pub(crate) type Over<'a> = (&'a crate::resource::HostTexture, DXGI_FORMAT);

/// `generator` goes off at the title's next present ([`switch`]) and stays
/// off: what failed would fail again.
///
/// `to_try` gives what the player can do about it, if anything; it is asked
/// only where this is the call that gives the generator up.
fn give_up(
    generator: Generator,
    why: std::fmt::Arguments,
    to_try: impl FnOnce() -> Option<String>,
) {
    give_up_in(&GAVE_UP, generator, why, to_try);
}

/// [`give_up`] in `slots` (as [`GAVE_UP`]); true where this call gave
/// `generator` up.
fn give_up_in(
    slots: &[OnceLock<String>; 4],
    generator: Generator,
    why: std::fmt::Arguments,
    to_try: impl FnOnce() -> Option<String>,
) -> bool {
    let why = why.to_string();
    let now = slots[generator.index()].set(why.clone()).is_ok();
    if now {
        let named = !others_stand_in(ASKED_GENERATOR.load(Relaxed));
        tracing::error!(
            "{}",
            give_up_line(generator, &why, named, to_try().as_deref())
        );
    }
    now
}

/// The line that says `generator` is given up for the run: why, what
/// follows (`named`: one other than DLSS was asked for by name, so no other
/// takes over) and, on a line of its own, what to try.
fn give_up_line(generator: Generator, why: &str, named: bool, to_try: Option<&str>) -> String {
    let after = if named {
        "the title's frames are presented as they are"
    } else {
        "the other generator takes over where it can"
    };
    let to_try = to_try.map_or(String::new(), |what| format!("\n  to try: {what}"));
    format!(
        "{} frame generation is off for the rest of the run: {why}; {after}{to_try}",
        generator.name()
    )
}

/// Whether a generator is given up for the run, now that `failures` of its
/// generations failed in a row.
fn gives_up(failures: u32) -> bool {
    failures >= FAILURES_TO_GIVE_UP
}

/// Why a generator is given up after failures in a row, the last of them
/// for `why`.
fn failures_in_a_row(why: &str) -> String {
    format!("{FAILURES_TO_GIVE_UP} generations failed in a row, the last: {why}")
}

/// What a player can try once `generator` is given up after failed
/// generations: for DLSS, whose failures are NGX's refusals, another model
/// or another generator. `folder_named` is as for [`models_place`];
/// `dlssg_version` gives what is said of the model's version
/// ([`dlssg_version`]), and is asked only for DLSS.
fn to_try(
    generator: Generator,
    folder_named: bool,
    dlssg_version: impl FnOnce() -> String,
) -> Option<String> {
    (generator == Generator::Dlss).then(|| {
        format!(
            "another version of nvngx_dlssg.dll in {} ({}), or another generator: \
             LEONIDA_FRAME_GENERATOR=fsr, mvfg or ditto, or the layer's menu (with none or DLSS named, FSR takes \
             over where it can)",
            models_place(folder_named),
            dlssg_version()
        )
    })
}

#[cfg(test)]
mod give_up_tests {
    use super::{
        Generator, Made, FAILURES_TO_GIVE_UP, REFUSES, choose,
        failed, failures_in_a_row, give_up_line, give_up_refused, gives_up, instead,
        makes_none, named_generator, none_offered, others_stand_in, pick, refusal_to_try,
        refused_at_any_size, refuses, result_text, take_refusal,
        takes_over_from_dlss, to_try,
    };
    use std::cell::Cell;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// What `pick` is told of what can generate (as [`super::can`]) in a
    /// run where every generator can, less what `slots` gave up.
    fn can(slots: &[OnceLock<String>; 4]) -> impl Fn(Generator) -> bool + '_ {
        |g| slots[g.index()].get().is_none()
    }

    /// What `pick` is told in a run where DLSS generates up to 3 and FSR 1,
    /// less what `slots` gave up.
    fn generates(slots: &[OnceLock<String>; 4]) -> impl Fn(Generator) -> Option<u32> + '_ {
        |g| {
            slots[g.index()].get().is_none().then_some(match g {
                Generator::Dlss => 3,
                _ => 1,
            })
        }
    }

    #[test]
    fn a_generator_that_refuses_the_pictures_is_said_to_make_none() {
        for generator in Generator::ALL {
            assert!(makes_none(generator, Some(generator), true), "{}", generator.name());
            // It takes them; it is not in use yet; or none is.
            assert!(!makes_none(generator, Some(generator), false) && !makes_none(generator, None, true));
        }
        assert!(!makes_none(Generator::Fsr, Some(Generator::Dlss), true), "what the one before refused is not its own");
    }

    #[test]
    fn what_a_generator_refuses_is_known_to_the_menu() {
        let made = |width| Made { generator: Generator::Fsr, picture: (width, 1080, 0), render: [1280, 720], flags: 0 };
        for (refused, is) in [(Some(made(1920)), true), (Some(made(2560)), false), (Some(made(1920)), true), (None, false)] {
            assert_eq!((refuses(refused, made(1920)), REFUSES.load(Relaxed)), (is, is));
        }
    }

    #[test]
    fn the_menu_says_who_generates_in_place_of_a_named_dlss() {
        // It cannot here, or it failed in this run: NGX's no to any size is the first.
        let slots = [const { OnceLock::new() }; 4];
        give_up_refused(&slots, 0xBAD0_0001, || None);
        let refused = slots[Generator::Dlss.index()].get().map(String::as_str);
        assert!(refused.is_some());
        let is = [(None, false), (refused, false), (Some("8 generations failed in a row"), false), (None, true), (refused, true)];
        assert_eq!(is.map(|(why, streamline)| failed(why, streamline)), [false, false, true, true, true]);
        let [never, now] = [const { [const { OnceLock::new() }; 4] }; 2];
        now[Generator::Dlss.index()].set("8 generations failed in a row".into()).unwrap();
        let said = [(&never, false), (&slots, false), (&now, false), (&never, true)]
            .map(|(slots, streamline)| instead(1, Generator::Fsr, slots, streamline).unwrap());
        assert!(said[0] == said[1] && said[1] != said[2] && said[2] == said[3], "{said:?}");
        for (slots, said) in [&never, &slots, &now].into_iter().zip(&said) {
            assert!(said.contains("DLSS") && said.contains("FSR") && !said.contains('{'), "{said}");
            for (named, generator) in [(1, Generator::Dlss), (0, Generator::Fsr), (2, Generator::Fsr), (3, Generator::Mvfg)] {
                assert_eq!(instead(named, generator, slots, false), None, "{named}");
            }
        }
    }

    /// With DLSS named FSR would have stood in, so why it cannot is said too.
    #[test]
    fn why_none_generates_names_both_where_either_could() {
        let said = |named, generator| none_offered(named, generator, "gone", || "no runtime".into());
        assert_eq!([0, 1].map(|named| said(named, Generator::Dlss)), ["DLSS: gone; FSR: no runtime"; 2]);
        for (named, generator) in [(2, Generator::Fsr), (3, Generator::Mvfg), (4, Generator::Ditto)] {
            assert_eq!(said(named, generator), format!("{}: gone", generator.name()));
        }
    }

    #[test]
    fn named_mvfg_and_ditto_are_picked_and_never_replaced() {
        let slots = [const { OnceLock::new() }; 4];
        assert_eq!(pick(3, 2, can(&slots), generates(&slots)), (Generator::Mvfg, 1));
        assert_eq!(pick(4, 2, can(&slots), generates(&slots)), (Generator::Ditto, 1));
        // Given up, a named one gives none: no other takes over.
        slots[Generator::Mvfg.index()].set("gone".into()).unwrap();
        slots[Generator::Ditto.index()].set("gone".into()).unwrap();
        assert_eq!(pick(3, 2, can(&slots), generates(&slots)), (Generator::Mvfg, 0));
        assert_eq!(pick(4, 2, can(&slots), generates(&slots)), (Generator::Ditto, 0));
    }

    /// The player's notice advises a generator that can generate, and says nothing of DLSS to who chose another.
    #[test]
    fn the_notice_names_a_generator_that_starts() {
        use super::{Stands, why_of};
        use crate::fg_notice::Why;
        const WELL: Stands =
            Stands { named: 0, count: 5, upscaler: true, intel: false, intel_failed: false, out_of_focus: false, streamline: false };
        let why = |s: Stands, there: &[Generator]| {
            why_of(s, |g| there.contains(&g), |g| there.contains(&g).then_some(1), || Some(Why::NoFiles))
        };
        let named = |named: u32| Stands { named, ..WELL };
        let (fsr, mvfg) = (&[Generator::Fsr, Generator::Mvfg][..], &[Generator::Mvfg][..]);
        // FSR where it can (DittoSR's add-on not there); where FSR is what does not start, never FSR.
        assert_eq!(why(named(4), fsr), Some(Why::NotStarted));
        for n in [0, 1, 2, 4] {
            assert_eq!(why(named(n), mvfg), Some(Why::OnlyMvfg), "{n}");
            assert_eq!(why(named(n), &[]), Some(Why::NoneStarts), "{n}");
        }
        assert_eq!(why(named(3), &[Generator::Fsr]), Some(Why::NotStarted));
        // Streamline's files are DLSS's matter: not said to who chose FSR or MVFG.
        for n in [0, 1] {
            assert_eq!(why(named(n), &Generator::ALL), Some(Why::NoFiles), "{n}");
        }
        for n in [2, 3, 4] {
            assert_eq!(why(named(n), &Generator::ALL), None, "{n}");
        }
        assert_eq!(why(Stands { count: 0, upscaler: false, ..WELL }, &[]), None);
        assert_eq!(why(Stands { out_of_focus: true, streamline: true, ..WELL }, &[]), Some(Why::NoFocus));
        // Intel's: could not be made, waits for the next start, presents, and presents without its inputs.
        let xefg = named(crate::xefg::GENERATOR);
        assert_eq!(why(Stands { intel_failed: true, ..xefg }, fsr), Some(Why::NoXess));
        assert_eq!(why(xefg, fsr), None);
        assert_eq!(why(Stands { intel: true, ..xefg }, fsr), None);
        assert_eq!(why(Stands { intel: true, upscaler: false, ..xefg }, fsr), Some(Why::NeedsUpscaler));
        assert_eq!(why(Stands { intel: true, ..named(2) }, &[]), None, "it presents until the next start");
    }

    /// XeSS frame generation named (Intel's swap chain, `crate::xefg`):
    /// none of the layer's own generates, even where they all could. One
    /// generator at a time.
    #[test]
    fn named_xefg_keeps_every_generator_of_the_layer_off() {
        let slots = [const { OnceLock::new() }; 4];
        let xefg = crate::xefg::GENERATOR;
        for count in 0..=5 {
            assert_eq!(pick(xefg, count, can(&slots), generates(&slots)).1, 0, "{count}");
        }
        assert_eq!(named_generator(Some(xefg)), xefg);
        // Numbers past it are the default, as before.
        assert_eq!(named_generator(Some(xefg + 1)), 0);
        assert_eq!(named_generator(Some(0)), 0);
        assert_eq!(named_generator(None), 0);
        for n in 1..=4 {
            assert_eq!(named_generator(Some(n)), n);
        }
    }

    #[test]
    fn with_none_named_and_neither_dlss_nor_fsr_generating_dlss_gives_none() {
        let slots = [const { OnceLock::new() }; 4];
        slots[Generator::Dlss.index()].set("gone".into()).unwrap();
        slots[Generator::Fsr.index()].set("gone".into()).unwrap();
        // MVFG and DittoSR generate, but are only ever named.
        assert_eq!(pick(0, 2, can(&slots), generates(&slots)), (Generator::Dlss, 0));
        // FSR that can (offered) but generates none is chosen with 0 frames: no generation.
        let fsr_only = |g| g == Generator::Fsr;
        assert_eq!(pick(0, 2, fsr_only, |_| None), (Generator::Fsr, 0));
    }

    /// Each `generates` reads the environment (`crate::mfg`): `pick` asks it
    /// once, of the generator it picked, and chooses by `can` alone.
    #[test]
    fn pick_asks_what_generates_once() {
        let slots = [const { OnceLock::new() }; 4];
        for (named, dlss_gone) in [(0, false), (0, true), (1, false), (2, false), (3, false), (4, false)] {
            if dlss_gone {
                let _ = slots[Generator::Dlss.index()].set("gone".into());
            }
            let asked = Cell::new(0);
            let counted = |g| {
                asked.set(asked.get() + 1);
                generates(&slots)(g)
            };
            pick(named, 1, can(&slots), counted);
            assert_eq!(asked.get(), 1, "named {named}, DLSS given up {dlss_gone}");
        }
    }

    /// `present` notes NGX's refusal and the next present takes it before
    /// any lock of the present (`before_present`): DLSS is given up there,
    /// once, where the refusal is for any size; what to try is asked only then.
    #[test]
    fn a_refusal_is_taken_once_at_the_next_present() {
        let slots = [const { OnceLock::new() }; 4];
        let refusal = AtomicU32::new(0);
        assert!(!take_refusal(&refusal, &slots, || unreachable!("nothing refused")));
        // Refused for one picture: kept per picture, nothing given up.
        refusal.store(0xBAD0_0005, Relaxed);
        assert!(!take_refusal(&refusal, &slots, || unreachable!("not given up")));
        assert_eq!(refusal.load(Relaxed), 0);
        assert!(slots[Generator::Dlss.index()].get().is_none());
        // Refused at any size: given up, and FSR takes over.
        refusal.store(0xBAD0_0001, Relaxed);
        let asked = Cell::new(0);
        assert!(take_refusal(&refusal, &slots, || {
            asked.set(asked.get() + 1);
            Some("advice".into())
        }));
        // Asked at most once: only for the line, which a test without a
        // log subscriber does not write.
        assert!(asked.get() <= 1);
        assert_eq!(refusal.load(Relaxed), 0);
        assert_eq!(pick(0, 1, can(&slots), generates(&slots)), (Generator::Fsr, 1));
        // Refused again: already given up, nothing asked.
        refusal.store(0xBAD0_0001, Relaxed);
        assert!(!take_refusal(&refusal, &slots, || unreachable!("already given up")));
    }

    #[test]
    fn a_refusal_at_any_size_hands_frame_generation_to_fsr_where_none_is_named() {
        let slots = [const { OnceLock::new() }; 4];
        assert_eq!(pick(0, 1, can(&slots), generates(&slots)), (Generator::Dlss, 1));
        assert!(give_up_refused(&slots, 0xBAD0_0001, || None));
        assert!(slots[Generator::Dlss.index()].get().is_some_and(|why| why.contains("FeatureNotSupported")));
        assert_eq!(pick(0, 1, can(&slots), generates(&slots)), (Generator::Fsr, 1));
        // Once is enough: the second refusal gives nothing up anew.
        assert!(!give_up_refused(&slots, 0xBAD0_0001, || None));
    }

    #[test]
    fn a_feature_made_or_refused_for_one_picture_keeps_dlss() {
        let slots = [const { OnceLock::new() }; 4];
        for result in [0x1, 0xBAD0_0004, 0xBAD0_0005, 0xBAD0_000B, 0xBAD0_000C, 0xBAD0_000D] {
            assert!(!give_up_refused(&slots, result, || None), "{}", result_text(result));
        }
        assert_eq!(pick(0, 2, can(&slots), generates(&slots)), (Generator::Dlss, 2));
    }

    #[test]
    fn a_named_dlss_refused_at_any_size_leaves_it_to_fsr() {
        let slots = [const { OnceLock::new() }; 4];
        give_up_refused(&slots, 0xBAD0_0001, || None);
        assert_eq!(pick(1, 1, can(&slots), generates(&slots)), (Generator::Fsr, 1));
        // FSR named still generates.
        assert_eq!(pick(2, 1, can(&slots), generates(&slots)), (Generator::Fsr, 1));
    }

    #[test]
    fn no_count_asked_is_off_whatever_generates() {
        let slots = [const { OnceLock::new() }; 4];
        assert_eq!(pick(0, 0, can(&slots), generates(&slots)).1, 0);
        give_up_refused(&slots, 0xBAD0_0001, || None);
        assert_eq!(pick(0, 0, can(&slots), generates(&slots)), (Generator::Fsr, 0));
        // More than a generator makes is cut to what it makes.
        assert_eq!(pick(0, 5, can(&slots), generates(&slots)), (Generator::Fsr, 1));
    }

    #[test]
    fn under_an_external_unlocker_the_streamline_backend_is_advised() {
        let said = refusal_to_try(true, false, || unreachable!("no file read")).expect("advice");
        assert!(said.contains("LEONIDA_FG_BACKEND=streamline"), "{said}");
        // The unlocker is loaded whether or not Streamline's files are
        // there: the advice names them, and where they go.
        for file in std::iter::once(crate::slfg::INTERPOSER).chain(crate::slfg::PLUGINS) {
            assert!(said.contains(file), "{file}: {said}");
        }
        assert!(said.contains("LEONIDA_STREAMLINE_DIR"), "{said}");
        let said = refusal_to_try(false, false, || "version".to_owned()).expect("advice");
        assert!(said.starts_with("another version of nvngx_dlssg.dll"), "{said}");
    }

    #[test]
    fn fsr_takes_over_only_where_no_other_is_named_and_dlss_was_given_up() {
        assert!(takes_over_from_dlss(0, Generator::Fsr, true));
        assert!(takes_over_from_dlss(1, Generator::Fsr, true));
        // DLSS still there, or FSR named, or DLSS named: no take-over.
        assert!(!takes_over_from_dlss(0, Generator::Fsr, false));
        assert!(!takes_over_from_dlss(2, Generator::Fsr, true));
        assert!(!takes_over_from_dlss(1, Generator::Dlss, true));
        assert!(!takes_over_from_dlss(0, Generator::Dlss, true));
        // What the lines say is what [`choose`] does.
        for named in 0..=5 {
            let fsr_instead = named != 2 && choose(named, |generator| generator != Generator::Dlss) == Generator::Fsr;
            assert_eq!(others_stand_in(named), fsr_instead, "{named}");
        }
    }

    #[test]
    fn dlss_is_given_up_only_where_ngx_refuses_the_feature_at_any_size() {
        assert!(refused_at_any_size(0xBAD0_0001));
        assert!(result_text(0xBAD0_0001).contains("(FeatureNotSupported: "));
        // A success; no feature of a handle; a library or driver to change;
        // refusals of a picture's size, format or memory.
        for result in [
            0x1, 0xBAD0_0000, 0xBAD0_0004, 0xBAD0_0005, 0xBAD0_000B, 0xBAD0_000C, 0xBAD0_000D, 0xBAD0_000E,
        ] {
            assert!(!refused_at_any_size(result), "{}", result_text(result));
        }
    }

    #[test]
    fn a_refusal_at_any_size_says_fsr_may_take_over_only_where_no_other_is_named() {
        let why = "NGX would not make the feature (0xbad00001 (FeatureNotSupported: a reason))";
        let auto = give_up_line(Generator::Dlss, why, false, None);
        assert!(auto.starts_with("DLSS frame generation is off for the rest of the run: NGX would not make"));
        assert!(auto.ends_with("the other generator takes over where it can"), "{auto}");
        let named = give_up_line(Generator::Mvfg, why, true, None);
        assert!(named.ends_with("the title's frames are presented as they are"), "{named}");
    }

    #[test]
    fn a_generator_is_given_up_at_the_eighth_failure_in_a_row() {
        assert_eq!(FAILURES_TO_GIVE_UP, 8);
        assert!((0..8).all(|failures| !gives_up(failures)));
        assert!(gives_up(8) && gives_up(9));
    }

    #[test]
    fn the_reason_names_the_count_and_the_last_failure() {
        let why =
            failures_in_a_row("an evaluation returned 0xbad00005 (InvalidParameter: a parameter)");
        assert_eq!(
            why,
            "8 generations failed in a row, the last: an evaluation returned 0xbad00005 (InvalidParameter: a parameter)"
        );
    }

    #[test]
    fn what_to_try_is_said_for_dlss_with_the_models_version_and_the_other_generators() {
        let said = to_try(Generator::Dlss, true, || {
            "the nvngx_dlssg.dll loaded is version 310.2.1.0".to_owned()
        })
        .expect("advice");
        assert!(
            said.starts_with(
                "another version of nvngx_dlssg.dll in the model folder LEONIDA_DLSS_PATH (the nvngx_dlssg.dll loaded \
                 is version 310.2.1.0), or another generator"
            ),
            "{said}"
        );
        assert!(
            said.contains("with none or DLSS named, FSR takes over where it can"),
            "{said}"
        );
        assert!(
            said.contains("LEONIDA_FRAME_GENERATOR=fsr, mvfg or ditto"),
            "{said}"
        );
    }

    #[test]
    fn without_a_model_folder_what_to_try_names_the_programs_own() {
        let said = to_try(Generator::Dlss, false, || {
            "its version is not known".to_owned()
        })
        .expect("advice");
        assert!(
            said.starts_with(
                "another version of nvngx_dlssg.dll in leonida.exe's folder, as LEONIDA_DLSS_PATH names no model folder (its \
                 version is not known), or another generator"
            ),
            "{said}"
        );
    }

    #[test]
    fn nothing_to_try_is_said_for_the_other_generators_and_no_file_is_read() {
        for generator in [Generator::Fsr, Generator::Mvfg, Generator::Ditto] {
            assert_eq!(
                to_try(generator, true, || panic!("the version was asked for")),
                None,
                "{generator:?}"
            );
        }
    }

    #[test]
    fn the_line_says_the_generator_why_and_what_follows() {
        assert_eq!(
            give_up_line(Generator::Fsr, "no fence", false, None),
            "FSR frame generation is off for the rest of the run: no fence; the other generator takes over where it can"
        );
        assert_eq!(
            give_up_line(Generator::Fsr, "no fence", true, None),
            "FSR frame generation is off for the rest of the run: no fence; the title's frames are presented as they are"
        );
    }

    #[test]
    fn what_to_try_is_on_a_second_indented_line() {
        let line = give_up_line(
            Generator::Dlss,
            "8 failed, the last: 0xbad00005",
            true,
            Some("another model"),
        );
        let lines: Vec<&str> = line.lines().collect();
        assert_eq!(lines.len(), 2, "{line}");
        assert!(
            lines[0].contains("0xbad00005") && lines[0].ends_with("presented as they are"),
            "{line}"
        );
        assert_eq!(lines[1], "  to try: another model");
    }
}

/// Inputs gathered so far are let go: no present takes them.
fn forget_inputs() {
    {
        let mut pending = held(&PENDING);
        pending.clear();
        PENDING_ANY.store(false, Relaxed);
    }
    *held(&SUBMITTED) = None;
    held(&COPIES).clear();
}

/// Our copies made so far are let go of; whoever holds a pair has it still, and the next dispatch makes one again.
pub(crate) fn let_copies_go() {
    held(&COPIES).clear();
}

/// Takes up `wanted`, the generator and count asked for, at this present
/// of the title's where they are not the ones in use (the module's comment
/// says what each change does); the count in use after.
fn switch(
    presenting: &mut Option<Presenting>,
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    window: ([u32; 2], DXGI_FORMAT),
    (generator, wanted): (Generator, u32),
) -> u32 {
    // (Paused: the count in use is the one held.)
    let current = match PAUSED_EACH.load(Relaxed) {
        0 => generated_each(),
        held => held,
    };
    if wanted == current && (wanted == 0 || running() == Some(generator)) {
        return current;
    }
    PAUSED_EACH.store(0, Relaxed);
    if wanted == 0 {
        if let Some(mut p) = presenting.take() {
            // The last frame's own picture before the caller presents this
            // one; then nothing of ours runs when all of it is released.
            p.catch_up(host);
            p.wait();
            p.land();
        }
        forget_inputs();
        GENERATED_EACH.store(0, Relaxed);
        RUNNING.store(0, Relaxed);
        tracing::info!("frame generation: off; the title's frames are presented as they are");
        return 0;
    }
    match presenting {
        Some(p) => {
            p.anew = true;
            p.earlier = None;
            p.failures = 0;
        }
        None => {
            // Of frames before it was on, and maybe of one long before.
            forget_inputs();
            let Some(made) = Presenting::new(host, swap_chain, window) else {
                give_up(generator, format_args!("no fence"), || None);
                return 0;
            };
            *presenting = Some(made);
            start_pacer();
        }
    }
    GENERATED_EACH.store(wanted, Relaxed);
    RUNNING.store(generator.index() as u32 + 1, Relaxed);
    let dlss_gave_up = GAVE_UP[Generator::Dlss.index()].get();
    if takes_over_from_dlss(ASKED_GENERATOR.load(Relaxed), generator, dlss_gave_up.is_some()) {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                "frame generation: FSR takes over from DLSS, given up for the run ({}); \
                 with another than DLSS named (LEONIDA_FRAME_GENERATOR, the layer's menu) none takes over",
                dlss_gave_up.map_or("", String::as_str)
            );
        }
    }
    tracing::info!(
        generated_each = wanted,
        "{} frame generation: on, {wanted} generated to each frame of the title ({}x)",
        generator.name(),
        wanted + 1
    );
    if generator == Generator::Dlss && wanted >= 2 && crate::mfg::arch() == crate::mfg::Arch::Ada {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                gate_patched = crate::mfg::gate_patched(),
                "DLSS frame generation: {}x on an RTX 40 through leonida's own presents: of two runs on an RTX 4060, \
                 PresentMon showed almost none of these presents displayed in one (Composed: Flip) and all of them in \
                 the other; the frame-rate lines say how many were presented. To compare: \
                 LEONIDA_FG_BACKEND=streamline (Streamline paces them itself), LEONIDA_SWAP_BUFFERS=3",
                wanted + 1
            );
        }
    }
    wanted
}

/// The title's frames in a row without inputs after which generation
/// pauses ([`idle`]).
const IDLE_FRAMES: u32 = 3;

/// `LEONIDA_FG_PAUSE_IDLE` (on unless `0`, read once): generation pauses
/// while the title's frames come without inputs ([`idle`]).
fn pause_idle() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_FG_PAUSE_IDLE");
        if !on {
            tracing::info!("frame generation: no pause while the title's frames come without inputs (LEONIDA_FG_PAUSE_IDLE=0)");
        }
        on
    })
}

/// A frame of the title's, with inputs or not (`has_inputs`), to a pause:
/// the frames in a row without inputs after it, and whether generation is
/// paused after it. It pauses at the `most`th frame in a row without inputs
/// and takes up again at the first frame with them.
fn idle_step(paused: bool, frames: u32, has_inputs: bool, most: u32) -> (u32, bool) {
    if has_inputs {
        return (0, false);
    }
    let frames = frames.saturating_add(1);
    (frames, paused || frames >= most)
}

/// Generation pauses while the title's frames come without inputs (its
/// map and pause screens draw no upscaled frame): the count generated is 0
/// for whoever reads it (the frame limits of the low-latency modes, the
/// overlay), the presenting side, its feature and its pictures are kept,
/// and the first frame with inputs takes up the count `each` again with
/// its history started anew. Under the lock of [`PRESENTING`], at a present
/// with inputs or without them (`has_inputs`).
fn idle(p: &mut Presenting, each: u32, has_inputs: bool) {
    if !pause_idle() {
        return;
    }
    let was = PAUSED_EACH.load(Relaxed) != 0;
    let (frames, paused) = idle_step(was, p.idle_frames, has_inputs, IDLE_FRAMES);
    p.idle_frames = frames;
    if paused == was {
        return;
    }
    if paused {
        PAUSED_EACH.store(each, Relaxed);
        GENERATED_EACH.store(0, Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                "frame generation: paused while the title's frames come without inputs (a map or pause screen); \
                 taken up at the next frame with inputs (said once; LEONIDA_FG_PAUSE_IDLE=0 keeps it on)"
            );
        }
    } else {
        PAUSED_EACH.store(0, Relaxed);
        GENERATED_EACH.store(each, Relaxed);
        p.anew = true;
        p.earlier = None;
    }
}

/// The title's frames with inputs FSR's frame generation is held back for on an AMD card ([`fsr_held`]).
const FSR_HOLD_RADEON: u32 = 120;

/// The title's frames in a row without inputs and out of play ([`crate::pipeline::in_play`]) after which the next ones
/// with inputs are held back again: a loading screen. Its map and pause screens come without inputs too, in play.
const FSR_HOLD_GAP: u32 = 30;

/// `LEONIDA_FSR_FG_HOLD_FRAMES`: that many frames on any card (`0`: none); unset, or no number,
/// [`FSR_HOLD_RADEON`] on an AMD card on Windows (`radeon`) and none on any other.
fn fsr_hold_frames(asked: Option<&str>, radeon: bool) -> u32 {
    asked.and_then(|v| v.trim().parse().ok()).unwrap_or(if radeon { FSR_HOLD_RADEON } else { 0 })
}

/// Where [`fsr_held`] stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FsrHold {
    /// The title's frames without inputs and out of play since the last one with inputs.
    loading: u32,
    /// The frames with inputs still to hold back.
    left: u32,
}

impl FsrHold {
    /// At the start: the first `frames` with inputs are held back.
    const fn new(frames: u32) -> FsrHold {
        FsrHold { loading: 0, left: frames }
    }

    /// A frame of the title's, with inputs or not, in play or not: whether it is held back. After more than
    /// [`FSR_HOLD_GAP`] of a loading screen's the next `frames` with inputs are again.
    fn step(&mut self, has_inputs: bool, in_play: bool, frames: u32) -> bool {
        if !has_inputs {
            self.loading = self.loading.saturating_add(u32::from(!in_play));
            if self.loading > FSR_HOLD_GAP {
                self.left = frames;
            }
            return false;
        }
        self.loading = 0;
        let held = self.left > 0;
        self.left = self.left.saturating_sub(1);
        held
    }
}

/// Whether FSR's frame generation leaves this frame of the title's alone: neither a context made nor a frame
/// generated, the frame presented as it is, in the first frames with inputs after the start and after a loading
/// screen ([`fsr_hold_frames`]). On RX 6000 and RX 9000 cards another port saw the card stop about 40 ms after the
/// world's first frame with it on, while the world's textures and structures are still made; about two seconds later
/// it runs as ever. Every picture of the title's is shown meanwhile. Not for the other generators.
// Adapted: see docs/credits.md.
fn fsr_held(generator: Generator, has_inputs: bool) -> bool {
    if generator != Generator::Fsr {
        return false;
    }
    static FRAMES: OnceLock<u32> = OnceLock::new();
    let frames = *FRAMES.get_or_init(|| {
        let asked = std::env::var("LEONIDA_FSR_FG_HOLD_FRAMES").ok();
        let frames = fsr_hold_frames(asked.as_deref(), crate::radeon::on_windows().is_some());
        if frames > 0 {
            tracing::info!(
                frames,
                "FSR frame generation: held back for the first frames of the world and after each loading screen \
                 (LEONIDA_FSR_FG_HOLD_FRAMES=0: not)"
            );
        }
        frames
    });
    if frames == 0 {
        return false;
    }
    static HOLD: Mutex<Option<FsrHold>> = Mutex::new(None);
    held(&HOLD).get_or_insert(FsrHold::new(frames)).step(has_inputs, has_inputs || crate::pipeline::in_play(), frames)
}

/// NGX's `PlatformError`.
const PLATFORM_ERROR: u32 = 0xBAD0_0002;

/// `LEONIDA_FG_PLATFORM_RETRY` (on unless `0`, read once): one evaluation
/// failed with `PlatformError` makes the feature anew ([`remakes_after`]).
fn platform_retry() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_FG_PLATFORM_RETRY"))
}

/// Whether a failed generation is answered by making the feature anew at
/// the next frame, with its history reset, instead of being counted towards
/// giving up: its evaluation failed with `PlatformError` (`platform_error`),
/// the switch is `on`, and it was not made anew for that already since the
/// last evaluation that succeeded (`remade`). A second one in a row counts.
fn remakes_after(platform_error: bool, remade: bool, on: bool) -> bool {
    on && platform_error && !remade
}

/// What sets the player's car apart (`crate::fgcar`) is given of a frame whose `picture`, of `format` and readable by
/// shaders, is all of its texture.
fn car_inputs<'a>(inputs: &'a Inputs, picture: &'a ID3D12Resource, format: DXGI_FORMAT, reset: bool) -> crate::fgcar::Inputs<'a> {
    crate::fgcar::Inputs {
        depth: &inputs.copies.depth,
        vectors: &inputs.copies.vectors,
        picture,
        format,
        part: crate::fgcar::WHOLE,
        render: inputs.render,
        vectors_size: inputs.vectors_size,
        vectors_scale: inputs.vectors_scale,
        depth_inverted: inputs.depth_inverted,
        fov: inputs.fov,
        reset,
    }
}

/// The title presents `shown` (a title texture's host copy of `size`)
/// with the planes `over` it, in a window of `window`; `format` is the
/// swap chain's, which fits `shown`. True: its picture is shown by us,
/// after the frames generated before it. False: the caller presents it as
/// it always did (`plain`: it has to, the frame is read back at once), and
/// nothing of ours waits to be shown.
pub(crate) fn present(
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    shown: &crate::resource::HostTexture,
    over: &[Over],
    size: [u32; 2],
    window: [u32; 2],
    format: DXGI_FORMAT,
    plain: bool,
) -> bool {
    // The frame's colour without the interface: this present's texture joins the
    // ring of textures the title presents, and the first copy submitted for it
    // since its last present, if any, is it (`crate::hudless`). Consumed
    // here whether or not this frame is generated: a copy of an earlier
    // frame's composite is never taken for a later one's.
    let hudless = crate::hudless::presented(&shown.texture);
    // (Streamline's again: what one of ours still has goes first.)
    let target = if left_to_streamline() { (Generator::Dlss, 0) } else { wanted() };
    if target.1 == 0 && !armed() {
        // Off, and nothing of ours is left.
        return false;
    }
    let mut presenting = held(&PRESENTING);
    let _zone = leonida_tracy::zone!("frame generation: present");
    let each = switch(&mut presenting, host, swap_chain, (window, format), target);
    if each == 0 {
        return false;
    }
    let generator = target.0;
    // Leonida's own frame generation takes no distortion field: Frame Warp
    // pauses under it (it runs under DLSS's through Streamline only).
    crate::framewarp::note(crate::framewarp::State::BlockedByFg);
    let Some(p) = presenting.as_mut() else { return false };
    if p.swap_chain != *swap_chain {
        p.swap_chain = swap_chain.clone();
    }
    if p.show.is_some() != crate::show_queue::presents() {
        // Another swap chain, on the other queue: what waited was for the one before.
        p.drop_waiting();
        p.wait();
        p.show = if crate::show_queue::presents() { ShowSide::new(host) } else { None };
        p.pictures = None;
        if crate::show_queue::presents() && p.show.is_none() {
            return false;
        }
    }
    // (A frame that steps aside below records no list of ours.)
    p.land();
    // What still waits is shown in the window as it was when it was made.
    // (On the presents' own queue it is shown at its time, beside this
    // frame: the card has often not made it yet.)
    if p.show.is_none() {
        p.catch_up(host);
    }
    p.window = (window, format);
    TITLE_FRAMES.fetch_add(1, Relaxed);
    RUN_TITLE.fetch_add(1, Relaxed);
    let now = Instant::now();
    if crate::slfg::history_gap_passed(p.last, now, crate::slfg::history_gap()) {
        // A long gap since the last present: its history is not used.
        p.anew = true;
        p.earlier = None;
    }
    if let Some(last) = p.last.replace(now) {
        p.step = now.duration_since(last);
        // Half the last step and half the one before: one long frame does
        // not double the next frame's steps.
        let step = clamp_step(p.step);
        p.interval = (p.interval + step) / 2;
    }
    let inputs = held(&SUBMITTED).take();
    // Why this frame is presented as it is, if it is.
    let aside = |p: &mut Presenting, counter: &AtomicU64| {
        counter.fetch_add(1, Relaxed);
        p.anew = true;
        p.earlier = None;
        // (The caller presents it: behind what waits.)
        p.catch_up(host);
        false
    };
    if plain {
        return aside(p, &STEPPED_ASIDE);
    }
    let Some(inputs) = inputs else {
        idle(p, each, false);
        fsr_held(generator, false);
        return aside(p, &NO_INPUTS);
    };
    idle(p, each, true);
    if fsr_held(generator, true) {
        return aside(p, &STEPPED_ASIDE);
    }
    let Some(view) = inputs.camera.as_ref().and_then(|camera| View::of(camera, &inputs)) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                camera = ?inputs.camera,
                planes = ?inputs.planes,
                fov = inputs.fov,
                "frame generation: the title's viewport record is not the camera of its upscaler dispatch (no \
                 record, axes not of length one and at right angles, or other planes or field of view); such frames \
                 are presented as they are (said once; counted)"
            );
        }
        return aside(p, &NO_CAMERA);
    };
    {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::debug!(
                camera = ?inputs.camera,
                render = format_args!("{}x{}", inputs.render[0], inputs.render[1]),
                motion_vectors = format_args!("{}x{} scale {} {}", inputs.vectors_size[0], inputs.vectors_size[1], inputs.vectors_scale[0], inputs.vectors_scale[1]),
                jitter = format_args!("{} {}", inputs.jitter[0], inputs.jitter[1]),
                depth_inverted = inputs.depth_inverted,
                picture = format_args!("{}x{} format {}", size[0], size[1], format.0),
                window = format_args!("{}x{}", window[0], window[1]),
                planes_over = over.len(),
                "frame generation: the first frame with inputs"
            );
        }
    }
    let failed = &FAILED[generator.index()];
    let picture = (size[0], size[1], format.0);
    let wanted = Made {
        generator,
        picture,
        // (MVFG goes by the texels of the motion vectors, which may be at the output's size.)
        render: if generator == Generator::Mvfg { inputs.vectors_size } else { inputs.render },
        flags: match generator {
            Generator::Dlss | Generator::Mvfg => 0,
            Generator::Fsr | Generator::Ditto => {
                crate::fsrfg::flags(inputs.depth_inverted, inputs.vectors_jittered, inputs.vectors_at_output, format)
            }
        },
    };
    if refuses(p.refused, wanted) {
        return aside(p, failed);
    }
    // (Known once its context is made: from the second frame on, and then the pictures are made once more.)
    let kept_plain =
        p.feature.as_ref().is_some_and(|f| f.made_for == wanted && matches!(&f.of, Of::Fsr(context) if context.sets_car_apart()));
    let Some(pictures) = p.pictures_for(size, format, each as usize, over, kept_plain) else {
        if p.show.as_mut().is_some_and(|side| std::mem::take(&mut side.full)) {
            // Every set waits or is read: this frame is presented as it is.
            return aside(p, &STEPPED_ASIDE);
        }
        give_up(
            generator,
            format_args!("no textures for the generated frames"),
            || None,
        );
        return aside(p, failed);
    };
    let reset = p.anew || inputs.reset || p.earlier.is_none();
    // On a reset (a camera cut the title flagged) both clip-to-clip
    // transforms are of this frame's camera, not of a view a frame before the
    // cut left behind. The idea is from skuza-oss/vodka (`View::set_history`),
    // GPL-3.0-or-later.
    let earlier = if reset { view } else { p.earlier.unwrap_or(view) };
    let mut feature = p.feature.clone().filter(|f| f.made_for == wanted);
    let mut made = None;
    // Why the generation failed, if it did; and whether NGX said `PlatformError`.
    let mut failure: Option<String> = None;
    let mut platform_error = false;
    // The place the views of FSR's corrected inputs are in, until the list has run.
    let mut car_views = None;
    let swap_chain = p.swap_chain.as_raw();
    let frame_ms = p.step.as_secs_f32() * 1000.0;
    // (Taken out while the list is recorded, which borrows `p`.)
    let mut dlss_car = std::mem::take(&mut p.car);
    if generator != Generator::Dlss || !crate::fgcar::for_dlss() {
        dlss_car.clear();
    }
    let mut dlss_lent = None;
    // The colour without the interface is only wanted where the interface is no
    // plane of the present ([`crate::hudless`]).
    let hudless = if over.is_empty() { hudless } else { None };
    // (The compute queue may still be writing the picture: the list goes behind that.)
    let read = std::iter::once(std::ptr::from_ref(shown) as usize)
        .chain(over.iter().map(|plane| std::ptr::from_ref(plane.0) as usize))
        .collect();
    let ran = p.run_over(host, CARD_KEPT, Some(read), |list, zones| {
        if feature.is_none() {
            made = Some(make_feature(list, wanted).map(Arc::new));
            feature = made.clone().flatten();
        }
        // SAFETY: an open list of ours; the title's textures, read where
        // the layouts they have hold a copy's read or bracketed to where
        // one does (`crate::barriers::bracket`); our pictures and copies in
        // their states of rest, which they are left in.
        unsafe {
            let (mut read, mut unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_SOURCE);
            for plane in over {
                let (there, from) = crate::barriers::bracket(plane.0, crate::barriers::ACCESS_COPY_SOURCE);
                read.extend(there);
                unread.extend(from);
            }
            crate::barriers::record_textures(list, &read);
            list.ResourceBarrier(&[transition(&pictures.kept, PICTURE_REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyResource(&pictures.kept, &shown.texture);
            for ((ours, _), plane) in pictures.over.iter().zip(over) {
                list.ResourceBarrier(&[transition(ours, OVER_REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
                list.CopyResource(ours, &plane.0.texture);
                list.ResourceBarrier(&[transition(ours, D3D12_RESOURCE_STATE_COPY_DEST, OVER_REST)]);
            }
            crate::barriers::record_textures(list, &unread);
            list.ResourceBarrier(&[transition(
                &pictures.kept,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            if let Some(feature) = &feature {
                let to_write: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, PICTURE_REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS))
                    .collect();
                list.ResourceBarrier(&to_write);
                // The colour without the interface, read by the evaluation
                // (ours, a copy's destination at rest).
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    )]);
                }
                // For DLSS where it is asked for: the depth and motion vectors with the player's car set apart.
                let dlss_given = (matches!(feature.of, Of::Ngx(_)) && crate::fgcar::for_dlss()).then(|| {
                    zones.mark(list, crate::fgcar::CARD_DLSS);
                    dlss_car.record(&host.device, list, &car_inputs(&inputs, &pictures.kept, format, reset))
                });
                let dlss_given = dlss_given.flatten().map(|(given, lent)| {
                    dlss_lent = Some(lent);
                    given
                });
                zones.mark(list, feature.made_for.generator.card_name());
                match &feature.of {
                    Of::Ngx(ngx) => {
                        let [depth, vectors] = dlss_given
                            .as_ref()
                            .map_or([&inputs.copies.depth, &inputs.copies.vectors], |[d, v]| [d, v]);
                        let evaluation = Evaluation {
                            feature: ngx,
                            pictures: &pictures,
                            inputs: &inputs,
                            depth,
                            vectors,
                            view: &view,
                            clip_to_earlier: single(&view.clip_to_clip_of(&earlier)),
                            earlier_to_clip: single(&earlier.clip_to_clip_of(&view)),
                            reset,
                            count: each,
                            hudless: hudless.as_ref(),
                        };
                        for index in 1..=each {
                            let result = evaluate(list, &evaluation, index);
                            if !succeeded(result) {
                                RUN_EVALS_FAILED.fetch_add(1, Relaxed);
                                failure = Some(evaluation_failure(result));
                                platform_error = result == PLATFORM_ERROR;
                                break;
                            }
                            RUN_EVALS.fetch_add(1, Relaxed);
                        }
                        // NGX may load the model only at its first evaluation.
                        if !EVALUATED.swap(true, Relaxed) {
                            LOOK_FOR_DLSSG.store(true, Relaxed);
                        }
                    }
                    Of::Fsr(context) => {
                        // DittoSR's generation ignores the picture without the
                        // interface its configuration names, and moves all it is
                        // given: it is given that picture, and the interface is
                        // put back over its frame, unmoved ([`crate::mvfg::interface`]).
                        let bare = hudless.as_ref().filter(|h| {
                            context.library() == crate::ffx::Library::Ditto && crate::mvfg::interface_ready() && {
                                let (a, b) = (h.GetDesc(), pictures.kept.GetDesc());
                                (a.Width, a.Height, a.Format) == (b.Width, b.Height, b.Format)
                            }
                        });
                        // For FSR 3.1: the depth and motion vectors with the player's car set apart.
                        let car = context.sets_car_apart().then(|| {
                            zones.mark(list, crate::fgcar::CARD);
                            let given = context.car_apart(list, &car_inputs(&inputs, &pictures.kept, format, reset));
                            zones.mark(list, feature.made_for.generator.card_name());
                            given
                        });
                        let car = car.flatten().map(|given| {
                            car_views = Some(given.table);
                            [given.depth, given.vectors]
                        });
                        let [depth, vectors] = car.as_ref().map_or([&inputs.copies.depth, &inputs.copies.vectors], |[d, v]| [d, v]);
                        let [right, up, forward, position] = view.axes();
                        let frame = crate::fsrfg::Frame {
                            swap_chain,
                            depth,
                            vectors,
                            picture: bare.unwrap_or(&pictures.kept),
                            output: &pictures.generated[0],
                            size,
                            format,
                            render: inputs.render,
                            jitter: inputs.jitter,
                            vectors_scale: inputs.vectors_scale,
                            planes: inputs.planes,
                            fov: inputs.fov,
                            frame_ms,
                            reset,
                            position,
                            up,
                            right,
                            forward,
                            hudless: hudless.as_ref(),
                        };
                        failure = context.generate(list, &frame).err();
                        if let (None, Some(bare)) = (&failure, bare) {
                            let generated = &pictures.generated[..1];
                            if let Err(why) = crate::mvfg::interface(list, &pictures.kept, bare, generated, size, format) {
                                static SAID: AtomicBool = AtomicBool::new(false);
                                if !SAID.swap(true, Relaxed) {
                                    tracing::warn!("DittoSR frame generation: the interface not put back ({why})");
                                }
                            }
                        }
                    }
                    Of::Mvfg(context) => {
                        let frame = crate::mvfg::Frame {
                            depth: &inputs.copies.depth,
                            vectors: &inputs.copies.vectors,
                            picture: &pictures.kept,
                            outputs: &pictures.generated,
                            size,
                            format,
                            render: inputs.vectors_size,
                            depth_size: inputs.render,
                            vectors_scale: inputs.vectors_scale,
                            planes: inputs.planes,
                            depth_inverted: inputs.depth_inverted,
                            reset,
                            matches: false,
                        };
                        failure = context.generate(list, &frame).err();
                    }
                }
                let to_show: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, PICTURE_REST))
                    .collect();
                list.ResourceBarrier(&to_show);
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )]);
                }
            }
            list.ResourceBarrier(&[transition(&pictures.kept, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, PICTURE_REST)]);
        }
    });
    p.car = dlss_car;
    // What the list names, until it has run.
    p.retire(Box::new((pictures.clone(), inputs.copies.clone(), feature.clone(), hudless.clone(), car_views, dlss_lent)));
    match made {
        Some(Some(new)) => {
            if let Some(old) = p.feature.replace(new) {
                p.retire(Box::new(old));
            }
        }
        // A refusal at any size gives DLSS up at the next present, before
        // its locks ([`before_present`]).
        Some(None) => p.refused = Some(wanted),
        None => {}
    }
    if !ran {
        // Nothing of ours ran: the caller's copy shows the frame.
        give_up(
            generator,
            format_args!("a list of ours did not run"),
            || None,
        );
        return aside(p, failed);
    }
    if feature.is_none() || failure.is_some() {
        failed.fetch_add(1, Relaxed);
        if let Some(why) = &failure
            && remakes_after(platform_error, p.platform_remade, platform_retry())
        {
            // The feature is made anew at the next frame, its history reset
            // (`p.anew`); this failure is not counted towards giving up.
            p.platform_remade = true;
            if let Some(old) = p.feature.take() {
                p.retire(Box::new(old));
            }
            p.refused = None;
            PLATFORM_REMADE.fetch_add(1, Relaxed);
            tracing::warn!(
                "{} frame generation: {why}; the feature is made anew at the next frame (LEONIDA_FG_PLATFORM_RETRY=0 \
                 counts it as a failure)",
                generator.name()
            );
        } else if let Some(why) = failure {
            static SAID: [AtomicBool; 4] = [const { AtomicBool::new(false) }; 4];
            if !SAID[generator.index()].swap(true, Relaxed) {
                tracing::error!(
                    "{} frame generation: {why}; the frame is presented as it is (said once; counted)",
                    generator.name()
                );
            }
            p.failures += 1;
            if gives_up(p.failures) {
                give_up(
                    generator,
                    format_args!("{}", failures_in_a_row(&why)),
                    || {
                        to_try(
                            generator,
                            crate::dlss::model_folder().is_some(),
                            dlssg_version,
                        )
                    },
                );
            }
        }
        // The title's picture is in ours: shown from there, once.
        p.anew = true;
        p.earlier = None;
        if p.show.is_some() {
            p.to_show(VecDeque::from([Shown::Kept]));
            drop(presenting);
            crate::fgclock::wake(&WAITING);
            return true;
        }
        p.show(host, Shown::Kept);
        return true;
    }
    p.failures = 0;
    p.platform_remade = false;
    p.anew = false;
    p.earlier = Some(view);
    RESETS.fetch_add(u64::from(reset), Relaxed);
    // The generator was told to start over and may have left the generated
    // pictures as they were: an older frame's. The title's own, once.
    if left_generated(reset, reset_shows_kept()) {
        if p.show.is_some() {
            p.to_show(VecDeque::from([Shown::Kept]));
            drop(presenting);
            crate::fgclock::wake(&WAITING);
            return true;
        }
        p.show(host, Shown::Kept);
        return true;
    }
    GENERATED[generator.index()].fetch_add(u64::from(each), Relaxed);
    crate::host::frames_generated();
    if p.show.is_some() {
        // Each at its step behind the last one shown ([`Presenting::show_next`]).
        p.to_show((0..each as usize).map(Shown::Generated).chain([Shown::Kept]).collect());
        drop(presenting);
        crate::fgclock::wake(&WAITING);
        return true;
    }
    // The first generated frame now; the others and the title's own at
    // even steps of its frame time.
    p.show(host, Shown::Generated(0));
    // The steps start when the card has made that picture (`pacer`).
    p.anchor = pace_from_made().then_some((p.sent, now));
    let step = p.interval / (each + 1);
    for k in 1..each {
        p.waiting.push_back((now + step * k, Shown::Generated(k as usize)));
    }
    p.waiting.push_back((now + step * each, Shown::Kept));
    drop(presenting);
    crate::fgclock::wake(&WAITING);
    true
}

/// The swap chain's buffers are about to be made again: nothing of ours
/// waits to be shown, and no list of ours that names a buffer still runs.
pub(crate) fn before_resize() {
    let mut presenting = held(&PRESENTING);
    let Some(p) = presenting.as_mut() else { return };
    p.drop_waiting();
    p.wait();
}

/// The swap chain is about to be let go for another on the same window
/// (`crate::show_queue::at_boundary`): nothing of ours holds it, where
/// [`before_resize`] keeps the presenting side and its swap chain. What
/// generates is taken up again at the next present, on the swap chain it is
/// given then.
pub(crate) fn swap_chain_goes() {
    let mut presenting = held(&PRESENTING);
    let Some(mut p) = presenting.take() else { return };
    p.drop_waiting();
    p.wait();
    p.land();
    drop(p);
    forget_inputs();
    GENERATED_EACH.store(0, Relaxed);
    PAUSED_EACH.store(0, Relaxed);
    RUNNING.store(0, Relaxed);
}

/// `LEONIDA_FG_RESET_KEPT` (on unless `0` or an off word): a frame whose
/// history starts anew shows the title's own picture, not the generated ones.
fn reset_shows_kept() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_FG_RESET_KEPT"))
}

/// Whether a frame's generated pictures are left out: its history starts
/// anew (`reset`: a camera cut, a frame that skipped generation, a hitch, the
/// title's own reset) and [`reset_shows_kept`]. Nothing lies between two
/// pictures a cut parts, and the generator may write nothing at all.
/// Adapted from a GPL-3.0-or-later port (README).
fn left_generated(reset: bool, on: bool) -> bool {
    reset && on
}

/// Whether the steps between shown pictures start when the card has made
/// the first generated one (`LEONIDA_FG_PACE_MADE`, on unless `0`) or at the
/// title's present, as before.
fn pace_from_made() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_FG_PACE_MADE").map_or(true, |v| v.trim() != "0"))
}

/// Clamps a measured title frame step before smoothing into `Presenting::interval`.
fn clamp_step(step: Duration) -> Duration {
    step.clamp(Duration::from_millis(4), Duration::from_millis(160))
}

/// Maximum fence-wait / schedule-shift budget for `pacer()`'s anchor.
///
/// `present()` queues `Shown::Kept` at `interval * each / (each + 1)` after the
/// title's present, and `pacer()` adds the anchor shift to every waiting entry.
/// Capping the shift at `interval / (each + 1)` minus a small margin keeps
/// `Kept` strictly ahead of the next title present at 2x, 3x, and 4x.
fn anchor_wait_cap(interval: Duration, each: u32) -> Duration {
    let slot = interval / (each.max(1) + 1);
    let margin = Duration::from_millis(1).min(slot / 4);
    slot.saturating_sub(margin)
}

/// Starts [`pacer`], once.
pub(crate) fn start_pacer() {
    static PACER: Once = Once::new();
    PACER.call_once(|| {
        let work = crate::ending::waited_for(pacer);
        let _ = std::thread::Builder::new().name("leonida-frame-pacer".into()).spawn(work);
    });
}

/// The calling thread, [`pacer`]'s, goes before the title's threads: above normal.
///
/// It sleeps on a timer ([`crate::fgclock`]). Windows lifts a thread it wakes by an
/// event for a moment, as the title's threads wake one another
/// (`LEONIDA_PRIORITY_BOOST`), and one it wakes by a timer not at all: at normal it
/// came after them where the processor is busy, and each picture late. It has little
/// to do: for each picture, half a millisecond at most of waiting awake, a short list
/// and its present. Not under Wine, where a priority is its server's to change.
fn first_in_turn() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
    if !crate::host::on_wine() {
        // SAFETY: the calling thread's own priority.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
    }
}

/// The thread that shows the pictures that wait, each at its time
/// ([`crate::fgclock`]).
fn pacer() {
    use crate::fgclock::End;
    crate::host::frame_thread();
    first_in_turn();
    let Some(host) = crate::host::host() else { return };
    let mut presenting = held(&PRESENTING);
    loop {
        if let Some(p) = presenting.as_mut() {
            p.land();
        }
        if let Some(p) = presenting.as_mut()
            && p.show.is_some()
        {
            presenting = match p.show_next(host) {
                Next::Again => presenting,
                Next::Idle => WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner()),
                Next::Wait(time) => crate::fgclock::wait(&PRESENTING, presenting, &WAITING, time, End::Sharp),
                Next::Look(time) => crate::fgclock::wait(&PRESENTING, presenting, &WAITING, time, End::Loose),
            };
            continue;
        }
        // The first generated picture not yet made: once the card has made
        // it, the pictures that wait move by the time that took, so that
        // each follows the one before by a whole step. Looked at every half
        // millisecond; waited for and shifted by at most `anchor_wait_cap`
        // (`interval / (each + 1) - margin`), so the title's own picture
        // (`Kept`, queued at `interval * each / (each + 1)`) always stays
        // strictly ahead of its next present across 2x, 3x, and 4x.
        if let Some(p) = presenting.as_mut()
            && let Some((value, since)) = p.anchor
        {
            // SAFETY: our fence.
            let made = unsafe { p.fence.GetCompletedValue() } >= value;
            let took = since.elapsed();
            let each = (p.waiting.len() as u32).max(generated_each()).max(1);
            let most = anchor_wait_cap(p.interval, each);
            if made || took >= most {
                p.anchor = None;
                let shift = took.min(most);
                for (at, _) in p.waiting.iter_mut() {
                    *at += shift;
                }
            } else {
                presenting =
                    crate::fgclock::wait(&PRESENTING, presenting, &WAITING, Duration::from_micros(500), End::Loose);
                continue;
            }
        }
        let due = presenting.as_ref().and_then(|p| p.waiting.front().map(|(at, _)| *at));
        presenting = match due {
            None => WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner()),
            Some(at) => {
                let now = Instant::now();
                if at > now {
                    crate::fgclock::wait(&PRESENTING, presenting, &WAITING, at - now, End::Sharp)
                } else {
                    if let Some(p) = presenting.as_mut()
                        && let Some((shown, skipped)) = take_due(&mut p.waiting, now)
                    {
                        if skipped != 0 {
                            DROPPED.fetch_add(skipped, Relaxed);
                            RUN_LET_GO.fetch_add(skipped, Relaxed);
                        }
                        let _zone = leonida_tracy::zone!("frame generation: show a waiting picture");
                        p.show(host, shown);
                    }
                    presenting
                }
            }
        };
    }
}

/// The report's line (diagnostics builds): what was counted since the last;
/// none for a stretch it was off all through.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let seconds = held(&LAST).replace(Instant::now()).map_or(0.0, |last| last.elapsed().as_secs_f64());
    if generated_each() == 0 && TITLE_FRAMES.load(Relaxed) == 0 {
        return;
    }
    let take = |v: &AtomicU64| v.swap(0, Relaxed) as f64;
    let per_second = |v: f64| if seconds > 0.0 { v / seconds } else { 0.0 };
    let [dlss, fsr, mvfg, ditto] = Generator::ALL.map(|g| g.index());
    for (name, index) in [("MVFG", mvfg), ("DittoSR", ditto)] {
        tracing::debug!(
            "  frame generation by {name}: per second {:.1} frames generated; per frame of the title {:.2} failed; \
             since the start {} contexts made",
            per_second(take(&GENERATED[index])),
            take(&FAILED[index]) / frames,
            FEATURES[index].load(Relaxed),
        );
    }
    let (presented, title) = (take(&PRESENTED), take(&TITLE_FRAMES));
    tracing::debug!(
        "  frame generation {}: per second {:.1} frames generated by DLSS and {:.1} by FSR, {:.1} presented by \
         it, {:.1} of the title's frames; per frame of the title {:.2} input copies, {:.2} presented as they are \
         for no submitted dispatch, {:.2} for no camera, {:.2} read back at once, {:.2} failed with DLSS and \
         {:.2} with FSR (generation, feature or list), {:.2} resets, {:.2} of its own pictures shown late (the \
         next frame was there), {:.2} generated pictures let go; {} inputs of lists never submitted; since the \
         start {} DLSS features and {} FSR contexts made, {} input copy pairs ({} frames wrote one still held), {} DLSS \
         features made anew after a PlatformError",
        match (running(), generated_each()) {
            (Some(generator), n) if n != 0 => format!("{} {}x", generator.name(), n + 1),
            _ => "off".to_owned(),
        },
        per_second(take(&GENERATED[dlss])),
        per_second(take(&GENERATED[fsr])),
        per_second(presented),
        per_second(title),
        take(&COPIED) / frames,
        take(&NO_INPUTS) / frames,
        take(&NO_CAMERA) / frames,
        take(&STEPPED_ASIDE) / frames,
        take(&FAILED[dlss]) / frames,
        take(&FAILED[fsr]) / frames,
        take(&RESETS) / frames,
        take(&LATE) / frames,
        take(&DROPPED) / frames,
        UNSUBMITTED.swap(0, Relaxed),
        FEATURES[dlss].load(Relaxed),
        FEATURES[fsr].load(Relaxed),
        COPIES_MADE.load(Relaxed),
        COPIES_OLDEST.load(Relaxed),
        PLATFORM_REMADE.load(Relaxed),
    );
}


/// The frames asked to be generated to each of the title's (0 off, up to
/// five), whatever generates them.
pub(crate) fn asked_count() -> u32 {
    asked()
}

/// What XeSS frame generation ([`crate::xefg`]) takes of the frame the
/// title presents next.
pub(crate) struct XefgInputs {
    pub depth: ID3D12Resource,
    pub vectors: ID3D12Resource,
    /// The part of the motion vector texture the frame uses (and of the
    /// depth, at render size).
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub jitter: [f32; 2],
    pub reset: bool,
    pub depth_inverted: bool,
    pub vectors_jittered: bool,
    pub vectors_at_output: bool,
    /// World to camera and camera to clip (without jitter), rows as the
    /// title has them; none without the title's camera.
    pub camera: Option<([[f32; 4]; 4], [[f32; 4]; 4])>,
    /// Held until the list that tags them has run, and by Intel's swap
    /// chain for some frames after (`crate::xefg::keeps_inputs`).
    pub keep: Arc<dyn std::any::Any + Send + Sync>,
}

/// The inputs of the frame last submitted, taken (each frame's once): none
/// when the dispatch's sizes or numbers are not usable. Our copies rest in
/// [`XEFG_INPUT_STATE`] between lists.
pub(crate) fn take_for_xefg() -> Option<XefgInputs> {
    let inputs = held(&SUBMITTED).take()?;
    if !usable(&inputs) {
        return None;
    }
    let camera = inputs
        .camera
        .as_ref()
        .and_then(|c| View::of(c, &inputs))
        .map(|v| (single(&v.from_world), single(&v.to_clip)));
    TITLE_FRAMES.fetch_add(1, Relaxed);
    Some(XefgInputs {
        depth: inputs.copies.depth.clone(),
        vectors: inputs.copies.vectors.clone(),
        vectors_size: inputs.vectors_size,
        vectors_scale: inputs.vectors_scale,
        jitter: inputs.jitter,
        reset: inputs.reset,
        depth_inverted: inputs.depth_inverted,
        vectors_jittered: inputs.vectors_jittered,
        vectors_at_output: inputs.vectors_at_output,
        camera,
        keep: inputs.copies.clone(),
    })
}

/// The last submitted frame's depth and camera, for Frame Warp at a present
/// without frame generation: taken. None (no frame, or no usable camera):
/// this present is not warped, and the predictor keeps what it learnt.
pub(crate) fn take_for_framewarp() -> Option<crate::framewarp::WarpFrameInputs> {
    held(&SUBMITTED).take().and_then(|inputs| framewarp_inputs(&inputs))
}

/// The same for a present under Streamline's frame generation, left for its
/// tags ([`for_streamline`]) to take after the warp.
pub(crate) fn peek_for_framewarp() -> Option<crate::framewarp::WarpFrameInputs> {
    held(&SUBMITTED).as_ref().and_then(framewarp_inputs)
}

fn framewarp_inputs(inputs: &Inputs) -> Option<crate::framewarp::WarpFrameInputs> {
    let view = inputs.camera.as_ref().and_then(|c| View::of(c, inputs))?;
    let (width, height, _) = inputs.copies.made_for[0];
    if inputs.render.contains(&0) || u64::from(inputs.render[0]) > width || inputs.render[1] > height {
        return None;
    }
    Some(crate::framewarp::WarpFrameInputs {
        depth: inputs.copies.depth.clone(),
        depth_size: inputs.render,
        depth_inverted: inputs.depth_inverted,
        reset: inputs.reset,
        view,
        consumed: inputs.consumed,
        vectors_scale: inputs.vectors_scale,
        _keep: Box::new(inputs.copies.clone()),
    })
}

/// A frame's inputs can be tagged: its sizes within our copies and its
/// jitter and motion-vector scale finite.
fn usable(inputs: &Inputs) -> bool {
    let sizes_fit = [inputs.render, inputs.vectors_size]
        .into_iter()
        .zip(inputs.copies.made_for)
        .all(|(size, (width, height, _))| !size.contains(&0) && u64::from(size[0]) <= width && size[1] <= height);
    sizes_fit && inputs.jitter.iter().chain(&inputs.vectors_scale).all(|v| v.is_finite())
}

/// The state our input copies rest in between lists.
pub(crate) const XEFG_INPUT_STATE: D3D12_RESOURCE_STATES = INPUT_REST;

/// A frame's inputs for Streamline's frame generation: the copies of its
/// depth and motion vectors and what its constants are made of.
pub(crate) struct ForStreamline {
    pub depth: ID3D12Resource,
    pub vectors: ID3D12Resource,
    pub render: [u32; 2],
    pub vectors_size: [u32; 2],
    projection: StreamlineProjection,
    /// The title's camera of the frame and of the frame before it, when the
    /// viewport record is the camera of the dispatch (#3838).
    camera: Option<StreamlineCamera>,
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    reset: bool,
    depth_inverted: bool,
    vectors_jittered: bool,
    /// Held until a later present (the copies the tags name).
    pub keep: Box<dyn std::any::Any + Send>,
}

/// The title's camera of a frame given to Streamline, and of the frame given
/// before it (`None`: none was, or that one had no camera).
#[derive(Clone, Copy)]
struct StreamlineCamera {
    view: View,
    earlier: Option<View>,
}

/// The camera of the last frame given to Streamline: `None` when the present
/// before had no usable frame, `Some(None)` when its frame had no camera.
static SL_EARLIER: Mutex<Option<Option<View>>> = Mutex::new(None);

/// `LEONIDA_SLFG_NO_CAMERA=1`: Streamline's frame generation is given identity
/// clip-to-clip transforms and a camera at the origin, as from #590 to
/// v1.3.0-rc.1, whatever the title's camera is.
fn streamline_without_camera() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_SLFG_NO_CAMERA");
        if on {
            tracing::info!("Streamline: the title's camera is not given to frame generation (LEONIDA_SLFG_NO_CAMERA)");
        }
        on
    })
}

/// The camera to give Streamline for a frame whose view is `now`, after a
/// frame whose camera was `previous` (see [`SL_EARLIER`]); and whether the
/// history must start anew: the first frame, or a change between the title's
/// camera and none.
fn streamline_camera(previous: Option<Option<View>>, now: Option<View>) -> (Option<StreamlineCamera>, bool) {
    let anew = previous.map(|earlier| earlier.is_some()) != Some(now.is_some());
    (now.map(|view| StreamlineCamera { view, earlier: previous.flatten() }), anew)
}

/// The camera part of Streamline's constants: the projection and its
/// inverse, the two clip-to-clip transforms, the camera in the world, and
/// near, far, field of view and aspect.
struct StreamlineCameraConstants {
    to_clip: [[f32; 4]; 4],
    from_clip: [[f32; 4]; 4],
    clip_to_prev_clip: [[f32; 4]; 4],
    prev_clip_to_clip: [[f32; 4]; 4],
    /// Right, up, forward and position.
    axes: [[f32; 3]; 4],
    near: f32,
    far: f32,
    fov: f32,
    aspect: f32,
}

const IDENTITY: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

impl StreamlineCameraConstants {
    /// With the title's camera: its projection and place in the world, and
    /// the transforms between its clip space and the earlier frame's, as
    /// leonida's own DLSS frame generation gives NGX (`evaluate`). The title's
    /// vectors include the camera's motion; DLSS-G still reprojects depth
    /// with these, and with identities here every moving camera made what
    /// stands still on screen (a driven car) flicker (#3838). Without a
    /// camera, or without an earlier one: the dispatch's projection and
    /// identities.
    fn of(camera: Option<&StreamlineCamera>, projection: &StreamlineProjection) -> Self {
        let fallback = Self {
            to_clip: projection.to_clip,
            from_clip: projection.from_clip,
            clip_to_prev_clip: IDENTITY,
            prev_clip_to_clip: IDENTITY,
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]],
            near: projection.near,
            far: projection.far,
            fov: projection.fov,
            aspect: projection.aspect,
        };
        let Some(camera) = camera else { return fallback };
        let view = &camera.view;
        let earlier = camera.earlier.as_ref().unwrap_or(view);
        let with_camera = Self {
            to_clip: single(&view.to_clip),
            from_clip: single(&view.from_clip),
            clip_to_prev_clip: single(&view.clip_to_clip_of(earlier)),
            prev_clip_to_clip: single(&earlier.clip_to_clip_of(view)),
            axes: view.axes(),
            near: view.near,
            far: view.far,
            fov: view.fov,
            aspect: view.aspect,
        };
        let finite = [with_camera.to_clip, with_camera.from_clip, with_camera.clip_to_prev_clip, with_camera.prev_clip_to_clip]
            .iter()
            .flatten()
            .flatten()
            .chain(with_camera.axes.iter().flatten())
            .all(|v| v.is_finite());
        if finite { with_camera } else { fallback }
    }
}

struct StreamlineProjection {
    to_clip: [[f32; 4]; 4],
    from_clip: [[f32; 4]; 4],
    near: f32,
    far: f32,
    fov: f32,
    aspect: f32,
}

impl StreamlineProjection {
    fn new(planes: [f32; 2], fov: f32, render: [u32; 2], depth_inverted: bool) -> Option<Self> {
        const FAR_LIMIT: f32 = 1e30;
        // The title can list the two planes in reverse order. Keep the
        // far-plane constant finite when the projection extends to infinity.
        let near = planes[0].min(planes[1]);
        let far = planes[0].max(planes[1]);
        if planes.iter().any(|plane| plane.is_nan())
            || !(0.0 < near && near < far.min(FAR_LIMIT) && 0.01 < fov && fov < 3.1)
            || render.contains(&0)
        {
            return None;
        }
        // Left-handed perspective in Streamline's row-vector layout.
        // Keep intermediate calculations in f64 for close or large planes.
        let aspect = f64::from(render[0]) / f64::from(render[1]);
        let y = 1.0 / (f64::from(fov) * 0.5).tan();
        let x = y / aspect;
        let (n, f) = (f64::from(near), f64::from(far));
        let (a, b) = match (far >= FAR_LIMIT, depth_inverted) {
            (false, false) => (f / (f - n), -n * f / (f - n)),
            (false, true) => (-n / (f - n), n * f / (f - n)),
            (true, false) => (1.0, -n),
            (true, true) => (0.0, n),
        };
        let to_clip = single(&[[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, a, 1.0], [0.0, 0.0, b, 0.0]]);
        let from_clip = single(&[[1.0 / x, 0.0, 0.0, 0.0], [0.0, 1.0 / y, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0 / b], [0.0, 0.0, 1.0, -a / b]]);
        if !to_clip.iter().chain(&from_clip).flatten().all(|v| v.is_finite()) {
            return None;
        }
        Some(Self { to_clip, from_clip, near, far: far.min(FAR_LIMIT), fov, aspect: aspect as f32 })
    }
}

#[cfg(test)]
#[test]
fn streamline_projection_maps_depth_and_inverts_clip_space() {
    let near = 0.2;
    for far in [900.0, f32::INFINITY, f32::MAX] {
        for inverted in [false, true] {
            let planes = if inverted { [far, near] } else { [near, far] };
            let projection = StreamlineProjection::new(planes, 1.0, [2560, 1080], inverted).unwrap();
            let m = projection.to_clip;
            let depth = |z: f32| m[2][2] + m[3][2] / z;
            let near_depth = if inverted { 1.0 } else { 0.0 };
            assert!((depth(near) - near_depth).abs() < 1e-6);
            assert!((depth(far) - (1.0 - near_depth)).abs() < 1e-6);
            assert!((m[1][1] / m[0][0] - 2560.0 / 1080.0).abs() < 1e-6);
            assert!(projection.far.is_finite());

            let to_double = |m: [[f32; 4]; 4]| m.map(|row| row.map(f64::from));
            let round_trip = mul(&to_double(m), &to_double(projection.from_clip));
            for (i, row) in round_trip.iter().enumerate() {
                for (j, value) in row.iter().enumerate() {
                    assert!((value - f64::from(i == j)).abs() < 1e-6);
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn streamline_has_dlss_until_it_gives_up_or_another_generator_is_named() {
    // Nobody named one, or DLSS is.
    assert!(streamline_has(true, false, 0) && streamline_has(true, false, 1));
    // Not in, or it gave up: leonida's own path.
    assert!(!streamline_has(false, false, 1) && !streamline_has(true, true, 1));
    // FSR, MVFG, DittoSR, XeSS.
    assert!((2..=5).all(|named| !streamline_has(true, false, named)));
}

#[cfg(test)]
#[test]
fn streamline_projection_rejects_invalid_inputs() {
    for planes in [[f32::NAN, 20.0], [1.0, f32::NAN], [1.0, 1.0], [0.0, 20.0], [f32::INFINITY; 2]] {
        assert!(StreamlineProjection::new(planes, 1.0, [1280, 720], true).is_none());
    }
    assert!(StreamlineProjection::new([1.0, 20.0], f32::INFINITY, [1280, 720], true).is_none());
    assert!(StreamlineProjection::new([1.0, 20.0], 1.0, [0, 720], true).is_none());
}

/// The inputs of the frame last submitted, taken (each frame's once), for
/// Streamline's frame generation. Consume the frame even with generation off.
pub(crate) fn for_streamline(enabled: bool) -> Option<ForStreamline> {
    let frame = streamline_frame(enabled);
    if frame.is_none() {
        // No frame given: the next one has no earlier camera.
        *held(&SL_EARLIER) = None;
    }
    frame
}

fn streamline_frame(enabled: bool) -> Option<ForStreamline> {
    let inputs = held(&SUBMITTED).take()?;
    if !enabled {
        return None;
    }
    for (size, (width, height, _)) in [inputs.render, inputs.vectors_size].into_iter().zip(inputs.copies.made_for) {
        if size.contains(&0) || u64::from(size[0]) > width || size[1] > height {
            return None;
        }
    }
    if !inputs.jitter.iter().chain(&inputs.vectors_scale).all(|v| v.is_finite()) {
        return None;
    }
    let Some(projection) = StreamlineProjection::new(inputs.planes, inputs.fov, inputs.render, inputs.depth_inverted) else {
        NO_CAMERA.fetch_add(1, Relaxed);
        return None;
    };
    let view = if streamline_without_camera() { None } else { inputs.camera.as_ref().and_then(|camera| View::of(camera, &inputs)) };
    let (camera, anew) = streamline_camera(held(&SL_EARLIER).replace(view), view);
    TITLE_FRAMES.fetch_add(1, Relaxed);
    Some(ForStreamline {
        depth: inputs.copies.depth.clone(),
        vectors: inputs.copies.vectors.clone(),
        render: inputs.render,
        vectors_size: inputs.vectors_size,
        projection,
        camera,
        jitter: inputs.jitter,
        vectors_scale: inputs.vectors_scale,
        reset: inputs.reset || anew,
        depth_inverted: inputs.depth_inverted,
        vectors_jittered: inputs.vectors_jittered,
        keep: Box::new(inputs.copies.clone()),
    })
}

impl ForStreamline {
    /// Whether the frame's constants are of the title's camera (else of the
    /// dispatch's projection alone, with identity clip-to-clip transforms).
    pub(crate) fn has_camera(&self) -> bool {
        self.camera.is_some()
    }

    /// What sets the player's car apart (`crate::fgcar`) is given of the frame, whose `picture`, of `format` and readable
    /// by shaders, takes the `part` of its texture. `reset_history` as [`Self::constants`] is told.
    pub(crate) fn car_inputs<'a>(
        &'a self,
        picture: &'a ID3D12Resource,
        format: DXGI_FORMAT,
        part: [[f32; 2]; 2],
        reset_history: bool,
    ) -> crate::fgcar::Inputs<'a> {
        crate::fgcar::Inputs {
            depth: &self.depth,
            vectors: &self.vectors,
            picture,
            format,
            part,
            render: self.render,
            vectors_size: self.vectors_size,
            vectors_scale: self.vectors_scale,
            depth_inverted: self.depth_inverted,
            fov: self.projection.fov,
            reset: self.reset || reset_history,
        }
    }

    /// Streamline's common constants of the frame. The title's vectors
    /// include the camera's motion (`camera_motion_included`); the camera
    /// itself is the title's when there is one ([`StreamlineCameraConstants::of`]).
    pub(crate) fn constants(&self, reset_history: bool) -> crate::slfg::abi::Constants {
        use crate::slfg::abi;
        let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
        // On a reset both clip-to-clip transforms are of this frame's camera,
        // not of one an earlier present left behind. Adapted from
        // skuza-oss/vodka (`View::set_history`), GPL-3.0-or-later.
        let reset = self.reset || reset_history;
        let camera = self.camera.map(|c| StreamlineCamera { earlier: c.earlier.filter(|_| !reset), ..c });
        let camera = StreamlineCameraConstants::of(camera.as_ref(), &self.projection);
        let [right, up, forward, at] = camera.axes;
        abi::Constants {
            base: abi::BaseStructure::new(abi::CONSTANTS, 2),
            camera_view_to_clip: camera.to_clip,
            clip_to_camera_view: camera.from_clip,
            clip_to_lens_clip: IDENTITY,
            clip_to_prev_clip: camera.clip_to_prev_clip,
            prev_clip_to_clip: camera.prev_clip_to_clip,
            jitter_offset: self.jitter,
            mvec_scale: [0, 1].map(|i| scale(self.vectors_scale[i]) / self.vectors_size[i] as f32),
            camera_pinhole_offset: [0.0, 0.0],
            camera_pos: at,
            camera_up: up,
            camera_right: right,
            camera_fwd: forward,
            camera_near: camera.near,
            camera_far: camera.far,
            camera_fov: camera.fov,
            camera_aspect_ratio: camera.aspect,
            // No vector value marks a pixel invalid (Streamline's default):
            // with 0.0 every pixel at rest on screen was one. As
            // skuza-oss/vodka (`streamline::Constants`), GPL-3.0-or-later.
            motion_vectors_invalid_value: abi::INVALID_FLOAT,
            depth_inverted: abi::boolean(self.depth_inverted),
            camera_motion_included: abi::TRUE,
            motion_vectors_3d: abi::FALSE,
            reset: abi::boolean(reset),
            orthographic_projection: abi::FALSE,
            motion_vectors_dilated: abi::boolean(vectors_dilated()),
            motion_vectors_jittered: abi::boolean(self.vectors_jittered),
            min_relative_linear_depth_object_separation: object_separation(separation_metres(), camera.near),
        }
    }
}

#[cfg(test)]
mod streamline_camera_tests {
    use super::{Camera, IDENTITY, StreamlineCameraConstants, StreamlineProjection, View, streamline_camera};

    const NEAR: f32 = 0.2;
    const FAR: f32 = 900.0;
    const FOV_DEGREES: f32 = 60.0;

    /// A camera at `at`, turned by `yaw` radians about its up axis; the
    /// dispatch's depth inverted (its two planes swapped), as the title's.
    fn view(at: [f32; 3], yaw: f32) -> View {
        let (s, c) = yaw.sin_cos();
        let camera = Camera {
            matrix: [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [at[0], at[1], at[2], 1.0]],
            near: NEAR,
            far: FAR,
            fov_degrees: FOV_DEGREES,
            aspect: 16.0 / 9.0,
        };
        View::of_dispatch(&camera, [FAR, NEAR], FOV_DEGREES.to_radians(), true).expect("a camera")
    }

    fn projection() -> StreamlineProjection {
        StreamlineProjection::new([FAR, NEAR], FOV_DEGREES.to_radians(), [1280, 720], true).unwrap()
    }

    /// A point of the world in a view's clip space, divided.
    fn seen(view: &View, point: [f64; 3]) -> [f64; 3] {
        let p = [point[0], point[1], point[2], 1.0];
        let through = |m: &[[f64; 4]; 4], v: [f64; 4]| [0, 1, 2, 3].map(|j| (0..4).map(|k| v[k] * m[k][j]).sum::<f64>());
        let clip = through(&view.to_clip, through(&view.from_world, p));
        [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]]
    }

    fn through(m: &[[f32; 4]; 4], v: [f64; 3]) -> [f64; 3] {
        let p = [v[0], v[1], v[2], 1.0];
        let out = [0, 1, 2, 3].map(|j| (0..4).map(|k| p[k] * f64::from(m[k][j])).sum::<f64>());
        [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
    }

    #[test]
    fn a_moving_camera_gives_streamline_the_transform_between_its_two_frames() {
        // #3838: a point at rest in the world, seen by a camera that moved
        // and turned between two frames.
        let (earlier, now) = (view([10.0, 2.0, 5.0], 0.10), view([10.6, 2.0, 4.1], 0.14));
        let (camera, anew) = streamline_camera(Some(Some(earlier)), Some(now));
        assert!(!anew);
        let constants = StreamlineCameraConstants::of(camera.as_ref(), &projection());
        assert_ne!(constants.clip_to_prev_clip, IDENTITY);
        let point = [12.0, 3.0, -20.0];
        let (was, is) = (seen(&earlier, point), seen(&now, point));
        assert!(is[0].abs() < 1.0 && is[1].abs() < 1.0 && (0.0..1.0).contains(&is[2]), "the point is in view: {is:?}");
        assert!((was[0] - is[0]).abs() > 0.01, "the point moved on screen");
        for (got, want) in through(&constants.clip_to_prev_clip, is).into_iter().zip(was) {
            assert!((got - want).abs() < 1e-3, "clip to earlier clip: {got} for {want}");
        }
        for (got, want) in through(&constants.prev_clip_to_clip, was).into_iter().zip(is) {
            assert!((got - want).abs() < 1e-3, "earlier clip to clip: {got} for {want}");
        }
        // The camera in the world, looking down its negative third axis.
        let [right, up, forward, at] = constants.axes;
        assert_eq!(at, [10.6, 2.0, 4.1]);
        assert_eq!(up, [0.0, 1.0, 0.0]);
        assert!((right[0] - 0.14f32.cos()).abs() < 1e-6 && (forward[2] + 0.14f32.cos()).abs() < 1e-6);
        assert_eq!(constants.to_clip[2][3], -1.0);
        assert_eq!((constants.near, constants.far), (NEAR, FAR));
    }

    #[test]
    fn a_camera_at_rest_gives_streamline_identities() {
        let now = view([1.0, 2.0, 3.0], 0.5);
        let (camera, anew) = streamline_camera(Some(Some(now)), Some(now));
        assert!(!anew);
        let constants = StreamlineCameraConstants::of(camera.as_ref(), &projection());
        for (row, identity) in constants.clip_to_prev_clip.iter().zip(IDENTITY) {
            for (got, want) in row.iter().zip(identity) {
                assert!((got - want).abs() < 1e-4, "{:?}", constants.clip_to_prev_clip);
            }
        }
    }

    #[test]
    fn streamline_history_starts_anew_when_the_camera_comes_or_goes() {
        let now = view([0.0, 0.0, 0.0], 0.0);
        // The first frame after none: no earlier camera, identities, anew.
        let (camera, anew) = streamline_camera(None, Some(now));
        assert!(anew && camera.is_some_and(|c| c.earlier.is_none()));
        let constants = StreamlineCameraConstants::of(camera.as_ref(), &projection());
        assert_eq!(constants.clip_to_prev_clip, IDENTITY);
        assert_eq!(constants.prev_clip_to_clip, IDENTITY);
        // The camera comes, and goes.
        let (camera, anew) = streamline_camera(Some(None), Some(now));
        assert!(anew && camera.is_some_and(|c| c.earlier.is_none()));
        let (camera, anew) = streamline_camera(Some(Some(now)), None);
        assert!(anew && camera.is_none());
        // No camera on either frame: as before, nothing anew.
        let (camera, anew) = streamline_camera(Some(None), None);
        assert!(!anew && camera.is_none());
    }

    #[test]
    fn streamline_without_a_camera_gets_the_dispatch_projection_and_identities() {
        let projection = projection();
        let constants = StreamlineCameraConstants::of(None, &projection);
        assert_eq!(constants.clip_to_prev_clip, IDENTITY);
        assert_eq!(constants.prev_clip_to_clip, IDENTITY);
        assert_eq!(constants.to_clip, projection.to_clip);
        assert_eq!(constants.from_clip, projection.from_clip);
        assert_eq!(constants.axes, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]]);
    }
}

#[cfg(test)]
mod pacing_tests {
    use super::{Duration, anchor_wait_cap, clamp_step};

    #[test]
    fn clamp_step_bounds_low_fps_and_spikes() {
        assert_eq!(clamp_step(Duration::from_millis(1)), Duration::from_millis(4));
        assert_eq!(clamp_step(Duration::from_micros(33_333)), Duration::from_micros(33_333));
        assert_eq!(clamp_step(Duration::from_micros(66_667)), Duration::from_micros(66_667));
        assert_eq!(clamp_step(Duration::from_millis(120)), Duration::from_millis(120));
        assert_eq!(clamp_step(Duration::from_millis(250)), Duration::from_millis(160));
    }

    /// The thread that spaces the pictures is above the title's, which are at normal at most.
    #[test]
    fn the_pictures_come_before_the_titles_threads() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
        std::thread::spawn(|| {
            super::first_in_turn();
            // SAFETY: the pseudo-handle is the calling thread's.
            let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
            assert_eq!(priority, if crate::host::on_wine() { 0 } else { THREAD_PRIORITY_ABOVE_NORMAL });
        })
        .join()
        .unwrap();
    }

    #[test]
    fn anchor_wait_cap_keeps_kept_before_next_present() {
        // 15 FPS (~66.7 ms), 30 FPS (~33.3 ms), 60 FPS (~16.7 ms), and clamped 160 ms.
        for interval in [
            Duration::from_micros(16_667),
            Duration::from_micros(33_333),
            Duration::from_micros(66_667),
            Duration::from_millis(160),
        ] {
            for each in 1..=3 {
                let step = interval / (each + 1);
                let cap = anchor_wait_cap(interval, each);
                let kept_at = step * each + cap;
                assert!(
                    kept_at < interval,
                    "each={each} interval={interval:?}: kept_at={kept_at:?} must stay < interval"
                );
                assert!(cap > Duration::ZERO, "each={each} interval={interval:?}: cap must be positive");
            }
        }
        // Verify concrete 2x caps at 15 FPS and 30 FPS (slot - 1 ms margin).
        assert_eq!(anchor_wait_cap(Duration::from_millis(66), 1), Duration::from_millis(32));
        assert_eq!(anchor_wait_cap(Duration::from_millis(34), 1), Duration::from_millis(16));
        // At 4x (each=3), cap stays below 1/4 interval so 4x never overflows the next present.
        assert_eq!(anchor_wait_cap(Duration::from_millis(64), 3), Duration::from_millis(15));
    }
}

#[cfg(test)]
mod card_time_tests {
    use super::{CARD_KEPT, CARD_SHOWN, Generator, ran_in_order};
    use crate::fgcar::{CARD, CARD_DLSS};

    /// The card's time is summed by a mark's name: two kinds of work under
    /// one name are one row, and a name changed changes the rows a report
    /// is read by.
    #[test]
    fn each_generator_and_each_list_of_ours_has_a_card_name_of_its_own() {
        let mut names: Vec<&str> = Generator::ALL.iter().map(|g| g.card_name()).collect();
        names.extend([CARD_KEPT, CARD_SHOWN, CARD, CARD_DLSS]);
        let wanted = [
            "layer: DLSS frame generation",
            "layer: FSR frame generation",
            "layer: MVFG frame generation",
            "layer: DittoSR frame generation",
            "layer: frame generation's copies of the title's picture",
            "layer: frame generation's pictures into the window",
            "layer: FSR frame generation's car",
            "layer: DLSS frame generation's car",
        ];
        assert_eq!(names, wanted);
    }

    /// The profiler's row takes zones in the order the card ran them.
    #[test]
    fn lists_that_have_run_land_in_the_order_they_ran() {
        // By place: run fifth, never run, run third, still to run, run fourth.
        let sent = [5, 0, 3, 7, 4];
        assert_eq!(ran_in_order(sent.into_iter(), 6), [2, 4, 0]);
        assert_eq!(ran_in_order(sent.into_iter(), 7), [2, 4, 0, 3]);
        assert_eq!(ran_in_order(sent.into_iter(), 2), [0usize; 0]);
    }
}

#[cfg(test)]
mod held_tests {
    use super::held_count;

    /// Held for OptiScaler, no count is asked of any generator; lifted, the
    /// count kept is asked again.
    #[test]
    fn a_hold_asks_for_nothing_and_keeps_the_count() {
        for asked in 0..=5 {
            assert_eq!(held_count(true, asked), 0, "{asked}");
            assert_eq!(held_count(false, asked), asked, "{asked}");
        }
    }
}

#[cfg(test)]
mod fsr_hold_tests {
    use super::{FSR_HOLD_GAP, FSR_HOLD_RADEON, FsrHold, fsr_hold_frames};

    #[test]
    fn only_a_radeon_is_held_back_unless_asked() {
        assert_eq!(fsr_hold_frames(None, true), FSR_HOLD_RADEON);
        assert_eq!(fsr_hold_frames(None, false), 0, "an NVIDIA or Intel card, or Wine: as before");
        assert_eq!(fsr_hold_frames(Some("0"), true), 0);
        assert_eq!(fsr_hold_frames(Some(" 30 "), false), 30);
        assert_eq!(fsr_hold_frames(Some("on"), true), FSR_HOLD_RADEON);
        assert_eq!(fsr_hold_frames(Some("on"), false), 0);
    }

    #[test]
    fn the_first_frames_are_held_back_and_those_after_a_loading_screen() {
        let mut hold = FsrHold::new(3);
        let run = |hold: &mut FsrHold, inputs: bool, in_play: bool, n: u32| {
            (0..n).filter(|_| hold.step(inputs, in_play, 3)).count()
        };
        // Menus without inputs before the world, then its first frames.
        assert_eq!(run(&mut hold, false, false, 500), 0);
        assert_eq!(run(&mut hold, true, true, 100), 3);
        // The map or a pause, however long: the title is in play.
        assert_eq!(run(&mut hold, false, true, 5000), 0);
        assert_eq!(run(&mut hold, true, true, 100), 0);
        // A loading screen.
        assert_eq!(run(&mut hold, false, false, FSR_HOLD_GAP + 1), 0);
        assert_eq!(run(&mut hold, true, true, 100), 3);
        // A few frames without inputs hold nothing back.
        assert_eq!(run(&mut hold, false, false, FSR_HOLD_GAP), 0);
        assert_eq!(run(&mut hold, true, true, 10), 0);
    }

    /// The hold is asked at both kinds of frame, and before anything of the generator's is made.
    #[test]
    fn a_frame_held_back_makes_no_context() {
        let text = include_str!("dlssfg.rs").replace("\r\n", "\n");
        let present = &text[text.find("pub(crate) fn present(\n    host: &Host,").expect("present")..];
        let at = |what: &str| present.find(what).unwrap_or_else(|| panic!("no `{what}`"));
        assert!(at("fsr_held(generator, false);") < at("if fsr_held(generator, true) {"));
        assert!(at("if fsr_held(generator, true) {") < at("p.pictures_for("));
        assert!(at("p.pictures_for(") < at("make_feature(list, wanted)"));
    }
}

#[cfg(test)]
mod pause_and_remake_tests {
    use super::{Picked, idle_step, left_generated, pick_copies, remakes_after};
    use std::sync::Arc;

    /// Pauses at the third frame in a row without inputs, stays paused
    /// without them, and takes up again at the first frame with them.
    #[test]
    fn generation_pauses_after_frames_without_inputs_and_takes_up_with_them() {
        let (mut paused, mut frames) = (false, 0);
        let mut seen = Vec::new();
        for has in [false, false, false, false, true, false, true] {
            (frames, paused) = idle_step(paused, frames, has, 3);
            seen.push(paused);
        }
        assert_eq!(seen, [false, false, true, true, false, false, false]);
        // Frames with inputs between gaps start the count again.
        assert_eq!(idle_step(false, 2, true, 3), (0, false));
        assert_eq!(idle_step(true, u32::MAX, false, 3), (u32::MAX, true));
    }

    /// A frame whose history starts anew shows none of the generated pictures, which may be an
    /// older frame's; every other one shows them all.
    #[test]
    fn a_reset_frame_leaves_out_the_generated_pictures() {
        assert!(left_generated(true, true));
        assert!(!left_generated(false, true), "no reset: all of them are shown");
        assert!(!left_generated(true, false), "switched off: as before");
    }

    /// Only a PlatformError is answered by a feature made anew, once until an
    /// evaluation succeeds, and never with the switch off.
    #[test]
    fn a_platform_error_remakes_the_feature_once() {
        assert!(remakes_after(true, false, true));
        assert!(!remakes_after(true, true, true), "a second one in a row counts");
        assert!(!remakes_after(false, false, true), "another failure counts");
        assert!(!remakes_after(true, false, false), "switched off");
    }

    /// Without Intel's swap chain: the pair that fits, whoever holds it; a
    /// pair that does not fit is let go and one made.
    #[test]
    fn one_pair_is_reused_whoever_holds_it_when_not_kept_apart() {
        let mut set = vec![Arc::new(1u32)];
        let held = set[0].clone();
        assert!(matches!(pick_copies(&mut set, |&c| c == 1, false, 4), Picked::Reused(c) if Arc::ptr_eq(&c, &held)));
        assert!(matches!(pick_copies(&mut set, |&c| c == 2, false, 4), Picked::Make));
        assert!(set.is_empty(), "the pair of another size is let go");
    }

    /// With Intel's swap chain: a pair still held elsewhere is not written
    /// while another can be had; pairs are made up to the most.
    #[test]
    fn a_pair_still_read_is_not_written_when_kept_apart() {
        let mut set: Vec<Arc<u32>> = Vec::new();
        let mut holders = Vec::new();
        for _ in 0..4 {
            assert!(matches!(pick_copies(&mut set, |&c| c == 7, true, 4), Picked::Make));
            let made = Arc::new(7);
            set.push(made.clone());
            holders.push(made);
        }
        let freed = Arc::as_ptr(&holders.remove(1));
        match pick_copies(&mut set, |&c| c == 7, true, 4) {
            Picked::Reused(c) => assert_eq!(Arc::as_ptr(&c), freed, "the one nobody else holds"),
            _ => panic!("a free pair is reused"),
        }
    }

    /// The frames of a run with Intel's swap chain: `held` pairs of the last frames always held (what it keeps, and
    /// the lists the card has not run yet). Every frame gets a pair (none left the generation without inputs, off and
    /// on again), a pair is not written before `most` other frames were given theirs, and no more than `most` are made.
    #[test]
    fn every_frame_gets_a_pair_however_many_frames_are_under_way() {
        for held in 0..12usize {
            let mut set: Vec<Arc<u32>> = Vec::new();
            let mut under_way = std::collections::VecDeque::new();
            let (mut made, mut last) = (0, std::collections::HashMap::new());
            for frame in 0..200usize {
                let pair = match pick_copies(&mut set, |_| true, true, 4) {
                    Picked::Reused(c) | Picked::Oldest(c) => c,
                    Picked::Make => {
                        made += 1;
                        let c = Arc::new(made);
                        set.push(c.clone());
                        c
                    }
                };
                if let Some(before) = last.insert(*pair, frame) {
                    assert!(frame - before >= held.min(3) + 1, "{held} held: frame {frame} writes frame {before}'s");
                }
                under_way.push_back(pair);
                while under_way.len() > held {
                    under_way.pop_front();
                }
            }
            assert_eq!(made as usize, (held + 1).min(4), "{held} held");
        }
    }
}

/// NGX's generator on a device of a test's, for a comparison of what it makes of inputs drawn there
/// (`crate::fgcar`'s tests).
#[cfg(test)]
pub(crate) struct NgxRig {
    feature: NgxFeature,
    pictures: Pictures,
    earlier: Option<View>,
}

#[cfg(test)]
impl NgxRig {
    /// The feature made on `list`, for pictures as `kept` and as many generated ones as `generated` (in unordered access).
    pub(crate) fn make(
        list: &ID3D12GraphicsCommandList,
        kept: ID3D12Resource,
        generated: Vec<ID3D12Resource>,
        render: [u32; 2],
    ) -> Option<NgxRig> {
        let (_, made_for) = describe(&kept);
        let made_for = (made_for.0 as u32, made_for.1, made_for.2);
        let feature = make_ngx(list, made_for, render)?;
        let pictures = Pictures { kept, kept_plain: true, generated, over: Vec::new(), made_for, over_for: Vec::new() };
        Some(NgxRig { feature, pictures, earlier: None })
    }

    /// The frame `kept` holds (readable by shaders), of `camera`: its generated ones recorded on `list`; NGX's results.
    pub(crate) fn evaluate(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        camera: Camera,
        [depth, vectors]: [&ID3D12Resource; 2],
        render: [u32; 2],
    ) -> Vec<u32> {
        let made_for = [depth, vectors].map(|t| describe(t).1);
        let inputs = Inputs {
            copies: Arc::new(InputCopies { depth: depth.clone(), vectors: vectors.clone(), made_for }),
            render,
            vectors_size: render,
            vectors_scale: [1.0; 2],
            jitter: [0.0; 2],
            reset: self.earlier.is_none(),
            planes: [camera.far, camera.near],
            fov: camera.fov_degrees.to_radians(),
            depth_inverted: true,
            vectors_jittered: false,
            vectors_at_output: false,
            camera: Some(camera),
            consumed: Default::default(),
        };
        let view = View::of(&camera, &inputs).expect("a camera");
        let earlier = self.earlier.replace(view).unwrap_or(view);
        let count = self.pictures.generated.len() as u32;
        let evaluation = Evaluation {
            feature: &self.feature,
            pictures: &self.pictures,
            inputs: &inputs,
            depth,
            vectors,
            view: &view,
            clip_to_earlier: single(&view.clip_to_clip_of(&earlier)),
            earlier_to_clip: single(&earlier.clip_to_clip_of(&view)),
            reset: inputs.reset,
            count,
            hudless: None,
        };
        (1..=count).map(|index| evaluate(list, &evaluation, index)).collect()
    }
}
