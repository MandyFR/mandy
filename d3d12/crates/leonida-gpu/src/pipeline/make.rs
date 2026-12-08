//! Host pipelines are made by workers, not by the title thread that first
//! records a draw with them. Translating a shader and the host driver's
//! compile take from milliseconds to seconds each (structurisation of the
//! biggest compute programs ~0.4 s, some driver compiles 3.4 s), and
//! the title's first world frame wants over 1,200 new pipelines: made
//! on its recording threads, that frame took more than 30 s and the
//! title's GPU watchdog ended the run (decision 0007, "Pipelines made off
//! the title's threads").
//!
//! A first use queues the pipeline and waits for it within a budget per
//! frame, so the cheap ones (menus, one-off passes such as a colour-grading
//! bake) are there at once as before; past the budget a draw or dispatch
//! whose pipeline is not ready is dropped, as an untranslated one is. The
//! budget is one for all the title's recording threads, and waits that
//! overlap count once ([`deadline_on`]).
//!
//! The default budget is half a second per title frame. A pass the title
//! runs only once and whose pipeline takes longer is lost. Passes over the
//! screen (no vertex input, no depth) have workers and a longer budget of
//! their own ([`screen_budget`]): the title fills its lighting tables with
//! such draws once, at the world's first frame, and behind a world's worth of
//! pipelines they were dropped; that run had no lamps and no diffuse light to
//! its end (run textures-d2, the first after a new translation; Belobug
//! 18e57db8 found the same).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::Shader;
use super::guard;
use super::host::{GraphicsState, HostPipeline, TargetFormats};

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Box<GraphicsState>>,
    queue_state: AtomicU8,
    /// Taken by a worker from [`Queue::slow`].
    was_slow: AtomicBool,
    made: OnceLock<Option<HostPipeline>>,
    /// Who is building it: 0 none, a guarded worker's slot plus one
    /// ([`guard::claim`]), else `usize::MAX` for any other thread. The atomic
    /// is the claim itself, so the guard can give a parked worker's back
    /// without taking a lock.
    claim: AtomicUsize,
    /// Signalled when a build ends. Never held while `build` runs: the
    /// builder takes it only afterwards, to wake the waiters, so the guard
    /// can wake them from a build that crashed.
    built: (Mutex<()>, Condvar),
    /// What identifies it across runs (shader containers and state), and
    /// whether a draw or dispatch has requested it yet.
    key: String,
    used: AtomicBool,
    /// A pass over the screen ([`GraphicsState::screen_pass`]) or a confirmed
    /// opening-scene / bake producer that must never sit behind cold RT shaders.
    screen: bool,
    /// Confirmed first-scene / bake producer prepared early even on a cold cache.
    scene_input: bool,
    /// Why this pipeline is intentionally skipped (e.g. RT resolve without BVH).
    left_out: Option<&'static str>,
    /// LOCAL: how long draws have waited for it so far, counted once over
    /// the threads that waited for it together ([`wait_once`]).
    waits: Mutex<Waited>,
    /// LOCAL (fxceless a35c557393): the formats its state declares (zeros
    /// without a graphics state), and the same shaders and state for other
    /// formats bound at a draw ([`for_formats`]): a chain, one link per set.
    pub(crate) formats: TargetFormats,
    variant: OnceLock<Arc<Pending>>,
    /// Its shaders without the state ([`family_of`]): the title's pipelines of
    /// one family differ only in their state ([`warm_siblings`]).
    family: u64,
    /// Queued ahead as a sibling ([`warm_siblings`]), and taken by a worker
    /// from the siblings' list ([`Queue::siblings`]).
    sibling: AtomicBool,
    was_sibling: AtomicBool,
    /// The worker thread making it now (its Windows thread id, and `1 << 32`
    /// for a worker of passes over the screen alone; 0: none), and how many
    /// draws are waiting for it this moment ([`boost`]).
    maker: AtomicU64,
    waiters: AtomicU32,
    /// Made ahead of any ask
    /// and let go ([`Pending::lets_go`]); its blob is in the library, a first draw makes it again from there.
    warmed: AtomicBool,
    /// Started by the precompilation of the whole book ([`precompile`]); counted once when it is made.
    bulk: AtomicBool,
    /// Made on a thread that needs the host pipeline now ([`now`]): never let go.
    needed: AtomicBool,
    /// A draw or dispatch with it was already dropped because it was not made in time: the
    /// next ones wait for it within the frame's bound of [`compute_waits_most`] whatever their
    /// kind or the ordinary budget ([`ready`]), so a draw made once (a lookup table, a bake)
    /// is lost at most once, not for the whole scene. `LEONIDA_PIPELINE_DROPPED_ONCE_OFF=1`:
    /// dropped as often as the budget runs out, as before.
    dropped_once: AtomicBool,
}

fn named(shaders: &[Arc<Shader>], name: &[u8]) -> bool {
    shaders
        .iter()
        .any(|s| s.stage == "compute" && s.container.windows(name.len()).any(|w| w == name))
}

fn left_out(shaders: &[Arc<Shader>]) -> Option<&'static str> {
    static SKIP_RT_RESOLVE: OnceLock<bool> = OnceLock::new();
    let skip_rt = *SKIP_RT_RESOLVE.get_or_init(|| {
        // (hardware ray tracing, `LEONIDA_HW_RT`, has real structures too)
        let builder = std::env::var_os("LEONIDA_BVH_BUILDER").is_some_and(|v| v == "1") || crate::hwrt::active();
        if builder {
            return false;
        }
        // Without BVH, ~1,000 CS_RaytracingResolve shaders shade no hits while
        // clogging the cold compiler queue; skip unless LEONIDA_RT_RESOLVE=1.
        std::env::var_os("LEONIDA_RT_RESOLVE").is_none_or(|v| v == "0")
    });
    if skip_rt && named(shaders, b"CS_RaytracingResolve") {
        return Some("shades ray-tracing hits without BVH, left out");
    }
    static SKIP_ACTIVATE_RAYS: OnceLock<bool> = OnceLock::new();
    let skip_activate = *SKIP_ACTIVATE_RAYS.get_or_init(|| {
        let builder = std::env::var_os("LEONIDA_BVH_BUILDER").is_some_and(|v| v == "1") || crate::hwrt::active();
        if builder {
            return std::env::var_os("LEONIDA_ACTIVATE_RAYS").is_some_and(|v| v == "0");
        }
        std::env::var_os("LEONIDA_ACTIVATE_RAYS").is_none_or(|v| v == "0")
    });
    if skip_activate && named(shaders, b"CS_ScreenProbes_ActivateRays") {
        return Some("ray activation shader without BVH, left out");
    }
    if skip_rt_shadow() && RT_SHADOW_NAMES.iter().any(|name| named(shaders, name)) {
        return Some("traces shadows without BVH, left out (LEONIDA_SKIP_RT_SHADOW=1)");
    }
    if shaders.iter().any(|s| s.hash == AMD_GLASS_PREPASS) && amd_glass_prepass_left_out() {
        return Some("breakable glass alpha prepass on an AMD card (AMD's compiler crashes building it), left out (LEONIDA_AMD_GLASS_PREPASS=1 keeps it)");
    }
    None
}

/// The breakable glass's alpha prepass pixel shader (`BreakableGlass_AlphaPrepass`, with vertex
/// `4afb138ba2e54313`). AMD's driver shader compiler faulted building its pipeline at start, about
/// a minute into loading, in every AMD crash report of Darner's v2026.12.03.01 that named a
/// pipeline (8 logs: RX 9060 XT, RX 7900 XTX and others, drivers 26.6.2 and 26.10.44,
/// `amdxc64.dll`+0xd7d464/+0xd7d274/+0xcde82c), with the loss guard on or off; both shaders
/// translate byte for byte as in the build before. A crash in the driver's compiler, not a
/// shader the translator rejects: on AMD cards the pipeline is left out, the breakable glass's
/// prepass is not drawn, and `LEONIDA_AMD_GLASS_PREPASS=1` keeps it. Other cards build it as
/// before.
///
/// From TrustNo1/Darner 8796899ef (trustno1-coder), GPL-3.0-or-later (there `darner play` adds
/// the hash to its leave-out list on AMD cards).
const AMD_GLASS_PREPASS: &str = "cad3ecfdcdcf2a7d";

/// PCI vendor ID of AMD's cards.
const AMD: u32 = 0x1002;

/// Whether the glass prepass ([`AMD_GLASS_PREPASS`]) is left out on this run: on an AMD card,
/// unless `LEONIDA_AMD_GLASS_PREPASS=1`. Asked once, and only when a pipeline names that shader.
fn amd_glass_prepass_left_out() -> bool {
    static LEFT_OUT: OnceLock<bool> = OnceLock::new();
    *LEFT_OUT.get_or_init(|| {
        glass_prepass_left_out(std::env::var_os("LEONIDA_AMD_GLASS_PREPASS").as_deref(), || {
            crate::host::host().and_then(|h| h.adapter_vendor_id())
        })
    })
}

/// [`amd_glass_prepass_left_out`] without the environment and the card: `keep` is
/// `LEONIDA_AMD_GLASS_PREPASS`, `vendor` reads the host adapter's PCI vendor (not read when
/// `keep` is `1`).
fn glass_prepass_left_out(keep: Option<&std::ffi::OsStr>, vendor: impl FnOnce() -> Option<u32>) -> bool {
    keep.is_none_or(|v| v != "1") && vendor() == Some(AMD)
}

/// The entry points of the compute programs that trace the shadows of the
/// screen tiles the title marks for rays (the edges of the cascades' shadows,
/// hair): the sun's and the local lights'.
const RT_SHADOW_NAMES: [&[u8]; 3] = [b"CS_GenerateShadowMasks_Raytraced", b"CS_RTShadowTrace", b"CS_RaytraceShadows"];

/// Whether the traced shadow passes ([`RT_SHADOW_NAMES`]) are left out
/// (`LEONIDA_SKIP_RT_SHADOW=1`; off by default: they run, as before). Never
/// with the builder (`LEONIDA_BVH_BUILDER=1`), whose rays have something to
/// hit.
///
/// With every ray a miss (`LEONIDA_BVH_MISS=1`) the tiles they trace come out
/// lit: in the fork, stair-stepped sun patches on walls and clothes and hair
/// glowing in the sun. Left out, those tiles keep what their targets held.
/// The fork measured no frame rate from it (prison walk, RTX 4060 Ti, Series
/// S: 21.9 fps against 22.6) and keeps it opt-in, so it is opt-in here: a
/// switch for telling these passes' part in a picture fault from that of the
/// 1,000 `CS_RaytracingResolve` programs, which `scripts/rt_off_hashes.txt`
/// only leaves out together with them.
///
/// The names are 24 of the compute programs one run had made (its
/// `known-shaders.bin`, 2026-11-27). That list holds 21 of them and 13 these
/// names do not (the twelve `CS_RTDistantShadow*` and
/// `CS_SetRTShadowsIndirectArgs`), and lacks `CS_GenerateShadowMasks_Raytraced`
/// and the two `CS_RaytraceShadows_*`.
///
/// From edsuuu/VI-BR-PORT a04f601 (edsuuu), GPL-3.0.
fn skip_rt_shadow() -> bool {
    static SKIP: OnceLock<bool> = OnceLock::new();
    *SKIP.get_or_init(|| {
        std::env::var_os("LEONIDA_SKIP_RT_SHADOW").is_some_and(|v| v == "1")
            && std::env::var_os("LEONIDA_BVH_BUILDER").is_none_or(|v| v != "1")
            && !crate::hwrt::active()
    })
}

/// Confirmed first-scene producers. Prepare these at creation even on a cold
/// launch so cutscene lighting, tiling, and bakes never miss their first frame.
fn scene_input(shaders: &[Arc<Shader>]) -> bool {
    shaders.iter().any(|s| {
        matches!(
            s.hash.as_str(),
            "970c4fbb3b017c0e"
                | "068c90badc86f1fd"
                | "e4a7e088c7780ce8"
                | "ebe4e53f031f5249"
                | "2cc4c197ee29e291"
                | "369cbe906ea72764"
        ) || crate::draw::BAKE_PIXEL_SHADERS.contains(&s.hash.as_str())
    })
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Box<GraphicsState>>) -> Pending {
        let mut key = blake3::Hasher::new();
        for s in &shaders {
            key.update(s.stage.as_bytes());
            key.update(s.hash.as_bytes());
            // A masked twin (`Shader::masked`) has the title shader's hash: its form tells them
            // apart (the plain key stays as it was).
            if let Some(mask) = s.mask {
                key.update(b"masked");
                key.update(&mask.position_row.map_or(u64::MAX, u64::from).to_le_bytes());
            }
        }
        // (A hash per creation: only when the siblings are wanted.)
        let family = if siblings_most() > 0 { family_of(&key) } else { 0 };
        key.update(graphics.as_ref().map(|g| g.describe()).unwrap_or_default().as_bytes());
        let scene_input = scene_input(&shaders);
        let screen = (graphics.as_ref().is_some_and(|g| g.screen_pass())
            && shaders.iter().all(|s| s.stage != "mesh"))
            || scene_input;
        let left_out = left_out(&shaders);
        Pending {
            screen,
            scene_input,
            left_out,
            formats: graphics.as_ref().map_or([0; 9], |g| g.formats()),
            variant: OnceLock::new(),
            family,
            sibling: AtomicBool::new(false),
            was_sibling: AtomicBool::new(false),
            maker: AtomicU64::new(0),
            waiters: AtomicU32::new(0),
            warmed: AtomicBool::new(false),
            bulk: AtomicBool::new(false),
            needed: AtomicBool::new(false),
            dropped_once: AtomicBool::new(false),
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            was_slow: AtomicBool::new(false),
            made: OnceLock::new(),
            claim: AtomicUsize::new(0),
            built: (Mutex::new(()), Condvar::new()),
            key: key.finalize().to_hex()[..32].to_owned(),
            used: AtomicBool::new(false),
            waits: Mutex::new(Waited::new()),
        }
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    /// Whether a pass over the screen is queued in the screen list when the
    /// title creates it ([`screen_early`]), not only once a draw asks for it.
    fn queues_early_as_screen(&self) -> bool {
        self.screen && screens_first() && screen_early()
    }

    fn make(&self) {
        let before = self.made.get().is_some();
        self.make_with(|| {
            let began = Instant::now();
            let made = super::library::making_title(&self.key, || {
                HostPipeline::new(&self.shaders, self.graphics.as_deref())
            });
            // (A pipeline passed over makes nothing: no time to note.)
            if !super::library::naming() {
                super::library::note_time(&self.key, began.elapsed().as_millis() as u64);
                // In the game: a draw asked for it and no precompilation made it (`LEONIDA_PIPELINE_TAGS`).
                let in_game = self.used.load(Ordering::Relaxed) && !self.bulk.load(Ordering::Relaxed) && !precompiling();
                super::tags::note_compiled(&self.key, began, in_game);
            }
            made
        });
        if self.bulk.swap(false, Ordering::Relaxed) {
            PRECOMPILED.fetch_add(1, Ordering::Relaxed);
        }
        // Made here and now in the game: one the title never created is learned for the next precompile. In the
        // game only two kinds are made that are no title creation (the book has every one of those): the title's
        // pipeline made again for the formats bound at a draw ([`variant`]) and a masked twin
        // (`super::host_pipeline_masked`, which may be made for other formats too). The mesh-as-compute fallback
        // and the static-sampler forms are made inside a title pipeline's own making, which `leonida warm`
        // repeats; our own fixed pipelines (composition, indirect, ray tracing helpers) do not go through the
        // pipeline blobs or the library at all.
        if !before
            && super::known::learn_on()
            && self.made.get().is_some_and(Option::is_some)
            && super::known::learn(&self.key, &self.shaders, self.graphics.as_deref())
        {
            let masked = self.shaders.iter().any(|s| s.mask.is_some());
            (if masked { &LEARNED_MASKED } else { &LEARNED_FORMATS }).fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether a graphics pipeline just made, with its blob in the library, is let go instead of kept
    /// ([`let_go_warmed`]): nothing has asked for it, it is not on the early list, not a sibling made ahead for
    /// the draws about to come, and no thread waits for it. Decided under the queue's lock, where a first ask
    /// queues it ([`start`]); when it is, the pipeline stands as not queued again, and a later ask makes it from
    /// the library.
    ///
    /// With `LEONIDA_PIPELINE_RELEASE` (on unless `0`, [`release_on`]) one on the early list is let go too, as every graphics
    /// pipeline nothing has asked for yet: its blob makes it again in milliseconds when a draw does.
    fn lets_go(&self) -> bool {
        if self.used.load(Ordering::Relaxed)
            || self.needed.load(Ordering::Relaxed)
            || self.sibling.load(Ordering::Relaxed)
            || self.scene_input
            || self.waiters.load(Ordering::SeqCst) > 0
            || (!release_on() && super::library::listed(&self.key))
        {
            return false;
        }
        let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        if self.used.load(Ordering::Relaxed) {
            return false;
        }
        // (A request queued meanwhile is kept: it is waited for.)
        if matches!(self.queue_state.load(Ordering::Relaxed), REQUESTED | AWAITED) {
            return false;
        }
        self.warmed.store(true, Ordering::Relaxed);
        self.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
        true
    }

    /// [`Pending::make`] by `build`. A build that panics (a shader the
    /// translator trips over) is a pipeline refused: the entry is complete,
    /// its waiters are woken and the worker goes on to the next one. Before,
    /// the panic ended the worker's thread with the entry never made: every
    /// draw with it waited out its budget, and with each such pipeline one
    /// worker fewer made the others. `LEONIDA_PIPELINE_PANIC_CATCH=0`: the
    /// panic goes on, as before.
    ///
    /// A pipeline the driver's compiler crashed on in an earlier run is
    /// listed in `warm-bad.txt` and is not built again ([`super::guard`]).
    ///
    /// One thread builds one pipeline: it claims it ([`Pending::claim`]) and
    /// the others wait for the build to end ([`Pending::built`]). Not through
    /// `OnceLock::get_or_init`: a worker the driver's compiler crashed under
    /// would be asleep inside it for good, and everyone else asking would
    /// wait for it forever ([`super::guard`]).
    ///
    /// From aki-gta6/aki-runtime d9d1341 (Aki-Developer; their port of
    /// fxceless/victory-fork 46da5ee, pull request 1353), GPL-3.0.
    ///
    /// With `LEONIDA_PIPELINE_RELEASE` (on unless `0`, [`release_on`]) a graphics pipeline nothing has asked for whose blob
    /// is kept already is not made at all (`super::library::unless_kept`, a look at the disk): it stands as let
    /// go, and the first draw with it makes it from that blob. One asked for meanwhile is made after all.
    fn make_with(&self, build: impl Fn() -> Option<HostPipeline>) {
        static CATCH: OnceLock<bool> = OnceLock::new();
        let catch = *CATCH.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_PANIC_CATCH").is_none_or(|v| v != "0"));
        let me = guard::claim();
        loop {
            if self.made.get().is_some() {
                break;
            }
            if self.claim.compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                // (Dropped when this block ends: the claim goes back and the
                // waiters wake, also if the build unwinds.)
                let _claim = Claim { p: self, me };
                let graphics = self.graphics.is_some() && !self.shaders.is_empty();
                let releasing = graphics && release_on();
                let release = graphics && (let_go_warmed() || releasing);
                // Let go before and asked for since: this build makes it again ([`note_again`]).
                let again = graphics && self.warmed.load(Ordering::Relaxed);
                if release {
                    // (Clears what an earlier pipeline on this thread left.)
                    let _ = super::library::take_last_kept();
                }
                let _ = super::library::take_last_came();
                let began = Instant::now();
                let run = || {
                    if !catch {
                        build()
                    } else {
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(&build)) {
                            Ok(pipeline) => pipeline,
                            Err(_) => {
                                tracing::warn!(shaders = ?self.shaders, "a host pipeline's build panicked: it counts as refused");
                                None
                            }
                        }
                    }
                };
                let made = if guard::bad_key(&self.key) {
                    tracing::warn!(
                        pipeline = %self.key,
                        shaders = ?self.shaders,
                        "not made: the driver's compiler crashed on it before"
                    );
                    None
                } else if releasing && !again && !self.used.load(Ordering::Relaxed) {
                    let (made, passed) = super::library::unless_kept(run);
                    if passed {
                        let _ = super::library::take_last_kept();
                        if self.lets_go() {
                            PASSED_OVER.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                        // (Asked for meanwhile: made after all, from its blob.)
                        run()
                    } else {
                        made
                    }
                } else {
                    run()
                };
                if again && made.is_some() {
                    note_again(super::library::take_last_came(), began.elapsed());
                }
                if release && made.is_some() && super::library::take_last_kept() && self.lets_go() {
                    LET_GO.fetch_add(1, Ordering::Relaxed);
                    drop(made);
                    break;
                }
                if release && made.is_some() {
                    KEPT_GRAPHICS.fetch_add(1, Ordering::Relaxed);
                }
                let _ = self.made.set(made);
                break;
            }
            // Another thread is building it: wait until that build ends
            // (made, or its claim given back), then look again.
            let (lock, done) = &self.built;
            let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
            while self.made.get().is_none() && self.claim.load(Ordering::Acquire) != 0 {
                // (A timeout only matters if the wake is missed: a claim
                // given back by the guard is not waited for under a lock.)
                held = done.wait_timeout(held, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
        notify_done();
    }

    /// Gives up the claim the worker at `slot` holds, if it still holds it:
    /// the atomic, and the waiters' wake. Whether it did. The guard's watcher
    /// releases a worker its handler parked with this: it does not wait for
    /// any lock the parked thread could hold (the only lock is tried, and a
    /// missed wake is covered by the waiters' timeout).
    fn release_claim(&self, slot: usize) -> bool {
        if self.claim.compare_exchange(slot + 1, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        if let Ok(_held) = self.built.0.try_lock() {
            self.built.1.notify_all();
        }
        true
    }

    /// Wakes those waiting for this pipeline's build to end.
    fn notify_built(&self) {
        let (lock, done) = &self.built;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        done.notify_all();
    }
}

/// A build of `p` this thread claimed: dropped when the build ends, giving
/// the claim back and waking those waiting for it. It runs too if the build
/// unwinds (`LEONIDA_PIPELINE_PANIC_CATCH=0`), so that a later caller can try.
struct Claim<'a> {
    p: &'a Pending,
    me: usize,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        if self.p.claim.compare_exchange(self.me, 0, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            self.p.notify_built();
        }
    }
}

/// Why a pipeline has no host pipeline (diagnostics): its shaders that do
/// not translate, else "refused" or "being made"; `None` if it has one.
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    match p.made.get() {
        Some(Some(_)) => None,
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

/// Why a pipeline has no host pipeline, for the drop counters
/// (`crate::drops`). From aki-gta6/aki-runtime d9d1341 (Aki-Developer).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Gone {
    /// Left out on purpose (`left_out`).
    LeftOut,
    /// Not made yet (queued or compiling), or, for a draw into formats other
    /// than the title's, the pipeline made again for them is not.
    Making,
    /// Made, and there is none: a shader does not translate or the host
    /// refused it.
    Refused,
}

pub(crate) fn gone(p: &Pending) -> Gone {
    if p.left_out.is_some() {
        Gone::LeftOut
    } else if matches!(p.made.get(), Some(None)) {
        Gone::Refused
    } else {
        Gone::Making
    }
}

/// The hashes of the shaders `p` is made of.
pub(crate) fn hashes(p: &Pending) -> String {
    let hashes: Vec<&str> = p.shaders.iter().map(|s| s.hash.as_str()).collect();
    hashes.join("+")
}

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Wakes those waiting for any pipeline's build ([`DONE`]).
fn notify_done() {
    let (lock, done) = &DONE;
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    done.notify_all();
}

/// Waiting allowed per title frame, over all threads.
fn wait_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = std::env::var("LEONIDA_PIPELINE_WAIT_MS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(500);
        tracing::info!(millis, "host pipeline wait budget per frame");
        Duration::from_millis(millis)
    })
}

/// As [`wait_budget`], for passes over the screen (`LEONIDA_SCREEN_WAIT_MS`,
/// 10 s; 0: like the others). Below the title's 30 s watchdog.
fn screen_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = std::env::var("LEONIDA_SCREEN_WAIT_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(10_000);
        Duration::from_millis(millis)
    })
}

/// Whether passes over the screen go before the others.
fn screens_first() -> bool {
    !screen_budget().is_zero()
}

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// Pipelines made again for the formats bound at a draw, since the start.
static VARIANTS: AtomicU64 = AtomicU64::new(0);

/// Whether a draw into views of other formats than its pipeline declares
/// gets a host pipeline for those formats ([`for_formats`]); on unless
/// `LEONIDA_TARGET_VARIANTS=0`.
fn variants_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_TARGET_VARIANTS").is_none_or(|v| v != "0"))
}

/// The host pipeline for a draw with `p` into views of the formats `bound`
/// that `p` does not declare: that of the same shaders and state for those
/// formats, queued and waited for like the title's own.
#[cold]
pub(crate) fn for_formats<'a>(p: &'a Arc<Pending>, bound: &TargetFormats) -> Option<&'a HostPipeline> {
    match p.graphics.as_deref() {
        Some(g) if variants_on() => ready(variant(p, g, &super::host::formats_for(&p.formats, bound))),
        _ => ready(p),
    }
}

/// The pipeline of `p`'s shaders and state `g` for the formats `bound`:
/// found in the chain from `p`, or added to it (logged once per set).
fn variant<'a>(p: &'a Arc<Pending>, g: &GraphicsState, bound: &TargetFormats) -> &'a Arc<Pending> {
    let mut at = p;
    for _ in 0..64 {
        let next = at.variant.get_or_init(|| {
            let so_far = VARIANTS.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::info!(
                pipeline = %hashes(p),
                declared = ?p.formats,
                bound = ?bound,
                so_far,
                "a pipeline is made again for the render target formats bound at its draw (LEONIDA_TARGET_VARIANTS=0: the draw goes out with the title's pipeline)"
            );
            Arc::new(Pending::new(p.shaders.clone(), Some(Box::new(g.with_formats(bound)))))
        });
        if next.formats == *bound {
            return next;
        }
        at = next;
    }
    p
}

/// The pipeline with a pixel shader for the console's sample mask (`super::host_pipeline_masked`)
/// for the bound targets. Finish its first build before recording the draw. Rendering with the
/// ordinary pipeline while the twin compiles lets both fading levels write the same pixels.
pub(crate) fn masked_for<'a>(p: &'a Arc<Pending>, bound: &TargetFormats) -> Option<&'a HostPipeline> {
    let p = match p.graphics.as_deref() {
        Some(g) if variants_on() && p.formats != *bound && super::host::formats_differ(&p.formats, bound) => {
            variant(p, g, &super::host::formats_for(&p.formats, bound))
        }
        _ => p,
    };
    if p.left_out.is_some() {
        return None;
    }
    note_use(p);
    if p.made.get().is_none() {
        p.make();
    }
    p.made.get()?.as_ref()
}

fn note_use(p: &Arc<Pending>) {
    if !p.used.load(Ordering::Relaxed) && !p.used.swap(true, Ordering::Relaxed) {
        first_use(p);
    }
}

/// A draw or dispatch asked for `p` for the first time: noted for the next
/// launch's early list, and, when it is new to that list and not made yet,
/// its siblings are queued ahead ([`warm_siblings`]).
fn first_use(p: &Arc<Pending>) {
    if p.sibling.load(Ordering::Relaxed) {
        SIBLINGS_ASKED.fetch_add(1, Ordering::Relaxed);
        if p.made.get().is_some() {
            SIBLINGS_READY.fetch_add(1, Ordering::Relaxed);
        }
    }
    super::tags::note_drawn(&p.key);
    if super::library::note_used(&p.key) && p.made.get().is_none() {
        warm_siblings(p);
    }
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    if p.left_out.is_some() {
        return None;
    }
    // A still-pending pipeline was requested by the title too. Prewarm it
    // on the next launch, even if this run never got to use it.
    note_use(p);
    if p.made.get().is_none() {
        start(p, REQUESTED);
        let frame = crate::frame::current();
        let again = dropped_once_on() && p.dropped_once.load(Ordering::Relaxed);
        // (The switch and the kind first: `compute_left` takes a global lock.)
        if let Some(left) = (again || p.graphics.is_none() && compute_waits()).then(|| compute_left(frame)).flatten() {
            wait_for_compute(p, frame, left);
        } else {
            wait(p, frame);
        }
        if p.made.get().is_none() && dropped_once_on() {
            p.dropped_once.store(true, Ordering::Relaxed);
        }
    }
    p.made.get()?.as_ref()
}

/// `LEONIDA_PIPELINE_COMPUTE_WAIT=1` (off by default): a dispatch waits for
/// the worker making its compute pipeline, whatever the frame's budget
/// ([`wait_budget`]), but for at most what is left of
/// `LEONIDA_PIPELINE_COMPUTE_WAIT_MS` (3000) of waiting in that frame; it
/// never builds the pipeline on its own thread. Past that bound the dispatch
/// is dropped, as without the switch, and the workers go on making the
/// pipeline. A draw still waits within the ordinary budget and is dropped
/// while its pipeline is not there.
///
/// A dropped draw is drawn again in the next frame. A dropped dispatch may
/// not be: the title runs some compute passes once, when a scene changes
/// (a buffer reset or cleared), and what they leave is read for as long as
/// the scene lasts. A compute program met for the first time took 4.4 s to
/// make on a 16 GB machine; its one dispatch was dropped after the half
/// second of budget, and the windows of the room before stayed blended over
/// the whole picture for minutes (Darner run 195). A pipeline that takes
/// longer than the bound (4.4 s against 3 s) is still dropped: raise
/// `LEONIDA_PIPELINE_COMPUTE_WAIT_MS` above the longest one, and switch
/// `LEONIDA_PIPELINE_BOOST` on with it, so that the worker is not starved
/// meanwhile. The cap keeps a first start from waiting for dozens of them
/// one after the other in a frame: the title's own watchdog ends the game
/// when its frames stop for 30 s.
/// Whether a pipeline that has lost a draw or dispatch once is waited for after that
/// ([`Pending::dropped_once`]); on unless `LEONIDA_PIPELINE_DROPPED_ONCE_OFF=1`. The wait is
/// [`wait_for_compute`]'s: never a build on the title's thread, and within what is left of
/// the frame's [`compute_waits_most`] (3 s), so a cold start cannot stall on many of them.
fn dropped_once_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_DROPPED_ONCE_OFF").is_none_or(|v| v != "1"))
}

fn compute_waits() -> bool {
    crate::asked!("LEONIDA_PIPELINE_COMPUTE_WAIT")
}

fn compute_waits_most() -> Duration {
    static MOST: OnceLock<Duration> = OnceLock::new();
    *MOST.get_or_init(|| {
        let ms = std::env::var("LEONIDA_PIPELINE_COMPUTE_WAIT_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3000);
        Duration::from_millis(ms)
    })
}

/// The frame [`compute_spent`] counts for, and what its dispatches waited
/// for their compute pipelines so far.
static COMPUTE_SPENT: Mutex<(u64, Duration)> = Mutex::new((u64::MAX, Duration::ZERO));

/// Dispatches that waited for their compute pipeline ([`wait_for_compute`]),
/// and the milliseconds they waited, since the start.
static COMPUTE_WAITED: AtomicU64 = AtomicU64::new(0);
static COMPUTE_WAITED_MS: AtomicU64 = AtomicU64::new(0);

/// A delayed request or completion must leave a newer frame's budget intact.
fn time_for_frame(spent: &mut (u64, Duration), frame: u64) -> Option<&mut Duration> {
    if spent.0 == u64::MAX || frame > spent.0 {
        *spent = (frame, Duration::ZERO);
    }
    (spent.0 == frame).then_some(&mut spent.1)
}

/// Whether a dispatch of `frame` may still wait for its compute pipeline
/// until it is made: after completed waits reach [`compute_waits_most`], later
/// dispatches use the ordinary budget. The wait itself is bounded too
/// ([`wait_for_compute`]).
/// What a dispatch of `frame` may still wait for its compute pipeline: the
/// frame's most ([`compute_waits_most`]) less what was waited, `None` once
/// nothing is left.
fn compute_left(frame: u64) -> Option<Duration> {
    let mut spent = COMPUTE_SPENT.lock().unwrap_or_else(|e| e.into_inner());
    let time = *time_for_frame(&mut spent, frame)?;
    compute_waits_most().checked_sub(time).filter(|left| !left.is_zero())
}

/// `took` was waited by a dispatch of `frame` for its compute pipeline.
fn compute_spent(frame: u64, took: Duration) {
    let waited = COMPUTE_WAITED.fetch_add(1, Ordering::Relaxed) + 1;
    let total_ms = COMPUTE_WAITED_MS.fetch_add(took.as_millis() as u64, Ordering::Relaxed) + took.as_millis() as u64;
    if waited.is_power_of_two() {
        tracing::info!(
            waited,
            total_ms,
            "dispatches waited for their compute pipeline until it was made (LEONIDA_PIPELINE_COMPUTE_WAIT)"
        );
    }
    let mut spent = COMPUTE_SPENT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(time) = time_for_frame(&mut spent, frame) else { return };
    *time += took;
    if *time >= compute_waits_most() && *time - took < compute_waits_most() {
        tracing::info!(
            frame,
            waited_ms = time.as_millis() as u64,
            "compute pipelines: this frame waited its most for them; the rest are made by the workers"
        );
    }
}

/// Waits up to `left` for the worker making `p` (queued first, and run at the
/// title's priority meanwhile, [`boost`]). Never builds it on this thread: an
/// inline build cannot be given up once begun, and the title's own watchdog
/// ends the game when its frames stop for 30 s. Past `left` the pipeline is
/// not there and the dispatch takes the ordinary path (dropped, as without
/// `LEONIDA_PIPELINE_COMPUTE_WAIT`); the workers go on making it.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner, commit 75441c1,
/// crates/darner-gpu/src/pipeline/make.rs: `ready`, compute_room, compute_spent),
/// GPL-3.0-or-later; the bound on the wait is ours.
fn wait_for_compute(p: &Arc<Pending>, frame: u64, left: Duration) {
    let took = until_made(p, left, &QUEUE);
    compute_spent(frame, took);
}

/// Makes `p` on this thread if it is not made yet (waiting for a worker
/// that is making it); whether it has a host pipeline.
pub(crate) fn now(p: &Arc<Pending>) -> bool {
    if p.left_out.is_some() {
        return false;
    }
    p.needed.store(true, Ordering::Relaxed);
    p.make();
    p.made.get().is_some_and(|made| made.is_some())
}

/// `LEONIDA_PIPELINE_LET_GO_WARMED=1` (off by default): a graphics pipeline a worker made ahead of any draw (not on
/// the early list, not a sibling) is let go once it is in the pipeline library, and one a draw asks for later is
/// made again from the library (a load, milliseconds), instead of every such pipeline staying in memory for the
/// run. The precompilation switch turns it on too: the whole book of 84,000 pipelines kept would not fit a
/// player's memory (another port measured 95,000 kept at 11.7 GB). Compute pipelines are kept.
///
/// Not done here: a skip of creating a pipeline whose blob file exists. The
/// library has no test of presence but its load, which is the creation (under a millisecond from the library,
/// `library::COMPILE_MS`), so there is nothing cheaper to skip.
fn let_go_warmed() -> bool {
    crate::asked!("LEONIDA_PIPELINE_LET_GO_WARMED") || precompile_all()
}

/// Graphics pipelines let go after they were made, and graphics pipelines kept (the switch on), since the start.
static LET_GO: AtomicU64 = AtomicU64::new(0);
static KEPT_GRAPHICS: AtomicU64 = AtomicU64::new(0);

/// `LEONIDA_PIPELINE_RELEASE` (on by default on this line, `0`: off; needs the blobs, `LEONIDA_PIPELINE_BLOBS`,
/// else it is ignored, said once): every graphics pipeline made ahead of any draw (the early list's, the prefetch's, the precompilation's,
/// a worker's) is let go once its blob is kept ([`Pending::lets_go`]), and one whose blob is kept already is not
/// made at all ([`Pending::make_with`]); the first draw that asks for one makes it again from its blob (4 to 6 ms
/// against 200 to 400 ms of compile, RTX 4070), on a worker, within the frame's budget. What a draw has asked
/// for stays made; compute pipelines are kept. `LEONIDA_PIPELINE_LET_GO_WARMED` keeps the early list's made.
///
/// Why: kept alive, each pipeline made ahead holds the driver's code of it for the whole run, for the few
/// thousand a session draws with; another port of this build measured 11.7 GB resident for 95,000 of them,
/// the size of their blobs on disk, and released them in the same way. The run's end says what came of it
/// ([`release_line`]).
fn release_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = std::env::var_os("LEONIDA_PIPELINE_RELEASE").is_none_or(|v| v != "0");
        let on = release_from(asked, super::blobs::on());
        if asked && !on {
            tracing::warn!("LEONIDA_PIPELINE_RELEASE needs the blobs (LEONIDA_PIPELINE_BLOBS=0 here): pipelines are kept as before");
        }
        on
    })
}

/// Whether the release is on: asked for, with the blobs on.
fn release_from(asked: bool, blobs: bool) -> bool {
    asked && blobs
}

/// Graphics pipelines not made because their blob was kept and nothing asked for them ([`release_on`]); made
/// again after they were let go, from their blob or compiled (no blob), with the milliseconds of those
/// makings and the longest; and pipelines learned in the game ([`super::known::learn`]), since the start.
static PASSED_OVER: AtomicU64 = AtomicU64::new(0);
static AGAIN_FROM_BLOB: AtomicU64 = AtomicU64::new(0);
static AGAIN_COMPILED: AtomicU64 = AtomicU64::new(0);
static AGAIN_MS: AtomicU64 = AtomicU64::new(0);
static AGAIN_MOST_MS: AtomicU64 = AtomicU64::new(0);
static LEARNED_FORMATS: AtomicU64 = AtomicU64::new(0);
static LEARNED_MASKED: AtomicU64 = AtomicU64::new(0);

/// A pipeline let go before was made again in `took`: from its blob (`came` 1) or not (no blob, or a blob
/// the driver refused; with the library, any), counted.
fn note_again(came: u8, took: Duration) {
    let ms = took.as_millis() as u64;
    (if came == 1 { &AGAIN_FROM_BLOB } else { &AGAIN_COMPILED }).fetch_add(1, Ordering::Relaxed);
    AGAIN_MS.fetch_add(ms, Ordering::Relaxed);
    AGAIN_MOST_MS.fetch_max(ms, Ordering::Relaxed);
}

/// The counts [`release_line`] says: let go, passed over, made again from a blob and without one, the
/// milliseconds of those, the longest, kept, learned.
#[derive(Debug, Default, PartialEq, Eq)]
struct Released {
    let_go: u64,
    passed_over: u64,
    again_from_blob: u64,
    again_compiled: u64,
    again_ms: u64,
    again_most_ms: u64,
    kept_graphics: u64,
    learned_formats: u64,
    learned_masked: u64,
}

impl Released {
    fn now() -> Released {
        Released {
            let_go: LET_GO.load(Ordering::Relaxed),
            passed_over: PASSED_OVER.load(Ordering::Relaxed),
            again_from_blob: AGAIN_FROM_BLOB.load(Ordering::Relaxed),
            again_compiled: AGAIN_COMPILED.load(Ordering::Relaxed),
            again_ms: AGAIN_MS.load(Ordering::Relaxed),
            again_most_ms: AGAIN_MOST_MS.load(Ordering::Relaxed),
            kept_graphics: KEPT_GRAPHICS.load(Ordering::Relaxed),
            learned_formats: LEARNED_FORMATS.load(Ordering::Relaxed),
            learned_masked: LEARNED_MASKED.load(Ordering::Relaxed),
        }
    }

    /// The mean milliseconds of a making again, `None` before any.
    fn again_mean_ms(&self) -> Option<f64> {
        let again = self.again_from_blob + self.again_compiled;
        (again > 0).then(|| self.again_ms as f64 / again as f64)
    }
}

/// The run's line on the pipelines let go (`LEONIDA_PIPELINE_RELEASE`, `LEONIDA_PIPELINE_LET_GO_WARMED`) and
/// learned (`LEONIDA_PIPELINE_LEARN`), with the process's private memory: said at each save that waits for the
/// blobs' writer (the end of the run, the end of the precompilation), with the switches off too, so that runs
/// with and without them have the same line to compare.
pub(super) fn release_line() {
    let r = Released::now();
    tracing::info!(
        release = release_on(),
        let_go_warmed = let_go_warmed(),
        learn = super::known::learn_on(),
        let_go = r.let_go,
        passed_over_blob_on_disk = r.passed_over,
        made_again_from_blob = r.again_from_blob,
        made_again_without_blob = r.again_compiled,
        made_again_mean_ms = r.again_mean_ms().map_or(0.0, |ms| (ms * 10.0).round() / 10.0),
        made_again_most_ms = r.again_most_ms,
        kept_graphics = r.kept_graphics,
        made_for_bound_formats = VARIANTS.load(Ordering::Relaxed),
        learned_formats_this_run = r.learned_formats,
        learned_masked_this_run = r.learned_masked,
        private_mb = private_mb(),
        "pipelines let go and made again (LEONIDA_PIPELINE_RELEASE), learned (LEONIDA_PIPELINE_LEARN)"
    );
}

/// What the "host pipelines all made" line says of memory: pipelines let go, graphics pipelines kept, and the
/// process's private memory in MB (what the kept ones weigh is not known one by one).
fn kept_counts() -> (u64, u64, u64) {
    (LET_GO.load(Ordering::Relaxed), KEPT_GRAPHICS.load(Ordering::Relaxed), private_mb())
}

/// Graphics pipelines kept, without the system call [`kept_counts`] makes.
pub(super) fn kept_graphics() -> u64 {
    KEPT_GRAPHICS.load(Ordering::Relaxed)
}

fn private_mb() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (c.PagefileUsage as u64) >> 20
}

/// `LEONIDA_PRECOMPILE_ALL=1` (off by default): at the title's first pipeline every pipeline of the book of known
/// pipelines (`LEONIDA_PIPELINE_BOOK`, [`super::known`]) is made by the workers, not only those an earlier run drew
/// with, and the title is held at its menu (it gets pads at rest and no keys, `leonida_gpu::PIPELINES_HOLD_INPUT`)
/// until they are made or `LEONIDA_PRECOMPILE_ALL_MAX_S` (600) has passed. The title's own threads are not
/// blocked, so its watchdog is fed by its own frames. Where the book is empty (a first run) nothing is held.
/// `LEONIDA_PIPELINE_LET_GO_WARMED` is implied, and the library is written while the title is held whatever its
/// size. The world's first frames then find nearly all the pipelines made (Mandy noted 1,200 new ones at the first
/// world frame, top of this file).
///
/// The book, the workers and the guard against the driver's compiler crashing are ours.
fn precompile_all() -> bool {
    crate::asked!("LEONIDA_PRECOMPILE_ALL")
}

/// How long the title may be held at its menu, in seconds (`LEONIDA_PRECOMPILE_ALL_MAX_S`, 600; 5 to 3,600).
fn precompile_most() -> Duration {
    let asked = std::env::var("LEONIDA_PRECOMPILE_ALL_MAX_S").ok();
    Duration::from_secs(most_seconds(asked.as_deref()))
}

fn most_seconds(asked: Option<&str>) -> u64 {
    asked.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(600).clamp(5, 3600)
}

/// The book's pipelines to make, those started by the precompilation, and those of them made.
static PRECOMPILE_OF: AtomicU64 = AtomicU64::new(0);
static PRECOMPILED: AtomicU64 = AtomicU64::new(0);
/// The precompilation is under way (and the title held, until it ends).
static PRECOMPILING: AtomicBool = AtomicBool::new(false);

/// Made of the book's pipelines so far and how many there are, while the precompilation runs.
pub(crate) fn precompile_progress() -> Option<(u64, u64)> {
    PRECOMPILING
        .load(Ordering::Relaxed)
        .then(|| (PRECOMPILED.load(Ordering::Relaxed).min(PRECOMPILE_OF.load(Ordering::Relaxed)), PRECOMPILE_OF.load(Ordering::Relaxed)))
}

/// Whether the library may be written while the title runs whatever its size: during the hold.
pub(crate) fn precompiling() -> bool {
    PRECOMPILING.load(Ordering::Relaxed)
}

/// `LEONIDA_PRECOMPILE_STUCK=1` (off by default): the hold on the title ends early when a few pipelines of the book
/// are left and none has been made for `LEONIDA_PRECOMPILE_STUCK_S` (90; 10 to 600) seconds: a compile that does not
/// end (the driver's compiler in a loop) then costs those seconds, not the whole bound
/// (`LEONIDA_PRECOMPILE_ALL_MAX_S`). Taken as at the bound: the book's pipelines still waiting leave the queue.
///
/// Elsewhere the release is on by default, here it is a switch.
fn precompile_stuck_release() -> bool {
    crate::asked!("LEONIDA_PRECOMPILE_STUCK")
}

/// Pipelines left at most for the hold to count as stuck.
const STUCK_LEFT: u64 = 16;

/// How long without a pipeline made makes the hold stuck (`LEONIDA_PRECOMPILE_STUCK_S`).
fn stuck_after() -> Duration {
    let asked = std::env::var("LEONIDA_PRECOMPILE_STUCK_S").ok();
    Duration::from_secs(asked.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(90).clamp(10, 600))
}

/// Whether the precompilation is stuck: `waiting` pipelines are left (1 to [`STUCK_LEFT`]) and none was made for
/// `idle`, which reaches `after`.
fn is_stuck(waiting: u64, idle: Duration, after: Duration) -> bool {
    (1..=STUCK_LEFT).contains(&waiting) && idle >= after
}

/// Pipelines described from the book and started in one batch.
const PRECOMPILE_BATCH: usize = 4096;

/// Queued and not made, above which the precompilation waits before it starts the next batch.
const PRECOMPILE_QUEUE: u64 = 1024;

/// The hold on the title's input: armed when the precompilation is to run, and let go when this is dropped, whatever
/// ends the thread that holds it (its end, a panic, a spawn that failed and dropped it unstarted).
struct Hold;

impl Hold {
    fn arm() -> Hold {
        crate::PIPELINES_HOLD_INPUT.store(true, Ordering::Relaxed);
        PRECOMPILING.store(true, Ordering::Relaxed);
        Hold
    }

    /// The title gets its input (the library's write may still follow).
    fn give_input(&self) {
        crate::PIPELINES_HOLD_INPUT.store(false, Ordering::Relaxed);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        crate::PIPELINES_HOLD_INPUT.store(false, Ordering::Relaxed);
        PRECOMPILING.store(false, Ordering::Relaxed);
    }
}

/// Starts one batch of the book: each pipeline the early list holds as the prefetch does (the title finds it made),
/// the others as pipelines of their own that nothing else holds, let go once made. Whether to go on (not past the
/// bound `until`).
#[allow(clippy::type_complexity)]
fn precompile_batch(batch: Vec<(Vec<Arc<Shader>>, Option<Box<GraphicsState>>)>, until: Instant) -> bool {
    for (shaders, graphics) in batch {
        if Instant::now() >= until {
            return false;
        }
        let p = Pending::new(shaders, graphics);
        let (p, new) = if super::library::listed(&p.key) {
            adopt_from(p, false)
        } else {
            (Arc::new(p), true)
        };
        if !new || p.left_out.is_some() || p.shaders.is_empty() {
            continue;
        }
        p.bulk.store(true, Ordering::Relaxed);
        start(&p, EARLY);
    }
    Instant::now() < until
}

/// Takes the book's pipelines still waiting in the early lists out of the queue (the bound passed): they are not
/// made during play. One a draw asked for is not in them (it is requested).
fn cancel_bulk() -> u64 {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let mut cancelled = 0;
    let q = &mut *queue;
    for list in [&mut q.early, &mut q.slow, &mut q.screen] {
        list.retain(|p| {
            if p.bulk.load(Ordering::Relaxed) && p.queue_state.load(Ordering::Relaxed) == EARLY {
                p.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
                p.bulk.store(false, Ordering::Relaxed);
                cancelled += 1;
                false
            } else {
                true
            }
        });
    }
    drop(queue);
    let _ = WAITING.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.saturating_sub(cancelled)));
    cancelled
}

/// Runs `write` on a thread of its own (`leonida-library-save`) and waits for it until `until` at most. A write that
/// is not done by then goes on in the background (or never ends: a worker the driver's compiler parked can hold the
/// library's lock for good), and the title is not held for it. Whether it ended in time.
fn write_within(write: fn(), until: Instant) -> bool {
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let spawned = std::thread::Builder::new().name("leonida-library-save".into()).spawn(move || {
        write();
        let _ = done.send(());
    });
    if spawned.is_err() {
        return false;
    }
    ended.recv_timeout(until.saturating_duration_since(Instant::now())).is_ok()
}

/// The precompilation of the whole book, on the thread of the prefetch. `armed`: when the hold began (the bound
/// counts from it).
fn precompile(dir: &std::path::Path, armed: Instant, hold: &Hold) {
    let keys = super::known::keys(dir);
    let most = precompile_most();
    let until = armed + most;
    PRECOMPILE_OF.store(keys.len() as u64, Ordering::Relaxed);
    if keys.is_empty() {
        tracing::info!("precompilation of the book (LEONIDA_PRECOMPILE_ALL=1): no pipeline known yet, the title is not held");
        return;
    }
    // (Those learned in the game by earlier runs come after the book's, `LEONIDA_PIPELINE_LEARN`.)
    let learned = if super::known::learn_on() { keys.len().saturating_sub(super::known::learned_from(dir)) } else { 0 };
    tracing::info!(pipelines = keys.len(), learned, most_s = most.as_secs(), "precompilation of the book: the title is held at its menu");
    let mut stopped = false;
    let wanted: std::collections::HashSet<String> = keys.iter().cloned().collect();
    super::known::recipe_batches(dir, &wanted, PRECOMPILE_BATCH, |batch| {
        if !precompile_batch(batch, until) {
            stopped = true;
            return false;
        }
        // (Bounded memory: the next batch is parsed once the workers are near the end of this one.)
        while WAITING.load(Ordering::Relaxed) > PRECOMPILE_QUEUE {
            if Instant::now() >= until {
                stopped = true;
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    });
    // Started all it will: the hold ends when the queue is empty for 3 s, or at the bound.
    let mut empty_since: Option<Instant> = None;
    let mut said = Instant::now();
    let stuck = precompile_stuck_release().then(stuck_after);
    let mut progress = (PRECOMPILED.load(Ordering::Relaxed), Instant::now());
    while !stopped {
        let waiting = WAITING.load(Ordering::Relaxed);
        let made = PRECOMPILED.load(Ordering::Relaxed);
        if made != progress.0 {
            progress = (made, Instant::now());
        } else if let Some(after) = stuck
            && is_stuck(waiting, progress.1.elapsed(), after)
        {
            tracing::warn!(waiting, idle_s = progress.1.elapsed().as_secs(), "precompilation of the book: stuck, the title goes on without the rest (LEONIDA_PRECOMPILE_STUCK=1)");
            stopped = true;
            break;
        }
        if waiting == 0 {
            let since = *empty_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(3) {
                break;
            }
        } else {
            empty_since = None;
        }
        if Instant::now() >= until {
            stopped = true;
            break;
        }
        if said.elapsed() >= Duration::from_secs(10) {
            said = Instant::now();
            tracing::info!(
                made = PRECOMPILED.load(Ordering::Relaxed),
                of = keys.len(),
                waiting,
                "precompilation of the book under way"
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Written before the title gets its input if the bound allows (a write while it runs would stop every pipeline
    // load for its length, as `library::save` says); past the bound the end of the run writes the library.
    let cancelled = if stopped { cancel_bulk() } else { 0 };
    if !stopped {
        write_within(super::library::save_now, until);
    }
    // Whatever came of the write.
    hold.give_input();
    let (let_go, kept, private_mb) = kept_counts();
    tracing::info!(
        made = PRECOMPILED.load(Ordering::Relaxed),
        of = keys.len(),
        ms = armed.elapsed().as_millis() as u64,
        stopped_at_bound = stopped,
        left_out_of_the_queue = cancelled,
        let_go,
        kept_graphics = kept,
        private_mb,
        "precompilation of the book ended: the title gets its input (LEONIDA_PRECOMPILE_ALL=1)"
    );
}

/// `LEONIDA_PIPELINE_PREFETCH=1` (off by default): at the title's first
/// pipeline the early list's pipelines are described from the book of known
/// pipelines (`LEONIDA_PIPELINE_BOOK`, [`super::known::recipes`]) and started,
/// instead of only when the title creates them. Without it they start at the
/// title's creations, as before.
fn prefetch_on() -> bool {
    crate::asked!("LEONIDA_PIPELINE_PREFETCH") || precompile_all()
}

/// The early list's pipelines made ready from the book before the title
/// creates them, by key, until it does ([`adopt_in`]).
static PREFETCHED: Prefetched = Mutex::new(None);

/// Pipelines described from the book and started by the prefetch, those of
/// them the title then created (found ready), and of those the ones already
/// made when it did.
static PREFETCH_STARTED: AtomicU64 = AtomicU64::new(0);
static PREFETCH_ADOPTED: AtomicU64 = AtomicU64::new(0);
static PREFETCH_ADOPTED_MADE: AtomicU64 = AtomicU64::new(0);

/// The pending pipeline for a title pipeline just described: the one made
/// ready for its key if there is one (it may be made already), else `p`.
///
/// Why: the title creates about 900 of the early list's pipelines only when
/// it loads a save, seconds before the world's first frame; loaded from the
/// library then, at 0.2 s each while the title's threads run, 150 were still
/// queued at that frame and the world came in at 3 to 15 fps for 30 to 45 s
/// (RTX 3060). Started from the book at the title's first pipeline, they
/// are loaded during the logos and the menu.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner, commit 75441c1,
/// crates/darner-gpu/src/pipeline/make.rs: `adopt`), GPL-3.0-or-later.
pub(crate) fn adopt(p: Pending) -> Arc<Pending> {
    adopt_from(p, true).0
}

/// [`adopt`]; `by_title`: the title created it (the prefetch's own are not counted as found).
fn adopt_from(p: Pending, by_title: bool) -> (Arc<Pending>, bool) {
    let keep = prefetch_on() && !p.shaders.is_empty() && super::library::listed(&p.key);
    let (p, new) = adopt_in(&PREFETCHED, p, by_title, keep);
    if new {
        note_family(&p);
    }
    (p, new)
}

/// What the table holds for a key of the early list: a pipeline the prefetch made ready that the
/// title has not created yet, or the mark that the title created it (while the prefetch runs, so
/// that the prefetch does not describe it a second time).
enum Slot {
    Ready(Arc<Pending>),
    Taken,
}

type Prefetched = Mutex<Option<std::collections::HashMap<String, Slot>>>;

/// Whether the prefetch has described and started all it will.
static PREFETCH_DONE: AtomicBool = AtomicBool::new(false);

/// [`adopt_from`] with the map and whether `p` is one to keep for its key. The pipeline, and
/// whether it is new (not one made ready before).
///
/// The table holds only what the prefetch itself started and the title has not created yet (at
/// most the keys it described, not the early list's 100,000): the title's creation takes the
/// pipeline out, and the keys of the title's own are marked only while the prefetch runs.
fn adopt_in(map: &Prefetched, p: Pending, by_title: bool, keep: bool) -> (Arc<Pending>, bool) {
    if !keep {
        return (Arc::new(p), true);
    }
    use std::collections::hash_map::Entry;
    let mut map = map.lock().unwrap_or_else(|e| e.into_inner());
    // Read under the lock, so that a creation racing the prefetch's end cannot leave a mark.
    let recording = !PREFETCH_DONE.load(Ordering::Relaxed);
    let entry = map.get_or_insert_default().entry(p.key.clone());
    if !by_title {
        return match entry {
            Entry::Occupied(_) => (Arc::new(p), false),
            Entry::Vacant(new) => {
                let p = Arc::new(p);
                new.insert(Slot::Ready(p.clone()));
                (p, true)
            }
        };
    }
    match entry {
        Entry::Occupied(mut slot) => match std::mem::replace(slot.get_mut(), Slot::Taken) {
            Slot::Ready(ready) => {
                if !recording {
                    slot.remove();
                }
                drop(map);
                let (adopted, made) = adopted(ready.made.get().is_some());
                if adopted.is_power_of_two() {
                    tracing::info!(
                        adopted,
                        already_made = made,
                        started_by_prefetch = PREFETCH_STARTED.load(Ordering::Relaxed),
                        waiting = WAITING.load(Ordering::Relaxed),
                        "title pipelines found made ready by the prefetch (LEONIDA_PIPELINE_PREFETCH)"
                    );
                }
                (ready, false)
            }
            Slot::Taken => (Arc::new(p), true),
        },
        Entry::Vacant(new) => {
            if recording {
                new.insert(Slot::Taken);
            }
            (Arc::new(p), true)
        }
    }
}

/// The prefetch is done: the marks of the title's own creations are not needed any more.
fn prefetch_done(map: &Prefetched) {
    PREFETCH_DONE.store(true, Ordering::Relaxed);
    if let Some(map) = map.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        map.retain(|_, slot| matches!(slot, Slot::Ready(_)));
    }
}

/// Counts a title pipeline found made ready; the counts, the pipeline's own
/// included.
fn adopted(made: bool) -> (u64, u64) {
    let made_now = if made { PREFETCH_ADOPTED_MADE.fetch_add(1, Ordering::Relaxed) + 1 } else { PREFETCH_ADOPTED_MADE.load(Ordering::Relaxed) };
    (PREFETCH_ADOPTED.fetch_add(1, Ordering::Relaxed) + 1, made_now)
}

/// The family of the shaders hashed so far into a pipeline's key (stages
/// and shader hashes, before its state).
fn family_of(shaders: &blake3::Hasher) -> u64 {
    let hash = shaders.finalize();
    let bytes: [u8; 8] = hash.as_bytes()[..8].try_into().expect("32 bytes");
    u64::from_le_bytes(bytes)
}

/// The title's graphics pipelines by family ([`Pending::family`]): the same
/// shaders with other state (blend, depth, targets, topology).
static FAMILIES: Mutex<Option<std::collections::HashMap<u64, Vec<std::sync::Weak<Pending>>>>> = Mutex::new(None);

/// Pipelines queued ahead as siblings ([`warm_siblings`]), those of them a
/// draw asked for later, and those it found made.
static SIBLINGS: AtomicU64 = AtomicU64::new(0);
static SIBLINGS_ASKED: AtomicU64 = AtomicU64::new(0);
static SIBLINGS_READY: AtomicU64 = AtomicU64::new(0);

/// Notes a pipeline the title created in its family.
fn note_family(p: &Arc<Pending>) {
    if p.graphics.is_none() || p.shaders.is_empty() || siblings_most() == 0 {
        return;
    }
    let mut families = FAMILIES.lock().unwrap_or_else(|e| e.into_inner());
    let map = families.get_or_insert_default();
    let family = map.entry(p.family).or_default();
    family.push(Arc::downgrade(p));
    // (Pipelines the title has released leave the list now and then.)
    if family.len() >= 16 && family.len().is_power_of_two() {
        family.retain(|q| q.strong_count() > 0);
    }
    trim_families(map, p.family);
}

/// Most families kept ([`FAMILIES`]); one is a few words per pipeline.
const FAMILIES_MOST: usize = 8192;

/// Keeps `families` to [`FAMILIES_MOST`]: past it the families with no pipeline alive go first,
/// then, if the title still keeps more than 7/8 of the most, arbitrary ones other than `keep`
/// (a family evicted only loses the siblings it could have queued ahead). It goes down to 7/8,
/// not to just under the most, so that the walk under the lock comes once in a thousand notes.
fn trim_families(families: &mut std::collections::HashMap<u64, Vec<std::sync::Weak<Pending>>>, keep: u64) {
    if families.len() <= FAMILIES_MOST {
        return;
    }
    families.retain(|&k, f| k == keep || f.iter().any(|q| q.strong_count() > 0));
    let over = families.len().saturating_sub(FAMILIES_MOST / 8 * 7);
    if over > 0 {
        let drop: Vec<u64> = families.keys().copied().filter(|&k| k != keep).take(over).collect();
        for k in drop {
            families.remove(&k);
        }
    }
}

/// `LEONIDA_PIPELINE_SIBLINGS=n`: at most n siblings queued for one first
/// use (off by default; unset, `0` or anything that is not a number: none;
/// at most 64). Darner's default is 8.
fn siblings_most() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| siblings_most_from(std::env::var("LEONIDA_PIPELINE_SIBLINGS").ok().as_deref()))
}

fn siblings_most_from(asked: Option<&str>) -> usize {
    asked.and_then(|v| v.trim().parse().ok()).unwrap_or(0).min(64)
}

/// The siblings of `p` to make ahead: the title's other pipelines of its
/// family that are not queued, made or left out, at most `most`, in the
/// order the title created them.
fn siblings_of(p: &Arc<Pending>, family: &[std::sync::Weak<Pending>], most: usize) -> Vec<Arc<Pending>> {
    family
        .iter()
        .filter_map(std::sync::Weak::upgrade)
        .filter(|q| {
            !Arc::ptr_eq(q, p)
                && q.key != p.key
                && q.left_out.is_none()
                && q.queue_state.load(Ordering::Relaxed) == NOT_QUEUED
                && q.made.get().is_none()
                && !q.warmed.load(Ordering::Relaxed)
        })
        .take(most)
        .collect()
}

/// Predictive warming: a draw asked for `p`, a pipeline no run drew with
/// before, and it is not made. The title creates a material's pipelines with
/// its other states (another pass, blend or target) well before it draws
/// with them, but they are made only at their first draw: a camera cut to a
/// character or a place not seen yet brought each of them in turn, a frame
/// held up to half a second for each. Its siblings are queued now, behind
/// everything a draw asked for and the early list, a few workers at a time
/// ([`sibling_limit`]), so that the next draws of the family find them made
/// or under way.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner, commit 75441c1,
/// crates/darner-gpu/src/pipeline/make.rs: `warm_siblings`), GPL-3.0-or-later.
fn warm_siblings(p: &Arc<Pending>) {
    let most = siblings_most();
    if most == 0 || p.graphics.is_none() || !workers() {
        return;
    }
    let siblings = {
        let families = FAMILIES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(family) = families.as_ref().and_then(|f| f.get(&p.family)) else { return };
        siblings_of(p, family, most)
    };
    if siblings.is_empty() {
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let mut queued: u64 = 0;
    for q in &siblings {
        if queue.push_sibling(q) {
            queued += 1;
        }
    }
    drop(queue);
    if queued == 0 {
        return;
    }
    PEAK.fetch_max(WAITING.fetch_add(queued, Ordering::Relaxed) + queued, Ordering::Relaxed);
    let before = SIBLINGS.fetch_add(queued, Ordering::Relaxed);
    if (before + queued).ilog2() != before.checked_ilog2().unwrap_or(u32::MAX) {
        tracing::info!(
            queued = before + queued,
            asked_for = SIBLINGS_ASKED.load(Ordering::Relaxed),
            found_made = SIBLINGS_READY.load(Ordering::Relaxed),
            "pipelines queued ahead with a sibling's first draw (LEONIDA_PIPELINE_SIBLINGS)"
        );
    }
    AVAILABLE.notify_all();
}

/// At the title's first pipeline: the early list's pipelines are described
/// from the book and started (once, on a thread of their own).
fn prefetch() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if !prefetch_on() {
        return;
    }
    ONCE.call_once(|| {
        let Some(dir) = super::library::folder() else { return };
        // Held from here, before the title reaches its menu: a book to make (the file is not empty) and workers to
        // make it. The hold goes with the thread's end, its panic, or its spawn failing (the closure is dropped).
        let armed = Instant::now();
        let hold = (precompile_all()
            && std::fs::metadata(dir.join("known-pipelines.bin")).is_ok_and(|m| m.len() > 0)
            && workers())
        .then(Hold::arm);
        let spawned = std::thread::Builder::new().name("leonida-pipeline-prefetch".into()).spawn(move || {
            let hold = hold;
            let began = Instant::now();
            let wanted = super::library::early_keys();
            let recipes = super::known::recipes(&dir, &wanted);
            let described = recipes.len();
            let mut started = 0;
            for (shaders, graphics) in recipes {
                let (p, new) = adopt_from(Pending::new(shaders, graphics), false);
                // (One the title created first is started by its own creation.)
                if !new {
                    continue;
                }
                if p.queue_state.load(Ordering::Relaxed) == NOT_QUEUED && p.made.get().is_none() {
                    started += 1;
                }
                early_start(&p);
            }
            PREFETCH_STARTED.fetch_add(started, Ordering::Relaxed);
            prefetch_done(&PREFETCHED);
            tracing::info!(
                wanted = wanted.len(),
                described,
                started,
                ms = began.elapsed().as_millis() as u64,
                "the early list's pipelines started from the book (LEONIDA_PIPELINE_PREFETCH=1; unset: at the title's creations)"
            );
            if let Some(hold) = &hold {
                precompile(&dir, armed, hold);
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no thread for the prefetch: the title is not held");
        }
    });
}

/// At the title's creation of a pipeline: starts it at once if an earlier
/// run drew with it (during loading, so the world's first frames find it),
/// or if it is a confirmed opening-scene / bake producer.
pub(crate) fn early(p: &Arc<Pending>) {
    prefetch();
    early_start(p);
}

fn early_start(p: &Arc<Pending>) {
    // (One made ahead and let go already, its blob kept: a draw makes it again, the early start would only
    // load it to let it go once more.)
    if p.left_out.is_some() || p.warmed.load(Ordering::Relaxed) {
        return;
    }
    if !p.shaders.is_empty() && (p.scene_input || super::library::wanted_early(&p.key)) {
        super::library::EARLY.fetch_add(1, Ordering::Relaxed);
        if p.queues_early_as_screen() && !p.scene_input {
            let queued = SCREEN_EARLY.fetch_add(1, Ordering::Relaxed) + 1;
            if queued.is_power_of_two() {
                tracing::info!(
                    queued,
                    "passes over the screen queued with the screen workers at creation (LEONIDA_SCREEN_EARLY)"
                );
            }
        }
        start(p, if p.scene_input { REQUESTED } else { EARLY });
    }
}

/// `LEONIDA_SCREEN_EARLY=1` (off by default): a pass over the screen goes in
/// the screen list when the title creates it, not only once a draw asks for
/// it, so it is not queued behind the slow list or behind the requests of
/// other draws. Passes over the screen had sat 104 s in the queue behind about
/// 2,100 slow-list creates (Darner), their waits ran out 10 s at a time, and
/// the title's 30 s watchdog killed it.
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner, commit 75441c1,
/// crates/darner-gpu/src/pipeline/make.rs: `screen_early`, `queues_early_as_screen`),
/// GPL-3.0-or-later.
fn screen_early() -> bool {
    crate::asked!("LEONIDA_SCREEN_EARLY")
}

/// Passes over the screen queued at creation, since the start.
static SCREEN_EARLY: AtomicU64 = AtomicU64::new(0);

/// Whether the frame's budget is one for all threads together: a thread
/// that waits takes what is left of it and gives back what it did not
/// use. Counted only when a wait had ended, the budget was one per thread:
/// each of the title's five recording threads began its first wait of a
/// frame with nothing counted yet and waited the whole half second, 2.5 s
/// of waiting in every frame in which pipelines were being made (runs
/// 34-49: "2504 ms waiting for pipelines" in each such frame).
/// On by default; `LEONIDA_PIPELINE_WAIT_SHARED=0` counts the frame's budget
/// as before (a pipeline's own budget is counted in real time in every mode,
/// [`wait_once`]). How the threads share it: [`deadline_on`].
fn shared_budget() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_WAIT_SHARED").is_none_or(|v| v != "0"))
}

/// Whether the shared budget counts the frame's waits once over the threads
/// that wait at the same time ([`Waited`]): what passed while at least one
/// recording thread waited. A thread that begins to wait while others do is
/// left what is left of the budget at that count, so that waits that overlap
/// end together and cost the frame its budget once (the reason for
/// [`shared_budget`]); the time a thread records between two waits is not
/// counted. Before, the budget was reserved: the first thread to wait in a
/// frame took all that was left of it, and every other thread recording in
/// that frame, as well as a thread still on an older frame, was left
/// nothing, so that its draw went out without a wait and was dropped as not
/// made. On first starts (no pipeline book) 400 to 3,600 draws, dispatches
/// and indirect executions a frame were dropped as not made at the arrival
/// in the world (RTX 3090, NVIDIA 621.40; reproduced on an RTX 4070 Laptop),
/// hundreds a frame even with a budget of ten minutes, and the character's
/// head, drawn by a pass the title runs once, was missing for the whole run
/// (8 runs of 8). With the frame's waits ending at one deadline (an earlier
/// form of this count, from the frame's first wait) the head was drawn on 2
/// first starts of 2, and missing on the one with this switch off (RTX
/// 3090). Only with the shared budget: no effect with
/// `LEONIDA_PIPELINE_WAIT_SHARED=0`. On by default;
/// `LEONIDA_PIPELINE_WAIT_DEADLINE=0` reserves the frame's budget as before
/// (only the frame's: a pipeline's own budget is counted in real time in every
/// mode, [`wait_once`]; with `LEONIDA_AB`, on and off while the title runs).
fn deadline_on() -> bool {
    crate::toggled!("LEONIDA_PIPELINE_WAIT_DEADLINE")
}

/// LOCAL (the problem of fxceless issue #1181): whether one pipeline is
/// waited for at most one budget over the whole run, not one budget every
/// frame. A pipeline whose make takes longer than the budget (a driver
/// compile of tens of seconds, or one that never ends) otherwise cost the
/// whole budget in every frame in which a draw asked for it: with
/// `LEONIDA_PIPELINE_WAIT_MS=10000` the picture stood still while the thing
/// drawn with it was in view, and moved again when the camera turned away.
/// After its budget its draws are dropped until it is made, as with any
/// pipeline past the frame's budget. The time is counted once over the
/// threads that wait for it at the same time ([`Waited`]): counted per
/// thread, a pass the title runs once that several threads waited for
/// together ran out of its budget early (13 such pipelines on a first start,
/// some reported two or three times at the same millisecond). So it is in
/// every sharing of the frame's budget ([`Sharing`]). On by default;
/// `LEONIDA_PIPELINE_WAIT_ONCE=0` waits as before.
fn wait_once() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_WAIT_ONCE").is_none_or(|v| v != "0"))
}

/// How the threads recording a frame share its budget ([`wait`]). Only the
/// frame's budget: a pipeline's own is counted in real time in every case
/// ([`wait_once`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sharing {
    /// The frame's waits counted once ([`deadline_on`]).
    Deadline,
    /// A thread takes what is left and gives back what it did not use
    /// (`LEONIDA_PIPELINE_WAIT_DEADLINE=0`).
    Reserved,
    /// A budget per thread, counted as each wait ends
    /// (`LEONIDA_PIPELINE_WAIT_SHARED=0`).
    PerThread,
}

/// The sharing that the switches give: `shared` ([`shared_budget`]), and
/// `deadline` ([`deadline_on`]), which counts only with the shared budget.
fn sharing_from(shared: bool, deadline: bool) -> Sharing {
    match (shared, deadline) {
        (false, _) => Sharing::PerThread,
        (true, true) => Sharing::Deadline,
        (true, false) => Sharing::Reserved,
    }
}

/// The time waited by threads that may wait at the same time, counted once:
/// what passed while at least one of them waited. The count takes the begins
/// and ends in the order it is told them, so their times must be read in that
/// order: under its lock ([`wait_with`]). A time older than the latest it
/// has seen is taken as that latest: an end gives back nothing counted, and a
/// begin counts nothing twice.
struct Waited {
    /// Over the waits that have ended.
    spent: Duration,
    /// Waits under way, and since when one has been.
    waiting: u32,
    since: Option<Instant>,
    /// The latest time a wait began or ended at.
    last: Option<Instant>,
}

impl Waited {
    const fn new() -> Self {
        Self {
            spent: Duration::ZERO,
            waiting: 0,
            since: None,
            last: None,
        }
    }

    /// What has been waited by `now`.
    fn at(&self, now: Instant) -> Duration {
        self.spent + self.since.map_or(Duration::ZERO, |since| now.saturating_duration_since(since))
    }

    /// `now`, or the latest time seen if that is later; the latest time seen
    /// from then on.
    fn seen(&mut self, now: Instant) -> Instant {
        let now = self.last.map_or(now, |last| last.max(now));
        self.last = Some(now);
        now
    }

    /// A wait begins at `now`.
    fn begin(&mut self, now: Instant) {
        let now = self.seen(now);
        if self.waiting == 0 {
            self.since = Some(now);
        }
        self.waiting += 1;
    }

    /// A wait ends at `now`.
    fn end(&mut self, now: Instant) {
        debug_assert!(self.waiting > 0, "a wait ended that had not begun");
        let now = self.seen(now);
        self.waiting = self.waiting.saturating_sub(1);
        if self.waiting == 0
            && let Some(since) = self.since.take()
        {
            self.spent += now.saturating_duration_since(since);
        }
    }
}

/// What a frame has waited for pipelines, of one [`Class`].
struct FrameWait {
    /// The frame it is of.
    frame: u64,
    /// What threads took or were charged ([`Sharing::Reserved`],
    /// [`Sharing::PerThread`]).
    spent: Duration,
    /// Its waits, counted once ([`Sharing::Deadline`]).
    waited: Waited,
}

impl FrameWait {
    const fn new(frame: u64) -> Self {
        Self {
            frame,
            spent: Duration::ZERO,
            waited: Waited::new(),
        }
    }

    /// How long a thread recording frame `frame` may wait from `now` (at most
    /// `own`, and within the frame's `budget` as `sharing` counts it), and
    /// the frame whose waits it joins ([`FrameWait::give_back`]).
    fn take(
        &mut self,
        frame: u64,
        now: Instant,
        budget: Duration,
        own: Duration,
        sharing: Sharing,
    ) -> (Duration, u64) {
        if frame > self.frame {
            *self = Self::new(frame);
        }
        let left = match sharing {
            // Recording threads sample the frame before taking the lock: one
            // still on an older frame waits now, in the newer frame's time, so
            // it joins that frame's waits (and opens no budget of its own).
            Sharing::Deadline => budget.saturating_sub(self.waited.at(now)),
            _ if frame < self.frame => return (Duration::ZERO, frame),
            _ => budget.saturating_sub(self.spent),
        }
        .min(own);
        match sharing {
            Sharing::Deadline if !left.is_zero() => self.waited.begin(now),
            Sharing::Reserved => self.spent += left,
            _ => {}
        }
        (left, self.frame)
    }

    /// A wait in the waits of frame `joined` that [`FrameWait::take`] gave
    /// `left` ended at `now`, after `waited`.
    fn give_back(
        &mut self,
        joined: u64,
        now: Instant,
        left: Duration,
        waited: Duration,
        sharing: Sharing,
    ) {
        // A frame that began meanwhile has its own budget.
        if self.frame != joined {
            return;
        }
        match sharing {
            Sharing::Deadline => self.waited.end(now),
            Sharing::Reserved => {
                self.spent = self.spent.saturating_sub(left.saturating_sub(waited));
            }
            Sharing::PerThread => self.spent += waited,
        }
    }
}

/// Which budget of the frame a pipeline's waits count against.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    World = 0,
    /// Passes over the screen, while they go first ([`screens_first`]).
    Screen = 1,
}

fn class_of(p: &Pending, screens_first: bool) -> Class {
    if p.screen && screens_first {
        Class::Screen
    } else {
        Class::World
    }
}

/// Waits for `p` while frame `frame` has budget left.
fn wait(p: &Pending, frame: u64) {
    // The frame each budget belongs to, and what was waited of it.
    static WAITS: [Mutex<FrameWait>; 2] = [const { Mutex::new(FrameWait::new(0)) }; 2];
    static TOLD: AtomicBool = AtomicBool::new(false);
    let class = class_of(p, screens_first());
    let budget = match class {
        Class::Screen => screen_budget(),
        Class::World => wait_budget(),
    };
    let sharing = sharing_from(shared_budget(), deadline_on());
    if !TOLD.load(Ordering::Relaxed) && !TOLD.swap(true, Ordering::Relaxed) {
        tracing::info!(
            ?sharing,
            ms = wait_budget().as_millis() as u64,
            screen_ms = screen_budget().as_millis() as u64,
            once = wait_once(),
            "how frames wait for host pipelines not made yet, as at the first wait (LEONIDA_AB can change it later; Deadline: the waits of a frame counted once; Reserved: LEONIDA_PIPELINE_WAIT_DEADLINE=0; PerThread: LEONIDA_PIPELINE_WAIT_SHARED=0)"
        );
    }
    wait_in(p, frame, &WAITS[class as usize], &QUEUE, budget, sharing, class == Class::Screen);
}

/// [`wait`], with the waits `waits` of the frame's budget `budget` (that of
/// the passes over the screen if `screen`), and the `queue` in which `p` is
/// moved forward.
fn wait_in(
    p: &Pending,
    frame: u64,
    waits: &Mutex<FrameWait>,
    queue: &Mutex<Queue>,
    budget: Duration,
    sharing: Sharing,
    screen: bool,
) {
    wait_with(p, frame, waits, budget, sharing, screen, &Real { p, queue });
}

/// What [`wait_with`] reads the time from and waits with: in the title, the
/// clock and [`until_made`] ([`Real`]).
trait Waiting {
    /// The time now.
    fn now(&self) -> Instant;
    /// Waits up to `left` for the pipeline to be made; how long it took.
    fn until_made(&self, left: Duration) -> Duration;
}

/// The title's [`Waiting`]: the clock, and the wait for `p`, moved forward
/// in `queue`.
struct Real<'a> {
    p: &'a Pending,
    queue: &'a Mutex<Queue>,
}

impl Waiting for Real<'_> {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn until_made(&self, left: Duration) -> Duration {
        until_made(self.p, left, self.queue)
    }
}

/// [`wait_in`], with the time and the wait of `how`.
fn wait_with(
    p: &Pending,
    frame: u64,
    waits: &Mutex<FrameWait>,
    budget: Duration,
    sharing: Sharing,
    screen: bool,
    how: &impl Waiting,
) {
    if budget.is_zero() {
        return;
    }
    let once = wait_once();
    // LOCAL: what is left of this pipeline's own budget ([`wait_once`]).
    let own = if once {
        budget.saturating_sub(billed(p, how.now()))
    } else {
        Duration::MAX
    };
    if own.is_zero() {
        return;
    }
    // Each begin and end is timed under the lock of the count it goes into
    // ([`Waited`]), so that the count is told them in the order of their
    // times. Read before the lock, a time could be told after a later one (the
    // thread stopped in between), and an end then gave back time others had
    // waited. A wait counts until its end is timed.
    let (left, joined) = {
        let mut frame_waits = waits.lock().unwrap_or_else(|e| e.into_inner());
        frame_waits.take(frame, how.now(), budget, own, sharing)
    };
    if left.is_zero() {
        return;
    }
    if once {
        let mut charged = p.waits.lock().unwrap_or_else(|e| e.into_inner());
        charged.begin(how.now());
    }
    let took = how.until_made(left);
    let waited = took.min(left);
    // Told by the wait that ends the last one under way, once past the budget.
    let past = once && {
        let mut charged = p.waits.lock().unwrap_or_else(|e| e.into_inner());
        let before = charged.spent;
        charged.end(how.now());
        before < budget && charged.spent >= budget
    };
    {
        let mut frame_waits = waits.lock().unwrap_or_else(|e| e.into_inner());
        frame_waits.give_back(joined, how.now(), left, waited, sharing);
    }
    if past && p.made.get().is_none() {
        tracing::info!(
            shaders = ?p.shaders,
            ms = budget.as_millis() as u64,
            "a pipeline not made within its wait: its draws are dropped until it is (LEONIDA_PIPELINE_WAIT_ONCE=0: waited for every frame)"
        );
    }
    if screen && waited > Duration::from_millis(500) {
        tracing::info!(
            ms = waited.as_millis() as u64,
            made = p.made.get().is_some(),
            shaders = ?p.shaders,
            "a pass over the screen was waited for (LEONIDA_SCREEN_WAIT_MS=0: dropped past half a second a frame)"
        );
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(crate::copystat::C::PipelineWaitUs, took.as_micros() as u64);
}

/// What `p` has been waited for by `now` ([`wait_once`]).
fn billed(p: &Pending, now: Instant) -> Duration {
    p.waits.lock().unwrap_or_else(|e| e.into_inner()).at(now)
}

/// Waits up to `left` for `p` to be made, moved in `queue` before the others
/// asked for first ([`await_first`]); how long it took.
fn until_made(p: &Pending, left: Duration, queue: &Mutex<Queue>) -> Duration {
    // Before the promotion: the queue's lock it may wait for is part of this
    // wait, not on top of it.
    let started = Instant::now();
    if await_first() {
        promote_in(queue, p);
    }
    // The worker making it runs at the title's priority meanwhile ([`boost`]).
    let boosted = boosting();
    if boosted {
        wait_begins(p, set_maker_priority);
    }
    let (lock, done) = &DONE;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    while p.made.get().is_none() {
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        held = done.wait_timeout(held, rest).unwrap_or_else(|e| e.into_inner()).0;
    }
    drop(held);
    if boosted {
        wait_ends(p, set_maker_priority);
    }
    started.elapsed()
}

/// Workers raised to the title's priority for a waiting draw, since the start.
static BOOSTED: AtomicU64 = AtomicU64::new(0);

/// `LEONIDA_PIPELINE_BOOST=1` (off by default): the worker making a pipeline
/// a draw waits for runs at the title's own priority while the draw waits.
/// Workers run at the lowest priority, below every title thread: at world entry the title keeps every core busy, and a
/// recording thread waiting for a pipeline (up to `LEONIDA_PIPELINE_WAIT_MS`
/// of its frame) can stall behind a starved worker for what a library load
/// does in milliseconds. The waiting thread does nothing meanwhile, so the
/// worker takes its share; the priority goes back when the wait ends, or at
/// the worker's next pipeline.
fn boosting() -> bool {
    crate::asked!("LEONIDA_PIPELINE_BOOST")
}

/// A worker's own priority between boosts.
fn base_priority(screens_only: bool) -> i32 {
    use windows_sys::Win32::System::Threading::{THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_LOWEST};
    if !screens_only && lowest_workers() { THREAD_PRIORITY_LOWEST } else { THREAD_PRIORITY_BELOW_NORMAL }
}

/// Whether workers run at the lowest priority (the switch of [`spawn_worker`]), read once:
/// [`base_priority`] runs at every lowering of a boosted worker.
fn lowest_workers() -> bool {
    static LOWEST: OnceLock<bool> = OnceLock::new();
    *LOWEST.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_LOWEST").is_none_or(|v| v != "0"))
}

/// Serializes the count of waiting draws with the priority change it asks for: a wait that ends
/// (the count falls to 0, the worker is lowered) and one that begins (0 to 1, the worker is
/// raised) at the same time would otherwise set the two in the opposite order, leaving the
/// worker lowered under a draw that waits. Taken only with [`boosting`]: a worker taking its
/// next pipeline reads the count under it too.
static BOOST_ORDER: Mutex<()> = Mutex::new(());

/// A draw begins to wait for `p`: the first one raises its maker (through `set`).
///
/// Ported from Darner (https://git.gtahub.st/TrustNo1/Darner, commit 75441c1,
/// crates/darner-gpu/src/pipeline/make.rs: `boost`), GPL-3.0-or-later, the count and the change
/// made one step here.
fn wait_begins(p: &Pending, set: impl Fn(&Pending, bool)) {
    let _order = BOOST_ORDER.lock().unwrap_or_else(|e| e.into_inner());
    if p.waiters.fetch_add(1, Ordering::SeqCst) == 0 {
        set(p, true);
    }
}

/// A draw ends its wait for `p`: the last one lowers its maker again, if it is not made.
fn wait_ends(p: &Pending, set: impl Fn(&Pending, bool)) {
    let _order = BOOST_ORDER.lock().unwrap_or_else(|e| e.into_inner());
    if p.waiters.fetch_sub(1, Ordering::SeqCst) == 1 && p.made.get().is_none() {
        set(p, false);
    }
}

fn set_maker_priority(p: &Pending, up: bool) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenThread, SetThreadPriority, THREAD_PRIORITY_NORMAL, THREAD_SET_INFORMATION,
    };
    let maker = p.maker.load(Ordering::SeqCst);
    if maker == 0 {
        return;
    }
    let (id, screens_only) = (maker as u32, maker >> 32 != 0);
    // SAFETY: a thread of this process by id; the handle is closed here. A
    // worker that moved on meanwhile takes its base again at its next
    // pipeline.
    unsafe {
        // The full right: Wine refuses a priority change through a handle
        // with only the limited one, which Windows accepts.
        let thread = OpenThread(THREAD_SET_INFORMATION, 0, id);
        if thread.is_null() {
            return;
        }
        let priority = if up { THREAD_PRIORITY_NORMAL } else { base_priority(screens_only) };
        if SetThreadPriority(thread, priority) != 0 && up {
            let raised = BOOSTED.fetch_add(1, Ordering::Relaxed) + 1;
            if raised.is_power_of_two() {
                tracing::info!(
                    raised,
                    "workers raised to the title's priority for a draw waiting on their pipeline (LEONIDA_PIPELINE_BOOST)"
                );
            }
        }
        CloseHandle(thread);
    }
}

/// Whether a pipeline a frame waits for goes before the others asked for
/// ([`AWAITED`]). A draw's pipeline went to the back of the queue: on the
/// first visit to the world about 1,700 were queued at once (562 of them took
/// over a second each), and with the launcher's 10 s budget every frame waited
/// its whole budget for one that a thousand others stood before, then dropped
/// its draws anyway: 0.35 fps for three and a half minutes (RTX 3080, 8
/// workers). On by default; `LEONIDA_PIPELINE_AWAIT_FIRST=0`: in the order
/// asked, as before.
fn await_first() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_PIPELINE_AWAIT_FIRST").is_none_or(|v| v != "0"))
}

/// Moves `p`, asked for and not taken by a worker yet, to the front of its
/// list in `queue` as a frame begins to wait for it. (A frame waiting again
/// for one already moved or being made does not take the lock.)
fn promote_in(queue: &Mutex<Queue>, p: &Pending) {
    if p.queue_state.load(Ordering::Relaxed) == REQUESTED {
        queue.lock().unwrap_or_else(|e| e.into_inner()).promote(p);
    }
}

const NOT_QUEUED: u8 = 0;
const EARLY: u8 = 1;
const REQUESTED: u8 = 2;
/// Requested, and a frame waits for it: at the front of its list, after
/// those awaited before it ([`Queue::promote`]).
const AWAITED: u8 = 3;
const MAKING: u8 = 4;

/// How many workers may make pipelines at once that are known to take long
/// and that no draw has asked for: a quarter of them. On a fresh cache (a
/// change of the translator or the driver) the early list begins with
/// programs that take tens of seconds each: all 16 workers were in them
/// through the whole of the title's loading, 97 pipelines made in 20 s, and
/// the first minute and a half of the world ran at 0.5 to 1.6 s a frame,
/// dropping up to 2,900 draws a frame (run shaders-1).
/// `LEONIDA_PIPELINE_SLOW=0`: in the order the title creates them, as before.
fn slow_limit() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        if std::env::var_os("LEONIDA_PIPELINE_SLOW").is_some_and(|v| v == "0") {
            usize::MAX
        } else {
            (worker_count(None, std::thread::available_parallelism().map_or(2, |n| n.get())) / 4).max(1)
        }
    })
}

struct Queue {
    /// Requested passes over the screen: before all others, and the only ones
    /// [`SCREEN_WORKERS`] take.
    screen: VecDeque<Arc<Pending>>,
    early: VecDeque<Arc<Pending>>,
    /// Those of the early ones known to take long, and how many of them are
    /// being made ([`slow_limit`]).
    slow: VecDeque<Arc<Pending>>,
    slow_now: usize,
    requested: VecDeque<Arc<Pending>>,
    /// Siblings of a pipeline a draw asked for, queued ahead
    /// ([`warm_siblings`]): after the early and slow lists, and how many of
    /// them are being made ([`sibling_limit`]).
    siblings: VecDeque<Arc<Pending>>,
    siblings_now: usize,
}

impl Queue {
    const fn new() -> Self {
        Self {
            screen: VecDeque::new(),
            early: VecDeque::new(),
            slow: VecDeque::new(),
            slow_now: 0,
            requested: VecDeque::new(),
            siblings: VecDeque::new(),
            siblings_now: 0,
        }
    }

    /// Queues `p` as a sibling made ahead ([`warm_siblings`]), if it is not
    /// queued: whether it was.
    fn push_sibling(&mut self, p: &Arc<Pending>) -> bool {
        if p.queue_state
            .compare_exchange(NOT_QUEUED, EARLY, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            return false;
        }
        p.sibling.store(true, Ordering::Relaxed);
        self.siblings.push_back(p.clone());
        true
    }

    /// Queues an unrequested pipeline or promotes one queued at creation.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        let slow = slow_limit() != usize::MAX && super::library::slow(&p.key) && !p.queues_early_as_screen();
        self.push_as(p, priority, slow)
    }

    fn push_as(&mut self, p: &Arc<Pending>, priority: u8, slow: bool) -> Option<bool> {
        self.push_as_screen(p, priority, slow, p.queues_early_as_screen())
    }

    /// [`Queue::push_as`]; `early_screen`: `p` is a pass over the screen queued as such from its
    /// creation ([`Pending::queues_early_as_screen`]).
    fn push_as_screen(&mut self, p: &Arc<Pending>, priority: u8, slow: bool, early_screen: bool) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        p.queue_state.store(priority, Ordering::Relaxed);
        if early_screen {
            // In the screen list since its creation.
            if prev == NOT_QUEUED {
                self.screen.push_back(p.clone());
            }
        } else if priority == REQUESTED && p.screen && screens_first() {
            self.screen.push_back(p.clone());
        } else if priority == REQUESTED {
            self.requested.push_back(p.clone());
        } else if slow {
            self.slow.push_back(p.clone());
        } else {
            self.early.push_back(p.clone());
        }
        Some(prev == NOT_QUEUED)
    }

    /// Moves `p` from its place among those asked for to the front, after
    /// those awaited before it; whether it moved (not if a worker has it, it
    /// is not asked for, or it was moved already). Behind the earlier ones,
    /// not before them: with the shared budget their frames' waits have run
    /// out, but taking them in turn keeps any from waiting forever. It does
    /// not stop a make a worker has begun: the next free worker takes it.
    fn promote(&mut self, p: &Pending) -> bool {
        if p.queue_state.load(Ordering::Relaxed) != REQUESTED {
            return false;
        }
        let list = if p.screen && screens_first() {
            &mut self.screen
        } else {
            &mut self.requested
        };
        let Some(at) = list.iter().position(|q| std::ptr::eq(Arc::as_ptr(q), p)) else {
            return false;
        };
        let Some(q) = list.remove(at) else {
            return false;
        };
        q.queue_state.store(AWAITED, Ordering::Relaxed);
        let front = list
            .iter()
            .position(|q| q.queue_state.load(Ordering::Relaxed) != AWAITED)
            .unwrap_or(list.len());
        list.insert(front, q);
        true
    }

    fn pop(&mut self, screens_only: bool, slow_limit: usize) -> Option<Arc<Pending>> {
        // An early entry can have been promoted and claimed already.
        let unclaimed = |list: &mut VecDeque<Arc<Pending>>| {
            std::iter::from_fn(|| list.pop_front()).find(|p| p.queue_state.load(Ordering::Relaxed) == EARLY)
        };
        let mut p = self.screen.pop_front();
        if p.is_none() && !screens_only {
            p = self.requested.pop_front().or_else(|| unclaimed(&mut self.early));
            if p.is_none() && self.slow_now < slow_limit {
                p = unclaimed(&mut self.slow);
                if let Some(p) = &p {
                    p.was_slow.store(true, Ordering::Relaxed);
                    self.slow_now += 1;
                }
            }
            if p.is_none() && self.siblings_now < sibling_limit() {
                p = unclaimed(&mut self.siblings);
                if let Some(p) = &p {
                    p.was_sibling.store(true, Ordering::Relaxed);
                    self.siblings_now += 1;
                }
            }
        }
        let p = p?;
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Some(p)
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
static AVAILABLE: Condvar = Condvar::new();

/// Start or promote work for a draw without waiting behind the entire early
/// list. Queue changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    if p.queue_state.load(Ordering::Relaxed) >= priority {
        return;
    }
    if !workers() {
        if p.queue_state.swap(MAKING, Ordering::Relaxed) == NOT_QUEUED {
            p.make();
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = queue.push(p, priority) {
        if new {
            PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        // (One woken could be a worker that takes passes over the screen
        // alone: it would leave the pipeline to nobody.)
        AVAILABLE.notify_all();
    }
}

/// Workers that take any pipeline (not passes over the screen alone).
static GENERAL_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// How many siblings made ahead ([`warm_siblings`]) the workers make at once:
/// a quarter of them, at least one. A sibling is a guess: a driver compile of
/// one holds a worker for half a second or more, and a pipeline a draw then
/// asked for would wait for a worker.
fn sibling_limit() -> usize {
    (GENERAL_WORKERS.load(Ordering::Relaxed) / 4).max(1)
}

/// Workers that make passes over the screen alone, besides the others.
const SCREEN_WORKERS: usize = 2;

fn next(screens_only: bool) -> Arc<Pending> {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(p) = queue.pop(screens_only, slow_limit()) {
            return p;
        }
        queue = AVAILABLE.wait(queue).unwrap_or_else(|e| e.into_inner());
    }
}

/// As [`next`], for a worker that may have no work any more: an `extra` worker (`precompile_all_cores`) gives up,
/// with nothing taken, as soon as the hold on the title is over (checked under the queue's lock before each take, and
/// every 200 ms while it waits).
fn next_for(screens_only: bool, extra: bool) -> Option<Arc<Pending>> {
    if !extra {
        return Some(next(screens_only));
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if !precompiling() {
            return None;
        }
        if let Some(p) = queue.pop(screens_only, slow_limit()) {
            return Some(p);
        }
        queue = AVAILABLE
            .wait_timeout(queue, Duration::from_millis(200))
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// Stack of each pipeline worker: room for the driver's shader compiler,
/// which runs on it. On Windows this is reserved address space, committed
/// only as used; Wine commits the whole of it (see [`pipeline_stack`]).
const PIPELINE_STACK: usize = 64 << 20;

/// The stack a pipeline worker asks for, if not the default. None under Wine:
/// it maps a thread's whole stack as committed memory. With 64 MB stacks the
/// idle pool (10 to 18 workers) took 0.6 to 1.1 GiB of Linux commit, with 0.6
/// to 5 MiB of it resident.
fn pipeline_stack(wine: bool) -> Option<usize> {
    (!wine).then_some(PIPELINE_STACK)
}

/// Whether we run under Wine (its ntdll exports `wine_get_version`).
fn on_wine() -> bool {
    static WINE: OnceLock<bool> = OnceLock::new();
    *WINE.get_or_init(|| {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        // SAFETY: plain lookups in ntdll, always loaded.
        unsafe {
            let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
        }
    })
}

/// The thread builder of the pipeline worker at `slot`.
fn worker_builder(slot: usize) -> std::thread::Builder {
    let builder = std::thread::Builder::new().name(format!("leonida-pipelines-{slot}"));
    // The driver compiles pipelines on this thread, recursively: NVIDIA's
    // compiler (nvgpucomp64) overflowed the default 2 MB on a world compute
    // program and refused it as out of memory.
    match pipeline_stack(on_wine()) {
        Some(bytes) => builder.stack_size(bytes),
        None => builder,
    }
}

/// How many workers make pipelines: `asked` (`LEONIDA_PIPELINE_WORKERS`, 1 to
/// 64), else two thirds of the logical processors, 2 to 16. They run below the
/// title's own threads, and a cold cache queues hundreds at once.
fn worker_count(asked: Option<usize>, processors: usize) -> usize {
    worker_count_for(asked, processors, false)
}

fn worker_count_for(asked: Option<usize>, processors: usize, limited_ram: bool) -> usize {
    match asked {
        Some(n) => n.clamp(1, 64),
        None if limited_ram => (processors * 3 / 4).clamp(2, 8),
        None => (processors * 2 / 3).clamp(2, 16),
    }
}

/// `LEONIDA_PRECOMPILE_ALL_CORES=1` (off by default, with `LEONIDA_PRECOMPILE_ALL=1`): while the title is held for the
/// precompilation of the book, every processor makes pipelines (workers beyond the usual count, idle outside the hold)
/// and the workers run at normal priority instead of below it. After the hold they go back. A worker the compiler's crash
/// replaces ([`worker_lost`]) is an extra one too (the flag is kept by slot, [`guard::is_extra`]). With
/// `LEONIDA_PIPELINE_BOOST=1` the priority is set at every pipeline: the hold's normal priority is given there too.
fn precompile_all_cores() -> bool {
    precompile_all() && crate::asked!("LEONIDA_PRECOMPILE_ALL_CORES")
}

/// The workers to add to `usual` for every processor to work (at most 32 in all).
fn extra_workers(usual: usize, processors: usize) -> usize {
    processors.clamp(usual, 32) - usual
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        let workers = worker_count_for(
            std::env::var("LEONIDA_PIPELINE_WORKERS")
                .ok()
                .and_then(|v| v.trim().parse().ok()),
            std::thread::available_parallelism().map_or(2, |n| n.get()),
            crate::residency::limited_host_ram(),
        );
        tracing::info!(workers, "pipeline workers");
        GENERAL_WORKERS.store(workers, Ordering::Relaxed);
        let screens = if screens_first() { SCREEN_WORKERS } else { 0 };
        guard::start(worker_lost);
        for i in 0..workers + screens {
            let slot = guard::next_slot();
            if spawn_worker(slot, i >= workers, false) {
                running = true;
            }
        }
        // More for the hold, every processor in all (`LEONIDA_PRECOMPILE_ALL_CORES=1`).
        if precompile_all_cores() {
            let processors = std::thread::available_parallelism().map_or(2, |n| n.get());
            let extra = extra_workers(workers, processors);
            tracing::info!(extra, "pipeline workers: more while the title is held (LEONIDA_PRECOMPILE_ALL_CORES=1)");
            for _ in 0..extra {
                let slot = guard::next_slot();
                spawn_worker(slot, false, true);
            }
        }
        running
    })
}

/// Starts one worker: one for passes over the screen alone, or one of the
/// others. The guard gives it a slot, and another worker takes its place if
/// the driver's compiler crashes under it ([`worker_lost`]).
fn spawn_worker(slot: usize, screens_only: bool, extra: bool) -> bool {
    guard::set_extra(slot, extra);
    let spawned = worker_builder(slot)
        .spawn(move || {
            guard::attach(slot);
            // Below the title's own threads (loading, recording),
            // and the streaming one, which is below normal itself
            // (`LEONIDA_PIPELINE_LOWEST=0`: level with it, as before).
            let all_cores = precompile_all_cores();
            let lowest = !screens_only && lowest_workers();
            // SAFETY: a plain call on our own thread.
            unsafe {
                use windows::Win32::System::Threading::*;
                let priority = if lowest { THREAD_PRIORITY_LOWEST } else { THREAD_PRIORITY_BELOW_NORMAL };
                let _ = SetThreadPriority(GetCurrentThread(), priority);
            }
            // The thread's id for [`Pending::maker`], and its own priority between boosts.
            let me = {
                use windows::Win32::System::Threading::GetCurrentThreadId;
                // SAFETY: a plain call.
                u64::from(unsafe { GetCurrentThreadId() }) | (u64::from(screens_only) << 32)
            };
            // Whether a boost may have left this thread above its base.
            let mut raised = false;
            // Whether the hold on the title has put this thread at normal priority (`precompile_all_cores`).
            let mut held_up = false;
            loop {
                if extra && !precompiling() {
                    // Only for the hold.
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let Some(p) = next_for(screens_only, extra) else { continue };
                // Judged after the take, which may have waited through the end of the hold.
                let held = all_cores && precompiling();
                if boosting() {
                    // Set at every pipeline: a waiting draw may have raised this thread during the last one.
                    // (Under the order of the waits: a draw begins to wait before or after this, not
                    // between the count read here and the priority set.)
                    let _order = BOOST_ORDER.lock().unwrap_or_else(|e| e.into_inner());
                    p.maker.store(me, Ordering::SeqCst);
                    let waited = p.waiters.load(Ordering::SeqCst) > 0;
                    if waited {
                        BOOSTED.fetch_add(1, Ordering::Relaxed);
                    }
                    // SAFETY: a plain call on our own thread.
                    unsafe {
                        use windows::Win32::System::Threading::*;
                        // (The boost sets the priority at every pipeline, so the hold's normal priority is given here too.)
                        let priority = if waited || held { THREAD_PRIORITY_NORMAL } else { THREAD_PRIORITY(base_priority(screens_only)) };
                        let _ = SetThreadPriority(GetCurrentThread(), priority);
                    }
                    held_up = held;
                    raised = true;
                } else if raised || held_up != held {
                    // BOOST was cut (LEONIDA_AB) after a boost: a draw that was waiting when it
                    // went off never lowers this thread (`wait_ends` is not called without it),
                    // so the lowering always happens here. Also where the hold's priority begins or ends.
                    raised = false;
                    held_up = held;
                    // SAFETY: a plain call on our own thread.
                    unsafe {
                        use windows::Win32::System::Threading::*;
                        let priority = if held { THREAD_PRIORITY_NORMAL } else { THREAD_PRIORITY(base_priority(screens_only)) };
                        let _ = SetThreadPriority(GetCurrentThread(), priority);
                    }
                }
                {
                    // (If the compiler crashes in here this thread never
                    // returns: `worker_lost` does what follows for it.)
                    let _compile = guard::Compile::begin(slot, &p, screens_only);
                    p.make();
                }
                p.maker.store(0, Ordering::SeqCst);
                give_back(&QUEUE, &p);
                if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
                    drained();
                } else {
                    super::library::save(false);
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "no pipeline worker");
        false
    } else {
        true
    }
}

/// A worker has made `p`: the place it held among the slow ones being made
/// ([`slow_limit`]) or the siblings being made ([`sibling_limit`]) goes back
/// to `queue`, and the workers waiting for one are woken. Once: a pipeline
/// let go ([`Pending::lets_go`]) is made again when a draw asks for it, from
/// the requested list, and that making held no place. Given back twice, the
/// count of slow ones wrapped (no overflow checks in release) and the slow
/// list was never served again.
fn give_back(queue: &Mutex<Queue>, p: &Pending) {
    let (slow, sibling) = (p.was_slow.swap(false, Ordering::Relaxed), p.was_sibling.swap(false, Ordering::Relaxed));
    if slow || sibling {
        let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
        if slow {
            queue.slow_now = queue.slow_now.saturating_sub(1);
        }
        queue.siblings_now -= usize::from(sibling);
        AVAILABLE.notify_all();
    }
}

/// The worker at `slot` is gone with the pipeline it was making: the
/// driver's compiler crashed on it. [`guard`] names the pipeline in
/// `warm-bad.txt`, the claim it held is given back and its waiters hear it
/// has none, the counts the worker held are given back, and another worker
/// takes its place.
///
/// It takes no lock the parked worker could hold: the claim is the atomic
/// ([`Pending::release_claim`]), the waiters' mutex is only taken after a
/// build returns ([`Pending::built`]), the frame's wait is not woken here
/// (its waiters time out, and the pipeline is final), the pipeline library
/// is not saved (a worker may crash inside a library call), and the queue
/// lock below is not held while a pipeline is made ([`next`] lets it go
/// first).
fn worker_lost(slot: usize, p: Arc<Pending>, screens_only: bool) {
    let (address, rip) = guard::fault(slot);
    tracing::error!(
        pipeline = %p.key,
        shaders = ?p.shaders,
        rip = %format!("{rip:#x}"),
        address = %format!("{address:#x}"),
        "the driver's compiler crashed making a pipeline: it is left out, the worker is replaced"
    );
    if p.claim.load(Ordering::Acquire) == slot + 1 {
        guard::note_bad(&p.key, &format!("ended the compiler in a run: {:?}", p.shaders));
        // The claim stays with the parked worker until the pipeline is final:
        // a waiter that claimed it in between would win the `set` below and
        // its pipeline would be dropped.
        let _ = p.made.set(None);
        p.release_claim(slot);
    } else {
        tracing::warn!(
            pipeline = %p.key,
            "the compiler crashed under a worker that was not building this pipeline: it is not named bad"
        );
    }
    if p.was_slow.swap(false, Ordering::Relaxed) {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        queue.slow_now = queue.slow_now.saturating_sub(1);
        AVAILABLE.notify_all();
    }
    if p.was_sibling.swap(false, Ordering::Relaxed) {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        queue.siblings_now = queue.siblings_now.saturating_sub(1);
        AVAILABLE.notify_all();
    }
    WAITING.fetch_sub(1, Ordering::Relaxed);
    // (No save here: the library's locks may be the parked worker's, and the
    // next pipeline made saves anyway.)
    if !spawn_worker(slot, screens_only, guard::is_extra(slot)) {
        tracing::warn!("no worker to take the place of the one the compiler crashed under");
    }
}

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: logged after a batch of 10 or more, and
/// the cache saved (at most every 20 s).
fn drained() {
    use super::library::{EARLY, LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        let (made, loaded, started_early) =
            (MADE.load(Ordering::Relaxed), LOADED.load(Ordering::Relaxed), EARLY.load(Ordering::Relaxed));
        if let_go_warmed() {
            // (One look at the process's memory, and only with the switch on.)
            let (let_go, kept_graphics, private_mb) = kept_counts();
            tracing::info!(made, loaded, started_early, let_go, kept_graphics, private_mb, "host pipelines all made");
        } else {
            tracing::info!(made, loaded, started_early, "host pipelines all made");
        }
    }
    super::library::save(false);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    /// The glass prepass is left out on AMD cards only, and `LEONIDA_AMD_GLASS_PREPASS=1` keeps
    /// it without reading the card.
    #[test]
    fn the_glass_prepass_is_left_out_on_amd_cards_only() {
        use std::ffi::OsStr;
        const NVIDIA: u32 = 0x10DE;
        const INTEL: u32 = 0x8086;
        assert_eq!(super::AMD_GLASS_PREPASS, "cad3ecfdcdcf2a7d");
        for keep in [None, Some(OsStr::new("0")), Some(OsStr::new("")), Some(OsStr::new("yes"))] {
            assert!(super::glass_prepass_left_out(keep, || Some(super::AMD)), "{keep:?}");
            for vendor in [Some(NVIDIA), Some(INTEL), None] {
                assert!(!super::glass_prepass_left_out(keep, || vendor), "{keep:?} {vendor:?}");
            }
        }
        let one = Some(OsStr::new("1"));
        assert!(!super::glass_prepass_left_out(one, || panic!("1 must not read the card")));
    }

    use super::*;

    /// The driver's compiler runs on the worker and recursed past the default
    /// 2 MB on NVIDIA: a worker must reserve the whole of `PIPELINE_STACK`.
    #[test]
    fn pipeline_workers_reserve_a_64_mb_stack() {
        use windows::Win32::System::Threading::GetCurrentThreadStackLimits;
        let reserved = worker_builder(0)
            .spawn(|| {
                let (mut low, mut high) = (0usize, 0usize);
                // SAFETY: both pointers are to locals that live through the call.
                unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
                high - low
            })
            .expect("a worker thread")
            .join()
            .expect("the stack limits");
        if on_wine() {
            assert!(reserved < PIPELINE_STACK, "stack of {reserved} bytes under Wine");
            return;
        }
        assert!(reserved >= PIPELINE_STACK, "stack of {reserved} bytes");
        assert_eq!(PIPELINE_STACK, 64 << 20);
    }

    /// Wine commits a whole stack, so a worker there keeps the default one.
    #[test]
    fn wine_workers_keep_the_default_stack() {
        assert_eq!(pipeline_stack(true), None);
        assert_eq!(pipeline_stack(false), Some(PIPELINE_STACK));
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A pipeline no worker will make (taken, as by a worker that does not
    /// finish): a wait for it runs to its end.
    fn never_made() -> Arc<Pending> {
        let p = Pending::new(Vec::new(), None);
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Arc::new(p)
    }

    /// Waits until a thread waits in `waits` (failing past ten seconds).
    fn until_waiting(waits: &Mutex<FrameWait>) {
        let began = Instant::now();
        while waits.lock().unwrap().waited.waiting == 0 {
            assert!(began.elapsed() < Duration::from_secs(10), "no thread began to wait");
            std::thread::yield_now();
        }
    }

    /// With both switches at their default (on) the waits of a frame count
    /// once; `LEONIDA_PIPELINE_WAIT_DEADLINE=0` reserves, and
    /// `LEONIDA_PIPELINE_WAIT_SHARED=0` counts per thread whatever the other.
    #[test]
    fn the_switches_choose_how_a_frame_shares_its_budget() {
        assert_eq!(sharing_from(true, true), Sharing::Deadline);
        assert_eq!(sharing_from(true, false), Sharing::Reserved);
        assert_eq!(sharing_from(false, true), Sharing::PerThread);
        assert_eq!(sharing_from(false, false), Sharing::PerThread);
    }

    /// Waits at the same time count once: what passed while one at least
    /// was under way.
    #[test]
    fn waits_at_the_same_time_count_once() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut w = Waited::new();
        w.begin(at(0));
        w.begin(at(50));
        assert_eq!(w.at(at(100)), ms(100));
        w.end(at(200));
        assert_eq!(w.at(at(250)), ms(250), "one still waits");
        w.end(at(300));
        assert_eq!(w.at(at(900)), ms(300), "none waits: the time does not count");
        w.begin(at(1000));
        w.end(at(1100));
        assert_eq!((w.at(at(2000)), w.waiting), (ms(400), 0));
    }

    /// Threads recording one frame wait to one deadline while their waits
    /// overlap: the second to wait is left what is left of the first's, not
    /// nothing (the reservation gave the first all of the budget) and not a
    /// budget of its own.
    #[test]
    fn threads_of_a_frame_wait_to_one_deadline() {
        let (budget, t0) = (ms(500), Instant::now());
        let mut w = FrameWait::new(0);
        let take =
            |w: &mut FrameWait, at, own| w.take(42, t0 + ms(at), budget, own, Sharing::Deadline);
        assert_eq!(take(&mut w, 0, budget), (budget, 42));
        assert_eq!(take(&mut w, 100, budget), (ms(400), 42));
        // Its own budget ([`wait_once`]) still holds a thread back.
        assert_eq!(take(&mut w, 100, ms(50)), (ms(50), 42));
        // The first ends early: the others wait on, and so does the count.
        w.give_back(42, t0 + ms(150), budget, ms(150), Sharing::Deadline);
        assert_eq!(take(&mut w, 200, budget), (ms(300), 42));
        assert_eq!(take(&mut w, 600, budget), (Duration::ZERO, 42));
    }

    /// The time a thread records between two waits is not counted: only
    /// that during which one thread at least waited.
    #[test]
    fn the_time_between_waits_is_not_counted() {
        let (budget, t0) = (ms(500), Instant::now());
        let mut w = FrameWait::new(0);
        let at = |n| t0 + ms(n);
        assert_eq!(w.take(42, at(0), budget, budget, Sharing::Deadline), (budget, 42));
        w.give_back(42, at(100), budget, ms(100), Sharing::Deadline);
        assert_eq!(w.take(42, at(1100), budget, budget, Sharing::Deadline), (ms(400), 42));
        w.give_back(42, at(1500), ms(400), ms(400), Sharing::Deadline);
        assert_eq!(w.take(42, at(1600), budget, budget, Sharing::Deadline), (Duration::ZERO, 42));
    }

    /// andrew-ai's case (review of pull request 3000) on the count itself: A
    /// waits 0-20 ms, B 10-85 ms, and A's end is told after B's. What has been
    /// waited is what passed while one at least waited, 85 ms, whatever the
    /// order the ends are told in: an end older than the latest time the count
    /// has seen gives back nothing.
    #[test]
    fn an_older_end_gives_back_nothing() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut w = Waited::new();
        w.begin(at(0));
        w.begin(at(10));
        w.end(at(85));
        w.end(at(20));
        assert_eq!((w.at(at(86)), w.waiting), (ms(85), 0), "85 ms were waited");
    }

    /// Nor is a time counted twice: a wait told to begin at a time older than
    /// the latest the count has seen begins at that latest. (With the times
    /// read under the count's lock, a begin is never older: a guard only.)
    #[test]
    fn an_older_begin_counts_no_time_twice() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut w = Waited::new();
        w.begin(at(0));
        w.end(at(85));
        w.begin(at(50));
        w.end(at(95));
        assert_eq!(w.at(at(100)), ms(95), "waited 0-85 and 50-95: 95 ms");
    }

    /// An end older than a begin told before it is taken at that begin: A
    /// begins at 0 and B at 50, and their ends come with older times, 30 and
    /// 40. Waited: 0-50.
    #[test]
    fn an_end_older_than_a_begin_gives_back_nothing() {
        let t0 = Instant::now();
        let at = |n| t0 + ms(n);
        let mut w = Waited::new();
        w.begin(at(0));
        w.begin(at(50));
        w.end(at(30));
        w.end(at(40));
        assert_eq!((w.at(at(60)), w.waiting), (ms(50), 0));
    }

    /// andrew-ai's case through the frame's count: B's end at 85 ms told before
    /// A's at 20, a wait that begins at 86 ms is left 15 ms of 100, not 80.
    #[test]
    fn an_older_end_gives_back_nothing_to_the_frame() {
        let (budget, t0) = (ms(100), Instant::now());
        let at = |n| t0 + ms(n);
        let mut w = FrameWait::new(0);
        let take = |w: &mut FrameWait, n| w.take(9, at(n), budget, budget, Sharing::Deadline);
        assert_eq!(take(&mut w, 0), (budget, 9));
        assert_eq!(take(&mut w, 10), (ms(90), 9));
        w.give_back(9, at(85), ms(90), ms(75), Sharing::Deadline);
        w.give_back(9, at(20), budget, ms(20), Sharing::Deadline);
        assert_eq!(take(&mut w, 86), (ms(15), 9));
    }

    /// The same through a pipeline's own count ([`wait_once`]): charged 85 ms,
    /// not 20.
    #[test]
    fn an_older_end_gives_back_nothing_to_the_pipeline() {
        let (p, t0) = (never_made(), Instant::now());
        let at = |n| t0 + ms(n);
        {
            let mut w = p.waits.lock().unwrap();
            w.begin(at(0));
            w.begin(at(10));
            w.end(at(85));
            w.end(at(20));
        }
        assert_eq!(billed(&p, at(86)), ms(85));
    }

    /// A thread that sampled an older frame before taking the lock does not
    /// open that frame's budget again (pull request 2601), and joins the
    /// newer frame's waits instead of not waiting at all: it waits now, in
    /// the newer frame's time.
    #[test]
    fn older_frames_cannot_reopen_a_pipeline_wait_budget() {
        let (budget, t0) = (ms(500), Instant::now());
        let mut w = FrameWait::new(0);
        let take = |w: &mut FrameWait, frame, at| {
            w.take(frame, t0 + ms(at), budget, budget, Sharing::Deadline)
        };
        assert_eq!(take(&mut w, 42, 0), (budget, 42));
        assert_eq!(take(&mut w, 41, 100), (ms(400), 42));
        assert_eq!(take(&mut w, 42, 200), (ms(300), 42));
        // The next frame has a budget of its own; a thread still on the one
        // before joins it, and what ends in the frame before leaves it be.
        assert_eq!(take(&mut w, 43, 300), (budget, 43));
        assert_eq!(take(&mut w, 42, 400), (ms(400), 43));
        w.give_back(42, t0 + ms(450), ms(400), ms(350), Sharing::Deadline);
        assert_eq!(w.waited.waiting, 2);
    }

    /// `LEONIDA_PIPELINE_WAIT_DEADLINE=0` and `LEONIDA_PIPELINE_WAIT_SHARED=0`
    /// count the frame's budget as before.
    #[test]
    fn the_switches_off_count_the_budget_as_before() {
        let (budget, t0) = (ms(500), Instant::now());
        for sharing in [Sharing::Reserved, Sharing::PerThread] {
            let mut w = FrameWait::new(0);
            assert_eq!(w.take(42, t0, budget, budget, sharing).0, budget);
            if sharing == Sharing::PerThread {
                // Without a reservation, the wait is charged when it finishes.
                w.give_back(42, t0, budget, budget, sharing);
            }
            assert_eq!(w.take(41, t0, budget, budget, sharing).0, Duration::ZERO);
            assert_eq!(w.take(42, t0, budget, budget, sharing).0, Duration::ZERO);
            assert_eq!(w.take(43, t0, budget, budget, sharing).0, budget);
        }
        // The reservation gives back what a wait did not use.
        let mut w = FrameWait::new(0);
        assert_eq!(w.take(7, t0, budget, budget, Sharing::Reserved).0, budget);
        w.give_back(7, t0, budget, ms(100), Sharing::Reserved);
        assert_eq!(w.take(7, t0, budget, budget, Sharing::Reserved).0, ms(400));
    }

    /// Two threads of one frame wait at once for pipelines not made: both
    /// wait, the second to the first's deadline, so that the frame waits its
    /// budget once.
    #[test]
    fn overlapping_waits_cost_the_frame_its_budget_once() {
        let budget = ms(600);
        let (waits, queue) = (Mutex::new(FrameWait::new(0)), Mutex::new(Queue::new()));
        let (a, b) = (never_made(), never_made());
        let began = Instant::now();
        let (first, second) = std::thread::scope(|s| {
            let first = s.spawn(|| {
                let t = Instant::now();
                wait_in(&a, 9, &waits, &queue, budget, Sharing::Deadline, false);
                t.elapsed()
            });
            until_waiting(&waits);
            std::thread::sleep(ms(200));
            let t = Instant::now();
            wait_in(&b, 9, &waits, &queue, budget, Sharing::Deadline, false);
            let second = t.elapsed();
            (first.join().unwrap(), second)
        });
        let together = began.elapsed();
        assert!(first >= budget, "the first waits the budget: {first:?}");
        assert!(second >= ms(100), "the second is not left with nothing: {second:?}");
        assert!(second < ms(500), "the second waits to the first's deadline: {second:?}");
        assert!(together < budget + ms(300), "the frame waits its budget once: {together:?}");
    }

    /// A pipeline that two threads wait for together is charged the time it
    /// was waited for once ([`wait_once`]), not the threads' time added up.
    #[test]
    fn a_pipeline_is_charged_the_time_it_was_waited_for_once() {
        let budget = ms(300);
        let (waits, queue) = (Mutex::new(FrameWait::new(0)), Mutex::new(Queue::new()));
        let p = never_made();
        std::thread::scope(|s| {
            let first =
                s.spawn(|| wait_in(&p, 9, &waits, &queue, budget, Sharing::Deadline, false));
            until_waiting(&waits);
            wait_in(&p, 9, &waits, &queue, budget, Sharing::Deadline, false);
            first.join().unwrap();
        });
        let charged = billed(&p, Instant::now());
        let once = budget..budget + ms(150);
        assert!(once.contains(&charged), "charged {charged:?} for {budget:?}");
    }

    /// The time two threads, [`A`] and [`B`], read in [`wait_with`], and when
    /// their waits end: as the test says. A is stopped once, as the system may
    /// stop a thread anywhere, where the test says ([`Stop`]), until the test
    /// lets it go.
    struct Script {
        t0: Instant,
        scene: Mutex<Scene>,
        moved: Condvar,
    }

    #[derive(Default)]
    struct Scene {
        /// The time, in ms from `t0`.
        now: u64,
        /// What each thread's wait was left, once it waits; whether it may end.
        left: [Option<Duration>; 2],
        ends: [bool; 2],
        /// A is stopped; it may go on.
        stopped: bool,
        go: bool,
    }

    const A: usize = 0;
    const B: usize = 1;

    impl Script {
        fn new() -> Self {
            Self {
                t0: Instant::now(),
                scene: Mutex::new(Scene::default()),
                moved: Condvar::new(),
            }
        }

        fn at(&self, n: u64) -> Instant {
            self.t0 + ms(n)
        }

        fn change(&self, f: impl FnOnce(&mut Scene)) {
            f(&mut self.scene.lock().unwrap());
            self.moved.notify_all();
        }

        fn set(&self, n: u64) {
            self.change(|s| s.now = n);
        }

        /// Waits until `holds` of the scene, for at most `limit`; whether it did.
        fn within(&self, limit: Duration, holds: impl Fn(&Scene) -> bool) -> bool {
            let began = Instant::now();
            let mut scene = self.scene.lock().unwrap();
            while !holds(&scene) {
                let rest = limit.saturating_sub(began.elapsed());
                if rest.is_zero() {
                    return false;
                }
                scene = self.moved.wait_timeout(scene, rest).unwrap().0;
            }
            true
        }

        /// As [`Script::within`], failing past ten seconds.
        fn until(&self, what: &str, holds: impl Fn(&Scene) -> bool) {
            assert!(self.within(Duration::from_secs(10), holds), "{what}");
        }

        /// A is stopped until the test lets it go, for at most `limit`.
        fn stop(&self, limit: Duration) {
            self.change(|s| s.stopped = true);
            self.within(limit, |s| s.go);
        }
    }

    /// Where A is stopped after its wait: just after it reads the time for the
    /// end of the frame's count, or of the pipeline's own, or as soon as its
    /// wait ends, before it reads the time at all.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Stop {
        Frame,
        Pipeline,
        Wait,
    }

    /// A thread of the [`Script`] waiting for `p` in the frame's waits `waits`.
    struct Actor<'a> {
        script: &'a Script,
        who: usize,
        stop: Stop,
        p: &'a Pending,
        waits: &'a Mutex<FrameWait>,
        /// Its wait has ended; A has been stopped.
        ended: Cell<bool>,
        stopped: Cell<bool>,
    }

    impl Waiting for Actor<'_> {
        fn now(&self) -> Instant {
            let script = self.script;
            let now = script.at(script.scene.lock().unwrap().now);
            // The reading that times the end A is stopped at: its first after
            // its wait that is either under that count's lock or under no lock
            // of either count. (B holds neither when A reads, in every script:
            // `try_lock` cannot tell A's lock from B's.)
            if self.who == A && self.ended.get() && !self.stopped.get() && self.stop != Stop::Wait {
                let frame = self.waits.try_lock().is_err();
                let pipeline = self.p.waits.try_lock().is_err();
                let about = match self.stop {
                    Stop::Frame => frame,
                    _ => pipeline,
                };
                if about || !(frame || pipeline) {
                    self.stopped.set(true);
                    // Holding the lock, A goes on alone after a while: B
                    // cannot go on behind it. Holding none, it waits for the
                    // test.
                    let limit = if about {
                        ms(500)
                    } else {
                        Duration::from_secs(10)
                    };
                    script.stop(limit);
                }
            }
            now
        }

        fn until_made(&self, left: Duration) -> Duration {
            let script = self.script;
            let began = script.scene.lock().unwrap().now;
            script.change(|s| s.left[self.who] = Some(left));
            script.until("the test ends the wait", |s| s.ends[self.who]);
            self.ended.set(true);
            if self.who == A && self.stop == Stop::Wait {
                self.stopped.set(true);
                script.stop(Duration::from_secs(10));
            }
            ms(script.scene.lock().unwrap().now - began)
        }
    }

    /// Thread `who` of `script` waits for `p` in `waits`, frame 9, budget
    /// 100 ms, the frame's waits counted once (and a pipeline's own budget
    /// counted, as by default: `LEONIDA_PIPELINE_WAIT_ONCE` unset).
    fn act(script: &Script, who: usize, stop: Stop, p: &Pending, waits: &Mutex<FrameWait>) {
        let actor = Actor {
            script,
            who,
            stop,
            p,
            waits,
            ended: Cell::new(false),
            stopped: Cell::new(false),
        };
        wait_with(p, 9, waits, ms(100), Sharing::Deadline, false, &actor);
    }

    /// andrew-ai's case through [`wait_with`]: A waits 0-20 ms and B 10-85 ms,
    /// and A, stopped where `stop` says, goes on after B has ended (or, holding
    /// the lock B waits for, before). Read before the lock, A's time of 20 ms
    /// was told after B's 85 and gave back B's time.
    fn a_wait_told_after_a_later_one(
        stop: Stop,
        a: (&Pending, &Mutex<FrameWait>),
        b: (&Pending, &Mutex<FrameWait>),
    ) -> Script {
        let script = Script::new();
        std::thread::scope(|s| {
            let first = s.spawn(|| act(&script, A, stop, a.0, a.1));
            script.until("A waits", |s| s.left[A].is_some());
            script.set(10);
            let second = s.spawn(|| act(&script, B, stop, b.0, b.1));
            script.until("B waits", |s| s.left[B].is_some());
            script.set(20);
            script.change(|s| s.ends[A] = true);
            script.until("A is stopped", |s| s.stopped);
            script.set(85);
            script.change(|s| s.ends[B] = true);
            second.join().unwrap();
            script.change(|s| s.go = true);
            first.join().unwrap();
        });
        script
    }

    #[test]
    fn an_end_told_late_gives_back_nothing_to_the_frame() {
        let waits = Mutex::new(FrameWait::new(0));
        let (pa, pb) = (never_made(), never_made());
        let script = a_wait_told_after_a_later_one(Stop::Frame, (&pa, &waits), (&pb, &waits));
        let left = waits
            .lock()
            .unwrap()
            .take(9, script.at(86), ms(100), ms(100), Sharing::Deadline)
            .0;
        assert_eq!(left, ms(15), "the frame's waits lasted 85 ms of its 100");
    }

    #[test]
    fn an_end_told_late_gives_back_nothing_to_the_pipeline() {
        let (wa, wb) = (Mutex::new(FrameWait::new(0)), Mutex::new(FrameWait::new(0)));
        let p = never_made();
        let script = a_wait_told_after_a_later_one(Stop::Pipeline, (&p, &wa), (&p, &wb));
        assert_eq!(
            billed(&p, script.at(86)),
            ms(85),
            "the pipeline was waited for 85 ms"
        );
    }

    /// merzleckeier's case through [`wait_with`]: A waits 0-10 ms and is
    /// stopped where `stop` says; B begins to wait at 40 ms, A goes on (or,
    /// holding the lock B waits for, has gone on before), B ends at 50.
    fn a_wait_told_after_the_next_began(
        stop: Stop,
        a: (&Pending, &Mutex<FrameWait>),
        b: (&Pending, &Mutex<FrameWait>),
    ) -> Script {
        let script = Script::new();
        std::thread::scope(|s| {
            let first = s.spawn(|| act(&script, A, stop, a.0, a.1));
            script.until("A waits", |s| s.left[A].is_some());
            script.set(10);
            script.change(|s| s.ends[A] = true);
            script.until("A is stopped", |s| s.stopped);
            script.set(40);
            let second = s.spawn(|| act(&script, B, stop, b.0, b.1));
            script.until("B waits", |s| s.left[B].is_some());
            script.change(|s| s.go = true);
            first.join().unwrap();
            script.set(50);
            script.change(|s| s.ends[B] = true);
            second.join().unwrap();
        });
        script
    }

    /// An end, once timed, is counted before a begin timed later: read under
    /// the frame's lock, A's 10 ms is counted before B begins at 40, which is
    /// left 90 ms, and 80 are left after both. Read before the lock, A's time
    /// was told after B's begin: A was taken to wait still, B was left 60 ms,
    /// and the 30 ms between the waits were counted (50 left).
    #[test]
    fn an_end_timed_before_a_begin_is_counted_before_it_in_the_frame() {
        let waits = Mutex::new(FrameWait::new(0));
        let (pa, pb) = (never_made(), never_made());
        let script = a_wait_told_after_the_next_began(Stop::Frame, (&pa, &waits), (&pb, &waits));
        let given = script.scene.lock().unwrap().left[B];
        let left = waits
            .lock()
            .unwrap()
            .take(9, script.at(51), ms(100), ms(100), Sharing::Deadline)
            .0;
        assert_eq!(
            (given, left),
            (Some(ms(90)), ms(80)),
            "B left 90 ms at 40; 80 left after both"
        );
    }

    /// The same for a pipeline both wait for: B is left 90 ms of its budget,
    /// and the pipeline is charged 20, not 60 and 50.
    #[test]
    fn an_end_timed_before_a_begin_is_counted_before_it_in_the_pipeline() {
        let (wa, wb) = (Mutex::new(FrameWait::new(0)), Mutex::new(FrameWait::new(0)));
        let p = never_made();
        let script = a_wait_told_after_the_next_began(Stop::Pipeline, (&p, &wa), (&p, &wb));
        let given = script.scene.lock().unwrap().left[B];
        assert_eq!(
            (given, billed(&p, script.at(51))),
            (Some(ms(90)), ms(20)),
            "B left 90 ms at 40; 20 charged"
        );
    }

    /// What is left by design: a wait counts until its end is timed. A stopped
    /// as its wait ends, before it reads the time, counts as waiting when B
    /// begins (left 60 ms) and until it goes on, at 40: the frame is charged
    /// 50 ms. The count cannot know A's end sooner.
    #[test]
    fn a_wait_counts_until_its_end_is_timed() {
        let waits = Mutex::new(FrameWait::new(0));
        let (pa, pb) = (never_made(), never_made());
        let script = a_wait_told_after_the_next_began(Stop::Wait, (&pa, &waits), (&pb, &waits));
        let given = script.scene.lock().unwrap().left[B];
        let left = waits
            .lock()
            .unwrap()
            .take(9, script.at(51), ms(100), ms(100), Sharing::Deadline)
            .0;
        assert_eq!((given, left), (Some(ms(60)), ms(50)));
    }

    /// A frame that begins to wait for a pipeline moves it before those
    /// asked for earlier ([`await_first`]).
    #[test]
    fn a_frame_wait_moves_the_pipeline_forward() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (earlier, awaited) = (new(), new());
        let (waits, queue) = (Mutex::new(FrameWait::new(0)), Mutex::new(Queue::new()));
        for p in [&earlier, &awaited] {
            assert_eq!(queue.lock().unwrap().push_as(p, REQUESTED, false), Some(true));
        }
        wait_in(&awaited, 9, &waits, &queue, ms(20), Sharing::Deadline, false);
        assert_eq!(awaited.queue_state.load(Ordering::Relaxed), AWAITED);
        in_order(&mut queue.lock().unwrap(), false, &[&awaited, &earlier]);
    }

    /// Passes over the screen count against a budget of their own while
    /// they go first; other pipelines, and all with screens not first,
    /// against the world's.
    #[test]
    fn passes_over_the_screen_have_a_budget_of_their_own() {
        let of = |screen| {
            let mut p = Pending::new(Vec::new(), None);
            p.screen = screen;
            p
        };
        assert_eq!(class_of(&of(true), true), Class::Screen);
        assert_eq!(class_of(&of(true), false), Class::World);
        assert_eq!(class_of(&of(false), true), Class::World);
    }

    #[test]
    fn worker_count_follows_the_processors_and_the_switch() {
        assert_eq!(worker_count(None, 1), 2);
        assert_eq!(worker_count(None, 24), 16);
        assert_eq!(worker_count(None, 64), 16);
        assert_eq!(worker_count(Some(0), 24), 1);
        assert_eq!(worker_count(Some(20), 24), 20);
        assert_eq!(worker_count_for(None, 8, true), 6);
        assert_eq!(worker_count_for(None, 16, true), 8);
        assert_eq!(worker_count_for(None, 24, true), 8);
        assert_eq!(worker_count_for(Some(12), 8, true), 12);
    }

    /// A first use queues the pipeline and, within the budget, gets the
    /// worker's answer (here: no host pipeline for no shaders).
    #[test]
    fn first_use_is_made_by_a_worker() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert!(ready(&p).is_none());
        assert_ne!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        let started = Instant::now();
        while p.made.get().is_none() && started.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        assert!(matches!(p.made.get(), Some(None)));
    }

    #[test]
    fn first_masked_draw_observes_the_finished_build() {
        // An empty stage list is refused. Even with the worker queue occupied, the draw must
        // distinguish that final result from a twin that could still become ready next frame.
        let p = Arc::new(Pending::new(Vec::new(), None));
        p.queue_state.store(MAKING, Ordering::Relaxed);
        assert!(masked_for(&p, &p.formats).is_none());
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// A build that panics leaves a refused pipeline, and the thread that
    /// made it goes on (aki-runtime d9d1341, after fxceless 46da5ee).
    #[test]
    fn a_panicking_pipeline_is_refused_and_the_worker_continues() {
        let bad = Arc::new(Pending::new(Vec::new(), None));
        let good = Arc::new(Pending::new(Vec::new(), None));
        let (failed, next) = (bad.clone(), good.clone());
        let worker = std::thread::spawn(move || {
            failed.make_with(|| panic!("synthetic pipeline build panic"));
            next.make_with(|| None);
        });
        worker.join().expect("the pipeline worker should survive");
        assert!(matches!(bad.made.get(), Some(None)));
        assert!(matches!(good.made.get(), Some(None)));
        assert_eq!(gone(&bad), Gone::Refused);
        // (Complete: it is not built a second time.)
        bad.make_with(|| panic!("the refused pipeline should stay complete"));
    }

    /// A pipeline the driver's compiler crashed on before is not built
    /// again: its key is in `warm-bad.txt` (the guard's list).
    #[test]
    fn a_pipeline_the_compiler_crashed_on_is_not_built_again() {
        let mut p = Pending::new(Vec::new(), None);
        p.key = "compiler-crash-test-pipeline".to_owned();
        super::super::guard::bad_keys(|keys| {
            keys.insert(p.key.clone());
        });
        let built = Cell::new(false);
        p.make_with(|| {
            built.set(true);
            None
        });
        assert!(!built.get(), "a listed pipeline is not built");
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// Two threads that ask for one pipeline build it once: one claims it,
    /// the other waits for the claim to go back.
    #[test]
    fn a_pipeline_is_built_once_by_two_threads() {
        let mut pending = Pending::new(Vec::new(), None);
        pending.key = "built-once-test-pipeline".to_owned();
        let p = Arc::new(pending);
        let builds = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(std::sync::Barrier::new(2));
        std::thread::scope(|s| {
            for _ in 0..2 {
                let (p, builds, barrier) = (p.clone(), builds.clone(), barrier.clone());
                s.spawn(move || {
                    barrier.wait();
                    p.make_with(|| {
                        builds.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(ms(150));
                        None
                    });
                });
            }
        });
        assert_eq!(builds.load(Ordering::SeqCst), 1, "one build for two callers");
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// A pipeline made ahead of any ask is let go and stands as not queued; one asked for, awaited, needed
    /// at once, made ahead as a sibling, or requested meanwhile is kept.
    #[test]
    fn a_pipeline_made_ahead_of_any_ask_is_let_go() {
        let making = || {
            let p = Pending::new(Vec::new(), None);
            p.queue_state.store(MAKING, Ordering::Relaxed);
            p
        };
        let p = making();
        assert!(p.lets_go());
        assert!(p.warmed.load(Ordering::Relaxed));
        assert_eq!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED, "a later ask queues it again");

        let asked = making();
        asked.used.store(true, Ordering::Relaxed);
        assert!(!asked.lets_go());
        let needed = making();
        needed.needed.store(true, Ordering::Relaxed);
        assert!(!needed.lets_go());
        let sibling = making();
        sibling.sibling.store(true, Ordering::Relaxed);
        assert!(!sibling.lets_go());
        let awaited = making();
        awaited.queue_state.store(REQUESTED, Ordering::Relaxed);
        assert!(!awaited.lets_go());
        let waited = making();
        waited.waiters.store(1, Ordering::SeqCst);
        assert!(!waited.lets_go());
        assert_eq!(asked.queue_state.load(Ordering::Relaxed), MAKING, "a kept pipeline's state is not touched");
    }

    /// A let-go pipeline is not offered again as a sibling, and a request makes it afresh and keeps it.
    #[test]
    fn a_let_go_pipeline_is_not_a_sibling_candidate_but_a_request_makes_it_again() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        p.queue_state.store(MAKING, Ordering::Relaxed);
        assert!(p.lets_go());
        let other = Arc::new(Pending::new(Vec::new(), None));
        let family = [Arc::downgrade(&p)];
        assert!(siblings_of(&other, &family, 8).is_empty() || p.key == other.key);
        p.used.store(true, Ordering::Relaxed);
        p.queue_state.store(MAKING, Ordering::Relaxed);
        assert!(!p.lets_go(), "once asked for, it stays");
    }

    /// `LEONIDA_PIPELINE_RELEASE` is on only with the blobs: without them there is no blob to make a pipeline
    /// let go again from.
    #[test]
    fn the_release_needs_the_blobs() {
        assert!(release_from(true, true));
        assert!(!release_from(true, false), "asked without the blobs: kept as before");
        assert!(!release_from(false, true));
        assert!(!release_from(false, false));
    }

    /// A pipeline made again after it was let go is counted by how it came, with its time and the longest.
    #[test]
    fn a_pipeline_made_again_is_counted_by_how_it_came() {
        let before = Released::now();
        note_again(1, ms(5));
        note_again(2, ms(300));
        note_again(0, ms(7));
        let after = Released::now();
        assert!(after.again_from_blob > before.again_from_blob);
        assert!(after.again_compiled >= before.again_compiled + 2, "no blob, and not told (the library)");
        assert!(after.again_ms >= before.again_ms + 312);
        assert!(after.again_most_ms >= 300);
    }

    /// The mean time of a making again is said only once there was one.
    #[test]
    fn the_mean_of_the_makings_again_needs_one() {
        assert_eq!(Released::default().again_mean_ms(), None);
        let r = Released { again_from_blob: 3, again_compiled: 1, again_ms: 20, ..Released::default() };
        assert_eq!(r.again_mean_ms(), Some(5.0));
    }

    /// A pipeline let go (made ahead) and asked for since is made again, not passed over: its build runs and
    /// what it gives is kept.
    #[test]
    fn a_let_go_pipeline_asked_for_is_built_again() {
        let mut pending = Pending::new(Vec::new(), None);
        pending.key = "made-again-test-pipeline".to_owned();
        pending.queue_state.store(MAKING, Ordering::Relaxed);
        assert!(pending.lets_go());
        assert!(pending.made.get().is_none(), "let go: nothing made");
        pending.used.store(true, Ordering::Relaxed);
        let builds = AtomicUsize::new(0);
        pending.make_with(|| {
            builds.fetch_add(1, Ordering::SeqCst);
            None
        });
        assert_eq!(builds.load(Ordering::SeqCst), 1);
        assert!(matches!(pending.made.get(), Some(None)));
    }

    #[test]
    fn the_hold_is_stuck_only_with_a_few_left_and_none_made_for_long() {
        let after = Duration::from_secs(90);
        assert!(is_stuck(1, after, after));
        assert!(is_stuck(STUCK_LEFT, Duration::from_secs(200), after));
        assert!(!is_stuck(0, Duration::from_secs(200), after), "nothing left is the normal end");
        assert!(!is_stuck(STUCK_LEFT + 1, Duration::from_secs(200), after), "many left: still working");
        assert!(!is_stuck(3, Duration::from_secs(89), after));
    }

    /// The tests that read or set the hold on the title (a process-wide flag) run one at a time.
    static HOLD_TESTS: Mutex<()> = Mutex::new(());

    /// An extra worker takes nothing once the hold is over, and its flag passes to the worker that replaces it.
    #[test]
    fn an_extra_worker_takes_nothing_outside_the_hold_and_its_replacement_is_extra() {
        let _serial = HOLD_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!precompiling());
        assert!(next_for(false, true).is_none());
        assert!(next_for(true, true).is_none());
        guard::set_extra(100, true);
        assert!(guard::is_extra(100));
        guard::set_extra(100, false);
        assert!(!guard::is_extra(100));
    }

    #[test]
    fn every_processor_works_in_the_hold_up_to_32() {
        assert_eq!(extra_workers(10, 16), 6);
        assert_eq!(extra_workers(16, 24), 8);
        assert_eq!(extra_workers(16, 64), 16);
        assert_eq!(extra_workers(10, 4), 0, "never fewer than the usual");
    }

    /// The hold on the title's input goes with the thread that holds it, also when that panics.
    #[test]
    fn the_hold_is_let_go_when_its_thread_ends_or_panics() {
        let _serial = HOLD_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let hold = Hold::arm();
        assert!(crate::PIPELINES_HOLD_INPUT.load(Ordering::Relaxed) && precompiling());
        hold.give_input();
        assert!(!crate::PIPELINES_HOLD_INPUT.load(Ordering::Relaxed));
        drop(hold);
        assert!(!precompiling());
        let ended = std::thread::spawn(|| {
            let _hold = Hold::arm();
            panic!("the precompilation's thread ended");
        })
        .join();
        assert!(ended.is_err());
        assert!(!crate::PIPELINES_HOLD_INPUT.load(Ordering::Relaxed) && !precompiling());
    }

    /// At the bound the book's pipelines still waiting leave the queue; one a draw asked for stays.
    #[test]
    fn the_bound_takes_the_waiting_book_pipelines_out_of_the_queue() {
        let waiting = Arc::new(Pending::new(Vec::new(), None));
        waiting.bulk.store(true, Ordering::Relaxed);
        waiting.queue_state.store(EARLY, Ordering::Relaxed);
        let asked = Arc::new(Pending::new(Vec::new(), None));
        asked.bulk.store(true, Ordering::Relaxed);
        asked.queue_state.store(REQUESTED, Ordering::Relaxed);
        {
            let mut queue = QUEUE.lock().unwrap();
            queue.early.push_back(waiting.clone());
            queue.requested.push_back(asked.clone());
        }
        assert!(cancel_bulk() >= 1);
        assert_eq!(waiting.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        assert_eq!(asked.queue_state.load(Ordering::Relaxed), REQUESTED);
        let mut queue = QUEUE.lock().unwrap();
        assert!(!queue.early.iter().any(|p| Arc::ptr_eq(p, &waiting)));
        queue.requested.retain(|p| !Arc::ptr_eq(p, &asked));
    }

    /// A library write that does not end leaves the title its input at the bound.
    #[test]
    fn a_write_that_does_not_end_does_not_keep_the_title_held() {
        fn blocked() {
            std::thread::sleep(ms(5000));
        }
        let began = Instant::now();
        assert!(!write_within(blocked, began + ms(100)));
        assert!(began.elapsed() < ms(2000), "the wait is the bound's, not the write's");
        fn quick() {}
        assert!(write_within(quick, Instant::now() + ms(5000)));
    }

    #[test]
    fn the_hold_is_bounded() {
        assert_eq!(most_seconds(None), 600);
        assert_eq!(most_seconds(Some("90")), 90);
        assert_eq!(most_seconds(Some("1")), 5);
        assert_eq!(most_seconds(Some("999999")), 3600);
        assert_eq!(most_seconds(Some("x")), 600);
    }

    /// A caller that finds the pipeline building waits until the build ends;
    /// it does not build a second time.
    #[test]
    fn a_waiter_waits_for_the_build_to_end() {
        let mut pending = Pending::new(Vec::new(), None);
        pending.key = "waiter-test-pipeline".to_owned();
        let p = Arc::new(pending);
        let (started, build_started) = std::sync::mpsc::channel::<()>();
        let (end, build_may_end) = std::sync::mpsc::channel::<()>();
        let builder = {
            let p = p.clone();
            std::thread::spawn(move || {
                p.make_with(|| {
                    started.send(()).expect("the test waits for the build");
                    build_may_end.recv().expect("the test ends the build");
                    None
                });
            })
        };
        build_started.recv().expect("the build began");
        let (done, waited) = std::sync::mpsc::channel::<()>();
        let waiter = {
            let p = p.clone();
            std::thread::spawn(move || {
                p.make_with(|| None);
                done.send(()).expect("the test waits for the caller");
            })
        };
        assert!(waited.recv_timeout(ms(150)).is_err(), "the caller waits for the build");
        end.send(()).expect("the build ends");
        waited.recv_timeout(Duration::from_secs(10)).expect("the caller goes on");
        builder.join().expect("the build");
        waiter.join().expect("the caller");
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// The guard gives a parked worker's claim back without a lock, and a
    /// later caller can then build the pipeline.
    #[test]
    fn a_released_claim_lets_a_later_caller_build() {
        let mut pending = Pending::new(Vec::new(), None);
        pending.key = "released-claim-test-pipeline".to_owned();
        let p = Arc::new(pending);
        assert!(
            p.claim.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_ok(),
            "the worker at slot 0 claims"
        );
        let builds = Arc::new(AtomicUsize::new(0));
        let (done, waited) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|s| {
            let (caller, builds) = (p.clone(), builds.clone());
            s.spawn(move || {
                caller.make_with(|| {
                    builds.fetch_add(1, Ordering::SeqCst);
                    None
                });
                done.send(()).expect("the test waits for the caller");
            });
            assert!(waited.recv_timeout(ms(150)).is_err(), "the claim holds the caller back");
            assert!(p.release_claim(0), "the parked worker's claim is given back");
            waited.recv_timeout(Duration::from_secs(10)).expect("the caller builds it");
        });
        assert_eq!(builds.load(Ordering::SeqCst), 1);
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// Only the claim of the worker the guard parked is given back, not one
    /// another thread builds under.
    #[test]
    fn another_builders_claim_is_not_released() {
        let p = Pending::new(Vec::new(), None);
        assert!(p.claim.compare_exchange(0, usize::MAX, Ordering::AcqRel, Ordering::Acquire).is_ok());
        assert!(!p.release_claim(0), "another thread's claim stays");
        assert_eq!(p.claim.load(Ordering::Acquire), usize::MAX);
        assert!(p.made.get().is_none());
        p.claim.store(1, Ordering::Release);
        assert!(!p.release_claim(1), "slot 1 cannot release slot 0's claim");
        assert!(p.release_claim(0));
    }

    #[test]
    fn pending_pipeline_is_recorded_for_the_next_launch() {
        let mut p = Pending::new(Vec::new(), None);
        p.key = "pending-pipeline-test".to_owned();
        // Simulate a worker that has taken the job but cannot finish it yet.
        p.queue_state.store(MAKING, Ordering::Relaxed);
        let p = Arc::new(p);

        assert!(!super::super::library::wanted_early(&p.key));
        assert!(ready(&p).is_none());
        assert!(p.made.get().is_none());
        assert!(super::super::library::wanted_early(&p.key));
    }

    #[test]
    fn draws_promote_early_pipelines_without_claiming_them_twice() {
        let earlier = Arc::new(Pending::new(Vec::new(), None));
        let promoted = Arc::new(Pending::new(Vec::new(), None));
        let requested = Arc::new(Pending::new(Vec::new(), None));
        let mut queue = Queue::new();

        assert_eq!(queue.push(&earlier, EARLY), Some(true));
        assert_eq!(queue.push(&promoted, EARLY), Some(true));
        assert_eq!(queue.push(&requested, REQUESTED), Some(true));
        assert_eq!(queue.push(&promoted, REQUESTED), Some(false));
        assert_eq!(queue.push(&promoted, REQUESTED), None);

        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &requested));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &promoted));
        assert_eq!(queue.push(&promoted, REQUESTED), None);
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &earlier));
        assert!(queue.pop(false, 1).is_none());
    }

    #[test]
    fn pipelines_known_to_take_long_leave_workers_for_the_others() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (long, longer, asked, quick) = (new(), new(), new(), new());
        let mut queue = Queue::new();
        for p in [&long, &longer, &asked] {
            assert_eq!(queue.push_as(p, EARLY, true), Some(true));
        }
        assert_eq!(queue.push_as(&quick, EARLY, false), Some(true));
        // The quick one first, then one long one at a time; one a draw asks
        // for waits for nobody.
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &quick));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &long));
        assert!(queue.pop(false, 1).is_none());
        assert_eq!(queue.push_as(&asked, REQUESTED, true), Some(false));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &asked));
        assert!(!asked.was_slow.load(Ordering::Relaxed));
        assert!(queue.pop(false, 1).is_none());
        queue.slow_now -= 1;
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &longer));
        assert!(queue.pop(false, 1).is_none());
    }

    fn keyed_arc(key: &str) -> Arc<Pending> {
        let mut p = Pending::new(Vec::new(), None);
        p.key = key.to_owned();
        Arc::new(p)
    }

    /// A slow pipeline made, let go ([`Pending::lets_go`]) and made again when a draw asks for it (from the
    /// requested list) gives its place among the slow ones back once: its second making held none. Two slow
    /// ones are being made here, so giving it back twice would leave the other one uncounted.
    #[test]
    fn a_slow_pipeline_made_twice_gives_its_place_back_once() {
        let (long, longer) = (keyed_arc("slow-made-twice-long"), keyed_arc("slow-made-twice-longer"));
        let queue = Mutex::new(Queue::new());
        {
            let mut q = queue.lock().unwrap();
            for p in [&long, &longer] {
                assert_eq!(q.push_as(p, EARLY, true), Some(true));
            }
            assert!(Arc::ptr_eq(&q.pop(false, 2).unwrap(), &long));
            assert!(Arc::ptr_eq(&q.pop(false, 2).unwrap(), &longer));
            assert_eq!(q.slow_now, 2);
        }
        // Made ahead of any ask, and let go.
        assert!(long.lets_go());
        give_back(&queue, &long);
        assert_eq!(queue.lock().unwrap().slow_now, 1, "`longer` is still being made");
        // A draw asks for it: made again, taken from the requested list.
        {
            let mut q = queue.lock().unwrap();
            assert_eq!(q.push_as(&long, REQUESTED, true), Some(true));
            assert!(Arc::ptr_eq(&q.pop(false, 2).unwrap(), &long));
        }
        give_back(&queue, &long);
        assert_eq!(queue.lock().unwrap().slow_now, 1, "`longer` is still being made");
    }

    /// The slow list is still served after a slow pipeline was made twice (let go, then asked for by a draw):
    /// a second give-back took the count of those being made below zero, which wraps in a build without
    /// overflow checks, and the slow list was never served again for the rest of the run.
    #[test]
    fn the_slow_list_is_still_served_after_a_slow_pipeline_is_made_twice() {
        let (long, next) = (keyed_arc("slow-served-after-long"), keyed_arc("slow-served-after-next"));
        let queue = Mutex::new(Queue::new());
        {
            let mut q = queue.lock().unwrap();
            for p in [&long, &next] {
                assert_eq!(q.push_as(p, EARLY, true), Some(true));
            }
            assert!(Arc::ptr_eq(&q.pop(false, 1).unwrap(), &long));
            assert!(q.pop(false, 1).is_none(), "one slow one at a time");
        }
        assert!(long.lets_go());
        give_back(&queue, &long);
        {
            let mut q = queue.lock().unwrap();
            assert_eq!(q.push_as(&long, REQUESTED, true), Some(true));
            assert!(Arc::ptr_eq(&q.pop(false, 1).unwrap(), &long));
        }
        give_back(&queue, &long);
        let mut q = queue.lock().unwrap();
        assert_eq!(q.slow_now, 0);
        assert!(Arc::ptr_eq(&q.pop(false, 1).unwrap(), &next), "the slow list is served");
        assert_eq!(q.slow_now, 1);
    }

    /// Passes over the screen go before all others, and workers of their own
    /// take nothing else.
    #[test]
    fn passes_over_the_screen_go_first() {
        let of = |screen| {
            let mut p = Pending::new(Vec::new(), None);
            p.screen = screen;
            Arc::new(p)
        };
        let (world, screen) = (of(false), of(true));
        let mut queue = Queue::new();
        assert_eq!(queue.push(&world, REQUESTED), Some(true));
        assert_eq!(queue.push(&screen, REQUESTED), Some(true));
        assert!(Arc::ptr_eq(&queue.pop(true, 1).unwrap(), &screen));
        assert!(queue.pop(true, 1).is_none());
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &world));
    }

    fn in_order(queue: &mut Queue, screens_only: bool, expected: &[&Arc<Pending>]) {
        let made: Vec<_> = std::iter::from_fn(|| queue.pop(screens_only, 1)).collect();
        assert_eq!(made.len(), expected.len());
        for (i, (got, want)) in made.iter().zip(expected).enumerate() {
            assert!(Arc::ptr_eq(got, want), "pipeline {i} out of order");
        }
    }

    /// A pipeline a frame waits for is made next, before those asked for
    /// earlier; those awaited keep their order among themselves.
    #[test]
    fn an_awaited_pipeline_is_made_before_those_asked_earlier() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (a, b, c, d, e) = (new(), new(), new(), new(), new());
        let mut queue = Queue::new();
        for p in [&a, &b, &c, &d] {
            assert_eq!(queue.push_as(p, REQUESTED, false), Some(true));
        }
        // c, then a, are waited for: they go first, c before a, once each.
        assert!(queue.promote(&c));
        assert!(queue.promote(&a));
        assert!(!queue.promote(&a));
        // One a draw has not asked for, or that a worker has, stays where it is.
        assert!(!queue.promote(&e));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &c));
        assert!(!queue.promote(&c));
        in_order(&mut queue, false, &[&a, &b, &d]);
    }

    #[test]
    fn an_awaited_early_pipeline_is_claimed_once() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (early, asked) = (new(), new());
        let mut queue = Queue::new();
        assert_eq!(queue.push_as(&early, EARLY, false), Some(true));
        assert_eq!(queue.push_as(&asked, REQUESTED, false), Some(true));
        assert_eq!(queue.push_as(&early, REQUESTED, false), Some(false));
        assert!(queue.promote(&early));
        // Already past asked for: a draw asking again changes nothing.
        assert_eq!(queue.push_as(&early, REQUESTED, false), None);
        // (The early list's stale entry is passed over.)
        in_order(&mut queue, false, &[&early, &asked]);
    }

    #[test]
    fn an_awaited_pass_over_the_screen_goes_first_among_them() {
        let pass = || {
            let mut p = Pending::new(Vec::new(), None);
            p.screen = true;
            Arc::new(p)
        };
        let (first, second) = (pass(), pass());
        let mut queue = Queue::new();
        assert_eq!(queue.push(&first, REQUESTED), Some(true));
        assert_eq!(queue.push(&second, REQUESTED), Some(true));
        assert!(queue.promote(&second));
        in_order(&mut queue, true, &[&second, &first]);
    }

    #[test]
    fn a_pipeline_the_prefetch_made_ready_is_the_one_the_title_gets() {
        let keyed = |key: &str| {
            let mut p = Pending::new(Vec::new(), None);
            p.key = key.to_owned();
            p
        };
        let map: Prefetched = Mutex::new(None);
        let held = |map: &Prefetched| map.lock().unwrap().as_ref().map_or(0, std::collections::HashMap::len);
        let before = PREFETCH_ADOPTED.load(Ordering::Relaxed);
        // The prefetch described it first: the title's creation finds it, once counted.
        let (ready, new) = adopt_in(&map, keyed("one"), false, true);
        assert!(new);
        let (found, new) = adopt_in(&map, keyed("one"), true, true);
        assert!(Arc::ptr_eq(&ready, &found) && !new);
        assert_eq!(PREFETCH_ADOPTED.load(Ordering::Relaxed), before + 1);
        // The title created it first: the prefetch's description is not used, nor counted.
        let (created, new) = adopt_in(&map, keyed("two"), true, true);
        assert!(new);
        let (again, new) = adopt_in(&map, keyed("two"), false, true);
        assert!(!new && !Arc::ptr_eq(&created, &again));
        assert_eq!(PREFETCH_ADOPTED.load(Ordering::Relaxed), before + 1);
        // One not on the early list (or with the switch off) is its own, and not kept.
        let (a, b) = (adopt_in(&map, keyed("three"), true, false).0, adopt_in(&map, keyed("three"), true, false).0);
        assert!(!Arc::ptr_eq(&a, &b));
        // One made ready that the title never created stays; the marks of the title's own go
        // when the prefetch is done, and the pipeline taken leaves the table.
        let (_, _) = adopt_in(&map, keyed("four"), false, true);
        assert_eq!(held(&map), 3, "one and two marked, four ready");
        prefetch_done(&map);
        assert_eq!(held(&map), 1, "only four, not yet created by the title");
        let (_, _) = adopt_in(&map, keyed("four"), true, true);
        assert_eq!(held(&map), 0, "taken out once the title has it");
        PREFETCH_DONE.store(false, Ordering::Relaxed);
    }

    #[test]
    fn siblings_are_made_after_the_early_and_slow_lists_a_few_at_a_time() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (early, slow, a, b, asked) = (new(), new(), new(), new(), new());
        let mut queue = Queue::new();
        assert!(queue.push_sibling(&a));
        assert!(queue.push_sibling(&b));
        assert!(!queue.push_sibling(&a), "queued once");
        assert_eq!(queue.push_as(&slow, EARLY, true), Some(true));
        assert_eq!(queue.push_as(&early, EARLY, false), Some(true));
        assert!(a.sibling.load(Ordering::Relaxed));
        // The early one, then the slow one (one at a time), then one sibling at a time.
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &early));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &slow));
        // Then siblings, as many at once as the limit allows (a quarter of the workers, at least one).
        let mut made = 0;
        while let Some(p) = queue.pop(false, 1) {
            assert!(p.was_sibling.load(Ordering::Relaxed));
            made += 1;
        }
        assert_eq!(made, sibling_limit().min(2));
        assert_eq!(queue.siblings_now, made);
        // The limit comes from the workers started so far (a global: 1 when this test runs alone, then one
        // sibling is still queued), so the test empties the queue whatever it was.
        queue.siblings_now = 0;
        while queue.pop(false, 1).is_some() {
            queue.siblings_now = 0;
        }
        // One a draw asked for meanwhile goes with the requests, and is not made twice.
        let d = new();
        assert!(queue.push_sibling(&d));
        assert_eq!(queue.push(&d, REQUESTED), Some(false));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &d));
        assert!(queue.pop(false, 1).is_none());
        // A request goes before every sibling.
        let c = new();
        assert!(queue.push_sibling(&c));
        assert_eq!(queue.push(&asked, REQUESTED), Some(true));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &asked));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &c));
    }

    #[test]
    fn the_siblings_are_the_family_not_queued_nor_made() {
        // Same shaders, other state: no shaders here, so the family is the empty one for each.
        let new = |key: &str| {
            let mut p = Pending::new(Vec::new(), None);
            p.key = key.to_owned();
            Arc::new(p)
        };
        let (asked, queued, other, same) = (new("a"), new("b"), new("c"), new("a"));
        queued.queue_state.store(EARLY, Ordering::Relaxed);
        let family: Vec<_> = [&asked, &queued, &other, &same].iter().map(|p| Arc::downgrade(p)).collect();
        let found = siblings_of(&asked, &family, 8);
        assert_eq!(found.len(), 1);
        assert!(Arc::ptr_eq(&found[0], &other));
        assert_eq!(siblings_of(&asked, &family, 0).len(), 0);
        // (A released one is passed over.)
        drop(found);
        drop(other);
        assert!(siblings_of(&asked, &family, 8).is_empty());
    }

    #[test]
    fn the_siblings_switch_reads_a_count() {
        assert_eq!(siblings_most_from(None), 0);
        assert_eq!(siblings_most_from(Some("0")), 0);
        assert_eq!(siblings_most_from(Some("x")), 0);
        assert_eq!(siblings_most_from(Some(" 8 ")), 8);
        assert_eq!(siblings_most_from(Some("500")), 64);
    }

    /// A draw waiting for a pipeline raises the worker making it to normal
    /// priority, and the end of the wait lowers it again.
    #[test]
    fn a_waiting_draw_raises_the_worker_making_its_pipeline() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetCurrentThreadId, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_LOWEST,
            THREAD_PRIORITY_NORMAL,
        };
        let p = Arc::new(Pending::new(Vec::new(), None));
        let (to_test, from_worker) = std::sync::mpsc::channel::<i32>();
        let (to_worker, from_test) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            // SAFETY: plain calls on this thread.
            unsafe {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                to_test.send(GetCurrentThreadId() as i32).unwrap();
                for () in from_test {
                    to_test.send(GetThreadPriority(GetCurrentThread())).unwrap();
                }
            }
        });
        let id = from_worker.recv().unwrap() as u32;
        let ask = || {
            to_worker.send(()).unwrap();
            from_worker.recv().unwrap()
        };
        // No worker making it: nothing changes.
        set_maker_priority(&p, true);
        assert_eq!(ask(), THREAD_PRIORITY_LOWEST);
        p.maker.store(u64::from(id), Ordering::SeqCst);
        set_maker_priority(&p, true);
        assert_eq!(ask(), THREAD_PRIORITY_NORMAL, "raised while a draw waits");
        set_maker_priority(&p, false);
        assert_eq!(ask(), base_priority(false), "its own again after the wait");
        drop(to_worker);
        worker.join().unwrap();
    }

    #[test]
    fn a_frame_may_wait_for_its_compute_pipelines_up_to_a_most() {
        let mut spent = (u64::MAX, Duration::ZERO);
        *time_for_frame(&mut spent, 5).unwrap() += Duration::from_secs(2);
        // The same frame keeps what it spent; a newer one starts again.
        assert_eq!(*time_for_frame(&mut spent, 5).unwrap(), Duration::from_secs(2));
        assert_eq!(*time_for_frame(&mut spent, 6).unwrap(), Duration::ZERO);
        // A late report of an older frame leaves the newer frame's budget alone.
        assert!(time_for_frame(&mut spent, 5).is_none());
        assert_eq!(spent.0, 6);
    }

    #[test]
    fn the_families_are_kept_to_a_most() {
        let mut map = std::collections::HashMap::new();
        let live = Arc::new(Pending::new(Vec::new(), None));
        for k in 0..(FAMILIES_MOST as u64 + 100) {
            map.insert(k, vec![Arc::downgrade(&live)]);
        }
        trim_families(&mut map, 7);
        assert_eq!(map.len(), FAMILIES_MOST / 8 * 7);
        assert!(map.contains_key(&7), "the family just noted stays");
        // Families whose pipelines are gone go before any live one.
        let mut map = std::collections::HashMap::new();
        for k in 0..(FAMILIES_MOST as u64 + 100) {
            let dead = Arc::new(Pending::new(Vec::new(), None));
            map.insert(k, vec![Arc::downgrade(&dead)]);
        }
        map.insert(u64::MAX, vec![Arc::downgrade(&live)]);
        trim_families(&mut map, 0);
        assert!(map.contains_key(&u64::MAX));
        assert!(map.contains_key(&0));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn a_compute_pipeline_made_meanwhile_ends_the_dispatch_wait() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert!(p.graphics.is_none());
        let before = COMPUTE_WAITED.load(Ordering::Relaxed);
        // Made by a worker meanwhile: the wait ends as soon as it is.
        let maker = {
            let p = p.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                p.make();
                notify_done();
            })
        };
        wait_for_compute(&p, 1_000_000, Duration::from_secs(30));
        maker.join().unwrap();
        assert!(p.made.get().is_some());
        assert_eq!(p.waiters.load(Ordering::SeqCst), 0);
        assert!(COMPUTE_WAITED.load(Ordering::Relaxed) > before);
    }

    #[test]
    fn a_compute_wait_ends_at_its_bound_with_the_pipeline_not_made() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        let began = Instant::now();
        wait_for_compute(&p, 1_000_001, Duration::from_millis(100));
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(p.made.get().is_none(), "not built on the waiting thread");
        assert_eq!(p.waiters.load(Ordering::SeqCst), 0);
    }

    /// A pass over the screen the title created is in the screen list from then on: the screen
    /// workers take it before the early ones, and a draw asking for it later queues it once.
    #[test]
    fn an_early_pass_over_the_screen_goes_in_the_screen_list_from_its_creation() {
        let new = |screen| {
            let mut p = Pending::new(Vec::new(), None);
            p.screen = screen;
            Arc::new(p)
        };
        let (early, pass, other) = (new(false), new(true), new(true));
        let mut queue = Queue::new();
        assert_eq!(queue.push_as_screen(&early, EARLY, false, false), Some(true));
        assert_eq!(queue.push_as_screen(&pass, EARLY, true, true), Some(true));
        // Not in the slow list, though it is known to be slow: the screen workers take it.
        assert!(Arc::ptr_eq(&queue.pop(true, 1).unwrap(), &pass));
        assert!(queue.pop(true, 1).is_none());
        // Asked for later while queued: promoted without a second entry.
        assert_eq!(queue.push_as_screen(&other, EARLY, false, true), Some(true));
        assert_eq!(queue.push_as_screen(&other, REQUESTED, false, true), Some(false));
        assert!(queue.promote(&other));
        assert!(Arc::ptr_eq(&queue.pop(true, 1).unwrap(), &other));
        assert!(queue.pop(true, 1).is_none());
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &early));
    }

    /// Waits that begin and end at the same time never leave the maker lowered under a draw that
    /// waits, nor raised with none: the change goes with the count that asked for it.
    #[test]
    fn waits_beginning_and_ending_together_set_the_priority_in_the_order_of_the_count() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        let raised = std::sync::atomic::AtomicBool::new(false);
        let broken = AtomicU64::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..20_000 {
                        let set = |p: &Pending, up: bool| {
                            let waiting = p.waiters.load(Ordering::SeqCst);
                            // Raised by the first waiter in; lowered by the last one out.
                            if if up { waiting != 1 } else { waiting != 0 } {
                                broken.fetch_add(1, Ordering::Relaxed);
                            }
                            raised.store(up, Ordering::SeqCst);
                        };
                        wait_begins(&p, set);
                        wait_ends(&p, set);
                    }
                });
            }
        });
        assert_eq!(broken.load(Ordering::Relaxed), 0);
        assert_eq!(p.waiters.load(Ordering::SeqCst), 0);
        assert!(!raised.load(Ordering::SeqCst), "the last change was the lowering");
    }
}
