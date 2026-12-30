//! AMD FSR in place of the title's FidelityFX upscaler: the second answer
//! of [`crate::dlss`], whose four entry points pass a context made for FSR
//! here. The title's descriptions are FidelityFX's public API, the same
//! structures AMD's PC runtime takes ([`crate::ffx`]), so FSR is the title's
//! own calls passed on with what names the console replaced by the host's:
//! the backend description, the command list and the resources.
//!
//! The runtime picks the newest upscaler the card has (FSR 4 on the AMD
//! cards that have it, else FSR 3.1); [`version`] says which.
//!
//! The third answer of [`crate::dlss`], DittoSR, is the same path on its
//! own runtime ([`ffx::Library::Ditto`]): a context remembers the runtime
//! that made it, and its queries and dispatches go to that one.
//!
//! AMD's documents ask that every input be readable by a compute shader
//! when the dispatch is recorded, and the output writable
//! (`super-resolution-upscaler.md`, "Input resources"). A title texture's
//! host texture is driven by enhanced barriers alone (`crate::barriers`),
//! and is in the layout the title's barriers leave it in: the state the
//! title states in the description. So each resource is stated as the
//! title states it where that holds the read or unordered access the
//! runtime needs; one stated without (the title's reactive and
//! transparency masks, left as its mask pass wrote them,
//! `gctx_ffx_dispatch_pass_q`) is moved for the
//! dispatch and back by a transition of the title's kind
//! ([`crate::barriers::title_transition`]). Not known, the SDK having no
//! backend source: whether the runtime records barriers of its own on what
//! it is handed.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::core::Interface;

use crate::ffx::{self, Header};
use crate::object::This;

/// `ffxCreateContextDescUpscale`.
#[repr(C)]
#[derive(Clone, Copy)]
struct CreateUpscale {
    header: Header,
    flags: u32,
    max_render: [u32; 2],
    max_upscale: [u32; 2],
    message: Option<Message>,
}

/// `ffxCreateContextDescUpscaleVersion`: the version of the headers the
/// descriptions' layout is from.
#[repr(C)]
struct UpscaleVersion {
    header: Header,
    version: u32,
}

/// `ffxApiMessage`.
type Message = unsafe extern "C" fn(kind: u32, text: *const u16);

/// `ffxDispatchDescUpscale` (its booleans as bytes, as the title writes
/// them).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct DispatchUpscale {
    header: Header,
    command_list: *mut c_void,
    /// Colour, depth, motion vectors, exposure, reactive, transparency and
    /// composition, output.
    pub(crate) resources: [ffx::Resource; RESOURCE_COUNT],
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    render: [u32; 2],
    upscale: [u32; 2],
    sharpen: u8,
    sharpness: f32,
    frame_ms: f32,
    pre_exposure: f32,
    reset: u8,
    pub(crate) planes: [f32; 2],
    pub(crate) fov: f32,
    meters: f32,
    flags: u32,
}

const _: () = {
    assert!(std::mem::size_of::<ffx::Resource>() == 0x30);
    assert!(std::mem::size_of::<CreateUpscale>() == 0x30);
    assert!(std::mem::offset_of!(DispatchUpscale, jitter) == 0x168);
    assert!(std::mem::offset_of!(DispatchUpscale, sharpness) == 0x18C);
    assert!(std::mem::offset_of!(DispatchUpscale, reset) == 0x198);
    assert!(std::mem::size_of::<DispatchUpscale>() == 0x1B0);
};

pub(crate) const RESOURCE_COUNT: usize = 7;
pub(crate) const OUTPUT: usize = 6;
/// Colour, depth, motion vectors and output must all have host resources.
pub(crate) const REQUIRED: [usize; 4] = [0, 1, 2, OUTPUT];

pub(crate) fn missing_slots<'a, T>(
    host: &[Option<T>; RESOURCE_COUNT],
    slots: &'a mut [usize; REQUIRED.len()],
) -> &'a [usize] {
    let mut count = 0;
    for i in REQUIRED {
        if host[i].is_none() {
            slots[count] = i;
            count += 1;
        }
    }
    &slots[..count]
}

/// `FFX_UPSCALE_ENABLE_*` create flags the frame generation is told.
pub(crate) const DISPLAY_RESOLUTION_MV: u32 = 1 << 1;
pub(crate) const MV_JITTERED: u32 = 1 << 2;
pub(crate) const DEPTH_INVERTED: u32 = 1 << 3;

/// FSR's optional automatic exposure adjustment.
const AUTO_EXPOSURE: u32 = 1 << 5;

static WITHOUT_AUTO_EXPOSURE: OnceLock<bool> = OnceLock::new();
static PRE_EXPOSURE: OnceLock<Option<f32>> = OnceLock::new();

fn parse_without_auto_exposure(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

fn without_auto_exposure() -> bool {
    *WITHOUT_AUTO_EXPOSURE.get_or_init(|| {
        parse_without_auto_exposure(std::env::var("LEONIDA_FSR_AUTO_EXPOSURE").ok().as_deref())
    })
}

fn parse_pre_exposure(value: Option<&str>) -> Option<f32> {
    value?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn pre_exposure_override() -> Option<f32> {
    *PRE_EXPOSURE
        .get_or_init(|| parse_pre_exposure(std::env::var("LEONIDA_FSR_PRE_EXPOSURE").ok().as_deref()))
}

/// Each runtime's answer ([`ffx::Library`]), at the first ask.
static PREPARED: [OnceLock<Result<String, String>>; 2] = [const { OnceLock::new() }; 2];

/// Makes a runtime ready ([`crate::ffx::prepare`]) and checks that it
/// offers an upscaler on the host device. Ok: the line to print; Err: why
/// it is not used.
pub fn prepare(library: ffx::Library) -> Result<String, String> {
    PREPARED[library as usize]
        .get_or_init(|| {
            let line = ffx::prepare(library)?;
            if ffx::versions(library, ffx::CREATE_UPSCALE).is_empty() {
                return Err(format!("the FidelityFX runtime offers no upscaler on this device ({line})"));
            }
            if library == ffx::Library::Amd {
                crate::regeneration::prepare();
            }
            Ok(line)
        })
        .clone()
}

/// The runtime can answer: [`prepare`] found it and an upscaler.
pub fn ready(library: ffx::Library) -> bool {
    PREPARED[library as usize].get().is_some_and(Result::is_ok)
}

/// The version the last context made runs, as the runtime names it.
static RUNNING: [Mutex<Option<String>>; 2] = [const { Mutex::new(None) }; 2];

/// The version that answers: the one the last context made runs, else the
/// newest the runtime offers (the one it picks).
pub fn version(library: ffx::Library) -> Option<String> {
    let running = RUNNING[library as usize].lock().unwrap_or_else(|e| e.into_inner()).clone();
    running.or_else(|| {
        if ready(library) { ffx::versions(library, ffx::CREATE_UPSCALE).into_iter().next().map(|v| v.1) } else { None }
    })
}

/// The runtime's context. Destroyed when the last share goes: the title's
/// context's, and each host list's that recorded a dispatch of it
/// ([`crate::host::HostList::hold`]), let go once it has run: the runtime
/// releases its resources at once.
struct Runtime {
    /// The runtime that made it.
    library: ffx::Library,
    /// One caller at a time (`crate::ffx::Api`).
    context: Mutex<Upscaler>,
    /// AMD's denoiser ahead of it ([`crate::regeneration`]); none without it.
    denoiser: Mutex<Option<crate::regeneration::Stage>>,
}

/// The runtime's handle, and whether a dispatch of the title's was missed
/// or failed since the last one that ran: the next one that runs is then a
/// reset, so FSR does not blend its history with frames it never saw (a
/// smeared, hazy picture until the history settles). Kept per context and
/// ordered with the dispatches under the runtime's lock; only a dispatch
/// that ran consumes it.
struct Upscaler {
    handle: ffx::Context,
    gap: bool,
}

impl Upscaler {
    /// Runs `dispatch` with the reset it is to ask (the title's, or the
    /// gap's); the runtime's result and that reset.
    fn record(&mut self, requested: bool, dispatch: impl FnOnce(&mut ffx::Context, bool) -> u32) -> (u32, bool) {
        let reset = requested || (self.gap && !legacy_gap());
        let result = dispatch(&mut self.handle, reset);
        self.gap = result != ffx::OK;
        (result, reset)
    }
}

impl Runtime {
    /// A dispatch of the title's recorded nothing.
    fn missed(&self) {
        self.context.lock().unwrap_or_else(|e| e.into_inner()).gap = true;
    }
}

fn parse_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// `LEONIDA_FSR_GAP_RESET=0`: a missed or failed dispatch is not followed
/// by a reset (the behaviour before it was), for comparisons.
fn legacy_gap() -> bool {
    static OFF: OnceLock<bool> = OnceLock::new();
    *OFF.get_or_init(|| parse_without_auto_exposure(std::env::var("LEONIDA_FSR_GAP_RESET").ok().as_deref()))
}

/// `LEONIDA_FSR_LEGACY_INPUTS=1`: the inputs are prepared as before
/// (every input moved from the title's state before its host copy is
/// resolved, a resource named twice moved twice), for comparisons.
fn legacy_inputs() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_on(std::env::var("LEONIDA_FSR_LEGACY_INPUTS").ok().as_deref()))
}

/// The pre-exposure the runtime is given: the title's where it is a
/// positive finite number, else 1 (FidelityFX divides the colour by it: a
/// zero or a NaN would poison the history).
fn sound_pre_exposure(title: f32) -> f32 {
    if title.is_finite() && title > 0.0 { title } else { 1.0 }
}

// SAFETY: the runtime's handle, used under its lock.
unsafe impl Send for Runtime {}
// SAFETY: as above.
unsafe impl Sync for Runtime {}

impl Drop for Runtime {
    fn drop(&mut self) {
        let Some(api) = ffx::api(self.library) else { return };
        let context = self.context.get_mut().unwrap_or_else(|e| e.into_inner());
        // SAFETY: a context the runtime made, used by nothing still to run.
        let result = unsafe { (api.destroy)(&mut context.handle, std::ptr::null()) };
        if result != ffx::OK {
            tracing::warn!(result, upscaler = self.library.name(), "upscaler: a FidelityFX context could not be destroyed");
        }
        DESTROYED.fetch_add(1, Relaxed);
    }
}

/// The FSR side of a context the title made: the runtime's, if it made one.
pub(crate) struct Context {
    runtime: Option<Arc<Runtime>>,
}

/// Since the start: contexts made and destroyed, and refused.
static CREATED: AtomicU64 = AtomicU64::new(0);
static DESTROYED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
/// Since the last report: dispatches recorded, failed, and with nothing
/// recorded (no host list, resource or context).
static EVALUATED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);

/// The runtime's messages, the first 50.
unsafe extern "C" fn message(kind: u32, text: *const u16) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    if text.is_null() || SAID.fetch_add(1, Relaxed) >= 50 {
        return;
    }
    let mut len = 0;
    // SAFETY: the runtime passes a terminated string, valid for the call.
    while unsafe { text.add(len).read() } != 0 {
        len += 1;
    }
    // SAFETY: `len` characters, read above.
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    let kind = if kind == 0 { "error" } else { "warning" };
    tracing::warn!(kind, "upscaler: the FidelityFX runtime says: {}", text.trim_end());
}

/// The version description in the chain of the title's creation, if it has
/// one.
fn title_version(desc: *const u8) -> Option<u32> {
    // SAFETY: the title's description, its header first.
    let mut next = unsafe { desc.cast::<Header>().read_unaligned() }.next;
    // (The title chains two: its console backend's and the version.)
    for _ in 0..8 {
        if next.is_null() {
            return None;
        }
        // SAFETY: a description of the title's chain.
        let header = unsafe { next.read_unaligned() };
        if header.kind == ffx::CREATE_UPSCALE_VERSION {
            // SAFETY: `ffxCreateContextDescUpscaleVersion`.
            return Some(unsafe { next.cast::<UpscaleVersion>().read_unaligned() }.version);
        }
        next = header.next;
    }
    None
}

/// What the title asks of the context it makes, read from its description:
/// its flags, sizes and version. A context another upscaler answers
/// ([`crate::xess`]) keeps it, for FSR to take its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Described {
    pub(crate) flags: u32,
    pub(crate) max_render: [u32; 2],
    pub(crate) max_upscale: [u32; 2],
    pub(crate) version: Option<u32>,
}

/// Reads the title's `ffxCreateContextDescUpscale`.
pub(crate) fn describe(desc: *const u8) -> Described {
    // SAFETY: the title's description of this type.
    let title = unsafe { desc.cast::<CreateUpscale>().read_unaligned() };
    Described {
        flags: title.flags,
        max_render: title.max_render,
        max_upscale: title.max_upscale,
        version: title_version(desc),
    }
}

/// The context the title asks for ([`describe`]) made on the PC runtime: its
/// flags and sizes, its version description, the host device's backend in
/// place of its console's, and a message callback of ours (the title gives
/// none). Returns the context and the runtime's result; a refused context
/// has no runtime, and its dispatches record nothing.
pub(crate) fn create(library: ffx::Library, title: &Described) -> (Context, u32) {
    let _zone = leonida_tracy::zone!("upscaler: FidelityFX context");
    let name = library.name();
    let refused = |why: &str, result: u32| {
        REFUSED.fetch_add(1, Relaxed);
        tracing::error!(
            result,
            "{name}: the title's upscaler context was not made: {why}; its dispatches record nothing and the output \
             keeps what it had"
        );
        (Context { runtime: None }, if result == ffx::OK { ffx::ERROR } else { result })
    };
    let Some(api) = ffx::api(library) else { return refused("no FidelityFX runtime", ffx::ERROR) };
    if ffx::device_removed() {
        return refused("the host device is removed", ffx::ERROR);
    }
    let Some(mut backend) = ffx::backend() else { return refused("no host device", ffx::ERROR) };
    let version = title.version;
    let mut version_desc = UpscaleVersion { header: Header::new(ffx::CREATE_UPSCALE_VERSION), version: version.unwrap_or(0) };
    let flags = if library == ffx::Library::Amd && without_auto_exposure() {
        title.flags & !AUTO_EXPOSURE
    } else {
        title.flags
    };
    // The providers AMD's runtime offers, for a fallback to FSR 3.1 where
    // its own pick is refused (DittoSR has one provider).
    let offered = if library == ffx::Library::Amd {
        ffx::versions(library, ffx::CREATE_UPSCALE)
    } else {
        Vec::new()
    };
    let mut context: ffx::Context = std::ptr::null_mut();
    // (What the context takes of the card is in no pool of the account:
    // the system's figures around its making say it.)
    let memory = |when| {
        if let Some(host) = crate::host::host() {
            host.log_video_memory(when);
        }
    };
    memory("right before the upscaler's FidelityFX context is made");
    let before = crate::host::host().and_then(|host| host.video_memory_groups());
    let mut result = ffx::ERROR;
    for pick in ffx::attempts(&offered, ffx::asked_version(&offered, "LEONIDA_FSR_VERSION")) {
        let mut over = ffx::OverrideVersion { header: Header::new(ffx::OVERRIDE_VERSION), version_id: pick.unwrap_or(0) };
        let mut after: *mut Header = if pick.is_some() { &mut over.header } else { std::ptr::null_mut() };
        if version.is_some() {
            version_desc.header.next = after;
            after = &mut version_desc.header;
        }
        backend.header.next = after;
        let mut create = CreateUpscale {
            header: Header { kind: ffx::CREATE_UPSCALE, next: &mut backend.header },
            flags,
            max_render: title.max_render,
            max_upscale: title.max_upscale,
            message: Some(message as Message),
        };
        context = std::ptr::null_mut();
        // SAFETY: the runtime's call with a chain of our descriptions, alive
        // for the call.
        result = unsafe { (api.create)(&mut context, &mut create.header, std::ptr::null()) };
        if result == ffx::OK && !context.is_null() {
            break;
        }
        tracing::warn!(result, version = ?pick, "{name}: the runtime refused this upscaler version");
    }
    memory("right after the upscaler's FidelityFX context is made");
    if result != ffx::OK || context.is_null() {
        return refused("the runtime refused it", result);
    }
    if let Some(host) = crate::host::host() {
        host.say_memory_taken(card_name(library).trim_start_matches("layer: "), before);
    }
    CREATED.fetch_add(1, Relaxed);
    let running = ffx::provider(library, &mut context);
    tracing::info!(
        flags = format_args!("{flags:#x}"),
        title_flags = format_args!("{:#x}", title.flags),
        auto_exposure = flags & AUTO_EXPOSURE != 0,
        pre_exposure = if library == ffx::Library::Amd {
            pre_exposure_override()
        } else {
            None
        },
        max_render = format_args!("{}x{}", title.max_render[0], title.max_render[1]),
        max_upscale = format_args!("{}x{}", title.max_upscale[0], title.max_upscale[1]),
        headers = version.map_or("none".to_owned(), |v| format!("{}.{}.{}", v >> 22, (v >> 12) & 0x3FF, v & 0xFFF)),
        runs = running.as_deref().unwrap_or("?"),
        "{name}: the title's upscaler context made"
    );
    *RUNNING[library as usize].lock().unwrap_or_else(|e| e.into_inner()) = running;
    let upscaler = Upscaler { handle: context, gap: false };
    (Context { runtime: Some(Arc::new(Runtime { library, context: Mutex::new(upscaler), denoiser: Mutex::new(None) })) }, ffx::OK)
}

/// `ffxQuery` on an FSR context: the jitter phase count, jitter offset and
/// memory queries passed to the runtime on its context, with no chain (each
/// is a header, plain values and out pointers into the title's memory).
/// None: not passed (no runtime context, or another query), for
/// [`crate::dlss::query`] to answer.
pub(crate) fn query(ctx: &Context, desc: *mut u8) -> Option<u32> {
    let runtime = ctx.runtime.as_ref()?;
    let api = ffx::api(runtime.library)?;
    // SAFETY: the title's description, its header first.
    let kind = unsafe { desc.cast::<Header>().read_unaligned() }.kind;
    let size = match kind {
        ffx::QUERY_UPSCALE_JITTER_PHASE_COUNT => 0x20,
        ffx::QUERY_UPSCALE_JITTER_OFFSET => 0x28,
        ffx::QUERY_UPSCALE_GPU_MEMORY => 0x18,
        _ => return None,
    };
    let mut copy = [0u64; 5];
    // SAFETY: the title's description of `size` bytes, into ours of 40.
    unsafe { std::ptr::copy_nonoverlapping(desc.cast_const(), copy.as_mut_ptr().cast::<u8>(), size) };
    copy[1] = 0;
    let mut context = runtime.context.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the runtime's context and a description of the type it names.
    Some(unsafe { (api.query)(&mut context.handle, copy.as_mut_ptr().cast()) })
}

fn once_failed(what: &str, result: u32) {
    FAILED.fetch_add(1, Relaxed);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::error!(
            what,
            result,
            "upscaler (FidelityFX): a call failed; the title's upscaled picture is not written (said once; counted)"
        );
    }
}

/// What the card's time in a dispatch of `library`'s upscaler goes under
/// (`crate::cardzones`).
pub(crate) fn card_name(library: ffx::Library) -> &'static str {
    match library {
        ffx::Library::Amd => "layer: FSR upscaling",
        ffx::Library::Ditto => "layer: DittoSR upscaling",
    }
}

/// `ffxDispatch` on an FSR context: the title's description recorded by the
/// runtime into the title's host list where the dispatch stands, with the
/// host list and host resources in place of the title's (each described as
/// the host texture is, the runtime's views being made of it), and the
/// layer's sharpening ([`crate::sharpen`]; the title asks none).
/// The seven slots of a dispatch made ready: each slot's host texture, the
/// transitions to undo after the dispatch (slot, legacy state before,
/// legacy state for the dispatch) and the state each slot is stated in.
pub(crate) struct Prepared<T> {
    pub(crate) host: [Option<T>; RESOURCE_COUNT],
    pub(crate) moved: Vec<(usize, u32, u32)>,
    stated: [u32; RESOURCE_COUNT],
}

/// Makes the slots ready, in an order that keeps the barriers sound:
/// - a resource of the title's own, stated in a state that does not hold
///   the runtime's use, is moved from that state before its host copy is
///   resolved ([`crate::list::uses`] then finds it where it is);
/// - an input that is a view the title placed in another texture's memory
///   in another format (`crate::resource::alias_of`) is resolved first: the
///   copy that brings it up to date writes its own texture, which no
///   barrier of the title's tracks and which rests in the common layout.
///   Only then is it moved, from common, and stated readable: the title's
///   state for it is the state of the texture it was placed in, not its
///   own, and moving it from that state named a layout it was not in;
/// - a resource the title names in two slots is moved once.
pub(crate) fn prepare_inputs<T>(
    named: [usize; RESOURCE_COUNT],
    title_states: [u32; RESOURCE_COUNT],
    is_alias: [bool; RESOURCE_COUNT],
    has_host_side: impl Fn(usize) -> bool,
    mut transition: impl FnMut(usize, u32, u32),
    mut resolve: impl FnMut(usize) -> Option<T>,
) -> Prepared<T> {
    let needs = |i: usize| if i == OUTPUT { ffx::STATE_UNORDERED_ACCESS } else { ffx::STATE_COMPUTE_READ };
    let mut host: [Option<T>; RESOURCE_COUNT] = std::array::from_fn(|_| None);
    let mut moved: Vec<(usize, u32, u32)> = Vec::new();
    let mut stated = title_states;
    for i in (0..RESOURCE_COUNT).filter(|&i| !is_alias[i]) {
        let need = needs(i);
        if has_host_side(i) && title_states[i] & need == 0 {
            let (from, to) = (ffx::legacy_state(title_states[i]), ffx::legacy_state(need));
            if !moved.iter().any(|&(j, _, _)| named[j] == named[i]) {
                transition(i, from, to);
                moved.push((i, from, to));
            }
            stated[i] = need;
        }
        host[i] = resolve(i);
    }
    for i in (0..RESOURCE_COUNT).filter(|&i| is_alias[i]) {
        host[i] = resolve(i);
        if host[i].is_some() {
            let need = needs(i);
            let to = ffx::legacy_state(need);
            if !moved.iter().any(|&(j, _, _)| named[j] == named[i]) {
                transition(i, 0, to);
                moved.push((i, 0, to));
            }
            stated[i] = need;
        }
    }
    Prepared { host, moved, stated }
}

pub(crate) fn dispatch(ctx: &Context, ctx_flags: u32, desc: *const u8, title_list: This) -> u32 {
    let _zone = leonida_tracy::zone!("upscaler: FSR dispatch");
    // SAFETY: the title's description of this type.
    let title = unsafe { desc.cast::<DispatchUpscale>().read_unaligned() };
    let Some(runtime) = ctx.runtime.clone() else {
        SKIPPED.fetch_add(1, Relaxed);
        return ffx::ERROR;
    };
    let Some(api) = ffx::api(runtime.library) else {
        runtime.missed();
        return ffx::ERROR;
    };
    let mut code = ffx::ERROR;
    let mut ran = false;
    // With AMD's denoiser ([`crate::regeneration`]) the G-buffer is found by the number of the upscale it comes ahead
    // of, as for ray reconstruction (`crate::dlss`).
    let denoised = (runtime.library == ffx::Library::Amd && crate::regeneration::watching()).then(|| {
        crate::list::notes::before_an_end();
        crate::rr::begin_upscale()
    });
    crate::list::with_state(title_list, |list, state| {
        ran = true;
        // Time the dispatch as its own zone in the `LEONIDA_CARD_TIMES` sums.
        crate::cardzones::own(list, "layer: upscaler (FSR)");
        let named = title.resources.map(|r| r.resource as This);
        // Each resource stated as the title states it, where that holds
        // the runtime's use; else moved for the dispatch ([`prepare_inputs`]).
        let legacy = legacy_inputs();
        let is_alias: [bool; RESOURCE_COUNT] = std::array::from_fn(|i| {
            !legacy && i != OUTPUT && crate::resource::alias_of(named[i]).is_some()
        });
        let prepared = prepare_inputs(
            named.map(|r| r as usize),
            title.resources.map(|r| r.state),
            is_alias,
            |i| !named[i].is_null() && crate::resource::host_side(named[i]).is_some(),
            |i, from, to| crate::barriers::title_transition(list, named[i] as usize, u32::MAX, from, to),
            |i| match i {
                OUTPUT => crate::dlss::output_resource(list, named[i]),
                _ => crate::dlss::input_resource(list, named[i]),
            },
        );
        let mut slots = [0; REQUIRED.len()];
        let missing = missing_slots(&prepared.host, &mut slots);
        let mut result = None;
        if missing.is_empty() {
            // With `LEONIDA_UPSCALER_CLEAN`, the colour and the motion
            // vectors without their broken texels, in copies of ours.
            let cleaned = match (prepared.host[0], prepared.host[2]) {
                (Some(colour), Some(vectors)) => {
                    crate::upscaler_clean::record(list, state, title_list, colour, vectors, title.render)
                }
                _ => Default::default(),
            };
            // With `LEONIDA_UPSCALER_FIREFLY_CLAMP`, the colour's lone
            // over-bright pixels clamped into a texture of ours (resting in
            // a shader-read state), given in its place.
            let clamped = cleaned
                .colour
                .as_ref()
                .or(prepared.host[0])
                .and_then(|colour| crate::firefly::record(list, state, colour, title.render))
                .or(cleaned.colour);
            let mut d = title;
            d.header.next = std::ptr::null_mut();
            let _direct = list.list.section();
            d.command_list = list.list.as_raw();
            for (i, resource) in d.resources.iter_mut().enumerate() {
                let ours = match i {
                    0 => clamped.as_ref(),
                    2 => cleaned.vectors.as_ref(),
                    _ => None,
                };
                *resource = match (ours, prepared.host[i]) {
                    (Some(ours), _) => ffx::resource(ours, ffx::STATE_COMPUTE_READ),
                    (None, Some(h)) => ffx::resource(h, prepared.stated[i]),
                    (None, None) => ffx::Resource::NONE,
                };
            }
            // With AMD's denoiser, the colour it cleaned in place of the title's.
            let mut denoiser = runtime.denoiser.lock().unwrap_or_else(|e| e.into_inner());
            let mut stage = crate::regeneration::Stage::of(&mut denoiser);
            let mut cleaned_by_it = false;
            if let (Some(stage), Some(upscale)) = (stage.as_deref_mut(), denoised) {
                let colour = clamped.as_ref().or(prepared.host[0]);
                let vectors = cleaned.vectors.as_ref().or(prepared.host[2]);
                if let (Some(colour), Some(depth), Some(vectors)) = (colour, prepared.host[1], vectors) {
                    let of_the_title = crate::regeneration::Dispatch {
                        pictures: [colour, depth, vectors],
                        render: title.render,
                        planes: title.planes,
                        fov: title.fov,
                        jitter: title.jitter,
                        vectors_scale: title.vectors_scale,
                        pre_exposure: title.pre_exposure,
                        reset: title.reset != 0,
                        exposure: prepared.host[3].is_some(),
                        flags: ctx_flags,
                        upscale,
                    };
                    if let Some(picture) = stage.record(list, &of_the_title) {
                        d.resources[0] = ffx::resource(&picture, ffx::STATE_COMPUTE_READ);
                        cleaned_by_it = true;
                    }
                }
            }
            d.pre_exposure = sound_pre_exposure(d.pre_exposure);
            crate::cardzones::own(list, card_name(runtime.library));
            let sharpness = crate::sharpen::strength();
            d.sharpen = u8::from(sharpness > 0.0);
            d.sharpness = sharpness;
            if runtime.library == ffx::Library::Amd {
                if let Some(pre_exposure) = pre_exposure_override() {
                    d.pre_exposure = pre_exposure;
                }
            }
            let mut context = runtime.context.lock().unwrap_or_else(|e| e.into_inner());
            let noted = list.list.upscales(card_name(runtime.library));
            result = Some(context.record(title.reset != 0, |handle, reset| {
                d.reset = u8::from(reset);
                // SAFETY: the runtime's context, an open host list and live
                // host resources.
                unsafe { (api.dispatch)(handle, &d.header) }
            }));
            list.list.upscaled(noted);
            if let Some(stage) = stage {
                match result {
                    Some((ffx::OK, _)) if cleaned_by_it => crate::regeneration::cleaned(),
                    Some((ffx::OK, _)) => {}
                    _ => stage.skipped(),
                }
            }
        } else {
            runtime.missed();
            SKIPPED.fetch_add(1, Relaxed);
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    missing = ?missing,
                    "upscaler (FidelityFX): a dispatch recorded nothing; a resource the title named (by its place: colour 0, depth 1, \
                     motion vectors 2, output 6) has no host copy, and the output keeps what it had (said once; counted)"
                );
            }
        }
        for &(i, from, to) in prepared.moved.iter().rev() {
            crate::barriers::title_transition(list, named[i] as usize, u32::MAX, to, from);
        }
        let Some((result, reset)) = result else { return };
        // The runtime left the list in a state of its own.
        state.after_foreign(list);
        // The list's run needs the context: destroyed only after it.
        list.hold(Box::new(runtime.clone()));
        if result != ffx::OK {
            once_failed("dispatching", result);
            crate::cardzones::own(list, crate::cardzones::AFTER_UPSCALER);
            return;
        }
        EVALUATED.fetch_add(1, Relaxed);
        code = ffx::OK;
        // The frame's depth, motion vectors and camera, for the frame
        // generated at its present.
        crate::dlssfg::dispatched(
            list,
            title_list,
            &crate::dlssfg::Dispatched {
                depth: named[1],
                vectors: named[2],
                render: title.render,
                upscale: title.upscale,
                vectors_scale: title.vectors_scale,
                jitter: title.jitter,
                reset,
                planes: title.planes,
                fov: title.fov,
                depth_inverted: ctx_flags & DEPTH_INVERTED != 0,
                vectors_jittered: ctx_flags & MV_JITTERED != 0,
                vectors_at_output: ctx_flags & DISPLAY_RESOLUTION_MV != 0,
            },
        );
        crate::cardzones::own(list, crate::cardzones::AFTER_UPSCALER);
    });
    if !ran {
        runtime.missed();
        SKIPPED.fetch_add(1, Relaxed);
    }
    code
}

/// The FSR part of the upscaler's report line (diagnostics builds).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) -> String {
    let per = |v: &AtomicU64| v.swap(0, Relaxed) as f64 / frames;
    format!(
        "FidelityFX (FSR, DittoSR) {:.2} dispatched, {:.2} failed, {:.2} with nothing recorded (no host list, resource or context); since \
         the start {} contexts made, {} destroyed, {} refused",
        per(&EVALUATED),
        per(&FAILED),
        per(&SKIPPED),
        CREATED.load(Relaxed),
        DESTROYED.load(Relaxed),
        REFUSED.load(Relaxed),
    )
}


#[cfg(test)]
mod tests {
    use super::{
        Mutex, OUTPUT, REQUIRED, RESOURCE_COUNT, Runtime, Upscaler, ffx, missing_slots, parse_on, parse_pre_exposure,
        parse_without_auto_exposure, prepare_inputs, sound_pre_exposure,
    };

    /// A runtime of no real context, never destroyed.
    fn test_runtime() -> std::mem::ManuallyDrop<Runtime> {
        std::mem::ManuallyDrop::new(Runtime {
            library: ffx::Library::Amd,
            context: Mutex::new(Upscaler { handle: std::ptr::null_mut(), gap: false }),
            denoiser: Mutex::new(None),
        })
    }

    /// One dispatch answering `result`: the reset it asked.
    fn step(runtime: &Runtime, requested: bool, result: u32) -> bool {
        let mut seen = None;
        let (code, reset) = runtime.context.lock().unwrap().record(requested, |_, flag| {
            seen = Some(flag);
            result
        });
        assert_eq!(code, result);
        assert_eq!(seen, Some(reset));
        reset
    }

    #[test]
    fn only_a_dispatch_that_ran_consumes_a_gap() {
        let a = test_runtime();
        let b = test_runtime();
        assert!(!step(&a, false, ffx::OK));
        a.missed();
        // Another context keeps its history.
        assert!(!step(&b, false, ffx::OK));
        assert!(step(&a, false, ffx::ERROR));
        assert!(step(&a, false, ffx::ERROR));
        assert!(step(&a, false, ffx::OK));
        assert!(!step(&a, false, ffx::OK));
        // A failure leaves a gap too.
        assert!(!step(&a, false, ffx::ERROR));
        assert!(step(&a, false, ffx::OK));
        assert!(step(&a, true, ffx::OK));
        assert!(!step(&a, false, ffx::OK));
    }

    #[test]
    fn a_failed_title_reset_is_asked_again_by_the_next_dispatch() {
        let ctx = test_runtime();
        assert!(step(&ctx, true, ffx::ERROR));
        assert!(step(&ctx, false, ffx::OK));
        assert!(!step(&ctx, false, ffx::OK));
    }

    #[test]
    fn pre_exposure_given_is_positive_and_finite() {
        assert_eq!(sound_pre_exposure(0.5), 0.5);
        assert_eq!(sound_pre_exposure(0.0), 1.0);
        assert_eq!(sound_pre_exposure(-2.0), 1.0);
        assert_eq!(sound_pre_exposure(f32::NAN), 1.0);
        assert_eq!(sound_pre_exposure(f32::INFINITY), 1.0);
    }

    #[test]
    fn switches_turn_on_only_when_asked() {
        assert!(!parse_on(None));
        assert!(!parse_on(Some("0")));
        assert!(parse_on(Some(" 1 ")));
        assert!(parse_on(Some("ON")));
    }

    #[test]
    fn aliased_inputs_are_resolved_then_moved_from_common() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Event {
            Move(usize, u32, u32),
            Resolve(usize),
        }
        use Event::*;
        let named = [10, 11, 12, 0, 14, 15, 16];
        // 0: aliased colour stated render target; 1: depth already
        // readable; 2: vectors in unordered access; 3: no exposure; 4:
        // aliased reactive mask stated readable; 5: aliased mask with no
        // host copy; 6: output stated render target.
        let states = [1 << 8, ffx::STATE_COMPUTE_READ, ffx::STATE_UNORDERED_ACCESS, 0, ffx::STATE_COMPUTE_READ, 1 << 8, 1 << 8];
        let aliases = [true, false, false, false, true, true, false];
        let events = std::cell::RefCell::new(Vec::new());
        let prepared = prepare_inputs(
            named,
            states,
            aliases,
            |i| named[i] != 0 && i != 5,
            |i, from, to| events.borrow_mut().push(Move(i, from, to)),
            |i| {
                events.borrow_mut().push(Resolve(i));
                (named[i] != 0 && i != 5).then_some(named[i])
            },
        );
        assert_eq!(
            events.into_inner(),
            vec![
                Resolve(1),
                Move(2, 0x8, 0x40),
                Resolve(2),
                Resolve(3),
                Move(OUTPUT, 0x4, 0x8),
                Resolve(OUTPUT),
                Resolve(0),
                Move(0, 0, 0x40),
                Resolve(4),
                Move(4, 0, 0x40),
                Resolve(5),
            ]
        );
        assert_eq!(prepared.moved, vec![(2, 0x8, 0x40), (OUTPUT, 0x4, 0x8), (0, 0, 0x40), (4, 0, 0x40)]);
        for i in [0, 1, 2, 4] {
            assert_eq!(prepared.stated[i], ffx::STATE_COMPUTE_READ, "slot {i}");
        }
        assert_eq!(prepared.stated[5], 1 << 8);
        assert_eq!(prepared.stated[OUTPUT], ffx::STATE_UNORDERED_ACCESS);
    }

    #[test]
    fn a_resource_named_twice_is_moved_once() {
        let named = [20, 20, 30, 30, 0, 0, 40];
        let states = [1 << 8, 1 << 8, 1 << 8, 1 << 8, 0, 0, ffx::STATE_UNORDERED_ACCESS];
        let aliases = [false, false, true, true, false, false, false];
        let mut moves = Vec::new();
        let prepared = prepare_inputs(
            named,
            states,
            aliases,
            |i| named[i] != 0,
            |i, from, to| moves.push((i, from, to)),
            |i| (named[i] != 0).then_some(named[i]),
        );
        assert_eq!(moves, vec![(0, 0x4, 0x40), (2, 0, 0x40)]);
        assert_eq!(prepared.moved, moves);
        for i in 0..4 {
            assert_eq!(prepared.stated[i], ffx::STATE_COMPUTE_READ, "slot {i}");
        }
    }

    #[test]
    fn missing_slots_report_only_absent_required_resources_in_dispatch_order() {
        let mut slots = [0; REQUIRED.len()];
        for mask in 0u8..128 {
            let host: [_; RESOURCE_COUNT] = std::array::from_fn(|i| (mask & (1 << i) != 0).then_some(()));
            let expected: Vec<_> = [0, 1, 2, 6].into_iter().filter(|&i| host[i].is_none()).collect();
            assert_eq!(missing_slots(&host, &mut slots), expected, "presence mask {mask:#09b}");
        }
    }

    #[test]
    fn auto_exposure_override_only_disables_explicitly() {
        assert!(!parse_without_auto_exposure(None));
        assert!(!parse_without_auto_exposure(Some("1")));
        assert!(!parse_without_auto_exposure(Some("on")));
        assert!(!parse_without_auto_exposure(Some(" true ")));
        assert!(parse_without_auto_exposure(Some("0")));
        assert!(parse_without_auto_exposure(Some(" off ")));
        assert!(parse_without_auto_exposure(Some("FALSE")));
        assert!(parse_without_auto_exposure(Some("no")));
    }

    #[test]
    fn pre_exposure_override_accepts_only_positive_finite_floats() {
        assert_eq!(parse_pre_exposure(None), None);
        assert_eq!(parse_pre_exposure(Some("0.25")), Some(0.25));
        assert_eq!(parse_pre_exposure(Some(" 1.0 ")), Some(1.0));
        assert_eq!(parse_pre_exposure(Some("0")), None);
        assert_eq!(parse_pre_exposure(Some("-0.25")), None);
        assert_eq!(parse_pre_exposure(Some("NaN")), None);
        assert_eq!(parse_pre_exposure(Some("inf")), None);
        assert_eq!(parse_pre_exposure(Some("invalid")), None);
    }
}
